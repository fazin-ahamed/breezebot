// Device authorization lives in App Home. No account token passes through Slack, a prompt or a VM.
use crate::{
    tools::{notice, request},
    *,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{
    aead::{self, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};

fn cipher(secret: &str) -> Result<LessSafeKey> {
    let key = UnboundKey::new(&aead::AES_256_GCM, &STANDARD.decode(secret)?)
        .map_err(|_| notice("invalid credential key"))?;
    Ok(LessSafeKey::new(key))
}
fn seal(secret: &str, scope: &str, v: &Value) -> Result<String> {
    let mut nonce = [0; 12];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| notice("randomness unavailable"))?;
    let mut data = serde_json::to_vec(v)?;
    cipher(secret)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(scope.as_bytes()),
            &mut data,
        )
        .map_err(|_| notice("unable to store credentials"))?;
    Ok(STANDARD.encode([nonce.as_slice(), &data].concat()))
}
fn open(secret: &str, scope: &str, v: &str) -> Result<Value> {
    let mut raw = STANDARD.decode(v)?;
    ensure!(raw.len() >= 28, "invalid record");
    let (nonce, data) = raw.split_at_mut(12);
    let plain = cipher(secret)?
        .open_in_place(
            Nonce::assume_unique_for_key(nonce.try_into()?),
            Aad::from(scope.as_bytes()),
            data,
        )
        .map_err(|_| notice("reconnect GitHub in Home."))?;
    Ok(serde_json::from_slice(plain)?)
}

pub fn configured() -> bool {
    let slug = var("GITHUB_APP_SLUG");
    !slug.is_empty()
        && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !var("GITHUB_APP_CLIENT_ID").is_empty()
        && !var("GITHUB_APP_CLIENT_SECRET").is_empty()
        && cipher(&var("CREDENTIALS_KEY")).is_ok()
}

fn account(scope: &str, secret: &str, session: &str, login: &str, data: &Value) -> Result<Value> {
    ensure!(
        data["access_token"].as_str().is_some_and(|v| !v.is_empty()) && !login.is_empty(),
        "authorization incomplete"
    );
    let expires = now()
        + data["expires_in"]
            .as_i64()
            .unwrap_or(180 * DAY)
            .clamp(1, 180 * DAY);
    Ok(
        json!({"login":login,"session":session,"vault":seal(secret,&format!("{scope}:{session}"),&json!({"token":data["access_token"],"refresh":data["refresh_token"],"expires":expires}))?}),
    )
}
impl Bot {
    pub fn gh_scope(&self, user: &str) -> String {
        format!("gh:{}:{}:{user}", self.team, var("GITHUB_APP_CLIENT_ID"))
    }
    pub fn forget_github(&self, user: &str) -> Result<()> {
        self.db.take(&self.gh_scope(user))?;
        self.db.take(&format!("input:device:{user}"))?;
        self.db.clear(&format!("input:gh-draft:{user}:"))?;
        Ok(())
    }

    async fn oauth(&self, path: &str, params: Value) -> Result<Value> {
        request(
            self.http
                .post(format!("https://github.com/login/{path}"))
                .timeout(Duration::from_secs(12))
                .header("accept", "application/json")
                .form(&params),
            "GitHub authorization",
            16000,
        )
        .await
    }

    pub async fn github_login(&self, user: &str) -> Result<()> {
        let key = format!("input:device:{user}");
        let scope = self.gh_scope(user);
        if !configured()
            || !self.consented(user)?
            || !self.db.get(&scope)?.is_null()
            || self.db.count(&format!("input:gh-start:{user}"), 60)? > 2
        {
            return self.publish_home(user).await;
        }
        static LOGINS: Semaphore = Semaphore::const_new(12);
        let Ok(_permit) = LOGINS.try_acquire() else {
            self.db
                .put(&format!("input:gh-error:{user}"), &json!(true), 60)?;
            return self.publish_home(user).await;
        };
        let session = id();
        self.db.put(&key, &json!({"session":session}), 920)?;
        let active = || -> Result<bool> {
            Ok(self.db.get(&key)?["session"] == session
                && self.consented(user)?
                && !self.banned(user)?
                && !self.stopped()?)
        };
        let result: Result<()> = async {
            let client = required("GITHUB_APP_CLIENT_ID")?;
            let code = self
                .oauth("device/code", json!({"client_id":client}))
                .await?;
            let display = code["user_code"].as_str().context("missing user code")?;
            ensure!(
                code["device_code"].is_string()
                    && code["verification_uri"] == "https://github.com/login/device",
                "device flow disabled"
            );
            if !active()? {
                return Ok(());
            }
            let ttl = code["expires_in"].as_i64().unwrap_or(900).clamp(1, 900);
            self.db
                .put(&key, &json!({"session":session,"code":display}), ttl)?;
            self.publish_home(user).await?;
            let mut wait = code["interval"].as_u64().unwrap_or(5).clamp(5, 900);
            loop {
                tokio::time::sleep(Duration::from_secs(wait)).await;
                if !active()? {
                    return Ok(());
                }
                let params = json!({
                    "client_id":client,
                    "device_code":code["device_code"],
                    "grant_type":"urn:ietf:params:oauth:grant-type:device_code"
                });
                let data = self.oauth("oauth/access_token", params).await?;
                match data["error"].as_str() {
                    Some("authorization_pending") => continue,
                    Some("slow_down") => {
                        wait += 5;
                        continue;
                    }
                    Some(_) => return Err(notice("GitHub authorization declined or expired.")),
                    None => {}
                }
                let who = request(
                    self.http
                        .get("https://api.github.com/user")
                        .bearer_auth(data["access_token"].as_str().context("token")?),
                    "GitHub",
                    64000,
                )
                .await?;
                if active()? {
                    let row = account(
                        &scope,
                        &required("CREDENTIALS_KEY")?,
                        &session,
                        s(&who["login"]),
                        &data,
                    )?;
                    self.db.put(&scope, &row, 180 * DAY)?;
                }
                return Ok(());
            }
        }
        .await;
        let current = self.db.get(&key)?;
        if current["session"] == session || current.is_null() {
            self.db.take(&key)?;
            if !self.stopped()? && self.consented(user)? && !self.banned(user)? {
                if result.is_err() {
                    self.db
                        .put(&format!("input:gh-error:{user}"), &json!(true), 60)?;
                }
                self.publish_home(user).await?;
            }
        }
        result
    }

    pub async fn github_token(&self, user: &str, session: &str) -> Result<String> {
        let scope = self.gh_scope(user);
        let _lock = self.flight(&scope).await;
        let row = self.db.get(&scope)?;
        let eligible = || -> Result<bool> {
            Ok(!session.is_empty()
                && self.db.get(&scope)?["session"] == session
                && self.consented(user)?
                && !self.stopped()?
                && !self.banned(user)?)
        };
        ensure!(eligible()?, "account disconnected");
        let secret = required("CREDENTIALS_KEY")?;
        let token = open(&secret, &format!("{scope}:{session}"), s(&row["vault"]))?;
        if token["expires"].as_i64().unwrap_or(0) > now() + 90 {
            return Ok(s(&token["token"]).to_owned());
        }
        if !token["refresh"].is_string() {
            return Err(notice("reconnect GitHub in Home."));
        }
        let params = json!({
            "client_id":required("GITHUB_APP_CLIENT_ID")?,
            "client_secret":required("GITHUB_APP_CLIENT_SECRET")?,
            "grant_type":"refresh_token",
            "refresh_token":token["refresh"]
        });
        let data = self.oauth("oauth/access_token", params).await?;
        ensure!(eligible()?, "account disconnected");
        if data["error"] == "bad_refresh_token" {
            self.forget_github(user)?;
            return Err(notice("GitHub authorization expired. reconnect in Home."));
        }
        let next = account(&scope, &secret, session, s(&row["login"]), &data)?;
        self.db.put(&scope, &next, 180 * DAY)?;
        Ok(s(&data["access_token"]).to_owned())
    }
}

#[test]
fn credentials_are_bound_to_app_actor_and_session() -> Result<()> {
    let secret = STANDARD.encode([7; 32]);
    let row = account(
        "T:A:U",
        &secret,
        "nonce",
        "coder",
        &json!({"access_token":"never-plaintext","refresh_token":"other-secret","expires_in":45}),
    )?;
    assert!(
        !row.to_string().contains("never-plaintext") && !row.to_string().contains("other-secret")
    );
    let blob = s(&row["vault"]);
    assert_eq!(
        open(&secret, "T:A:U:nonce", blob)?["token"],
        "never-plaintext"
    );
    for scope in ["T:B:U:nonce", "T:A:other:nonce", "T:A:U:old"] {
        assert!(open(&secret, scope, blob).is_err());
    }
    Ok(())
}
