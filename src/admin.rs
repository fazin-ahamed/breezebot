// The only sign-in capability comes from a signed owner slash command.
// Codes and sessions live in the temporary SQLite table, never in URLs.
use crate::*;
use axum::response::{IntoResponse, Response};

const ORIGIN: &str = "https://breezy.fazin.hackclub.app";
const COOKIE: &str = "__Host-breezy=";
const HEADERS: [(&str, &str); 5] = [
    ("cache-control", "private, no-store"),
    ("referrer-policy", "no-referrer"),
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    (
        "content-security-policy",
        "default-src 'none'; style-src 'self'; script-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'",
    ),
];

pub fn routes() -> Router<Arc<Bot>> {
    Router::new()
        .route(
            "/admin",
            get(|| async { (HEADERS, axum::response::Html(include_str!("admin.html"))) }),
        )
        .route(
            "/admin.css",
            get(|| async { ([("content-type", "text/css")], include_str!("admin.css")) }),
        )
        .route(
            "/admin.js",
            get(|| async {
                (
                    [("content-type", "text/javascript")],
                    include_str!("admin.js"),
                )
            }),
        )
        .route("/admin/api", post(api))
        .layer(DefaultBodyLimit::max(2048))
}

fn secret_key(kind: &str, token: &str) -> String {
    format!("web:{kind}:{}", intelligence::fingerprint(&[token]))
}

impl Bot {
    pub fn web_code(&self, user: &str, signature: &str) -> Result<String> {
        ensure!(user == self.owner && !signature.is_empty(), "owner");
        ensure!(
            self.db.count(&secret_key("request", signature), 610)? == 1,
            "retry"
        );
        let code = id();
        self.db.clear("web:login:")?;
        self.db
            .put(&secret_key("login", &code), &json!(self.owner), 120)?;
        Ok(format!(
            "Open {ORIGIN}/admin and paste this one-time code within 2 minutes. Never share it.\n{code}"
        ))
    }
    fn dashboard(&self) -> Result<Value> {
        let mut jobs = Vec::new();
        self.db.scan("work:",None,|j|jobs.push(json!({"id":j["id"],"user":j["user"],"state":j["state"],"created":j["created"],"steps":j["completed"].as_u64().unwrap_or_else(||j["done"].as_array().map_or(0,Vec::len) as u64)})))?;
        jobs.sort_by_key(|j| std::cmp::Reverse(j["created"].as_i64()));
        let mut audit = Vec::new();
        self.db.scan("audit:", Some(50), |v| audit.push(v))?;
        let day = now() / DAY;
        let mut week = Vec::new();
        for n in day - 6..=day {
            week.push(json!({"day":n,"usage":self.db.get(&format!("usage:{n}"))?}));
        }
        let mut tasks = vec![];
        self.db.scan("task:",None,|t|tasks.push(json!({"id":t["id"],"channel":t["channel"],"paused":t["paused"],"due":t["due"],"cron":t["cron"],"tz":t["tz"],"interval":t["interval"],"runs":t["runs"]})))?;
        let stats = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let memory = stats
            .lines()
            .find_map(|l| l.strip_prefix("VmRSS:"))
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or_default();
        let cpu = std::fs::read_to_string("/proc/self/schedstat")
            .ok()
            .and_then(|x| x.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or_default();
        let month = self.db.month()?;
        let mut costs = json!({});
        for name in [
            tools::model(),
            "gpt-6.1-terra".into(),
            "gpt-6-luna".into(),
            budget::IMAGE_MODEL.into(),
            semantic::MODEL.into(),
        ] {
            costs["models"][&name] = self.db.get(&format!("cost:{month}:{name}"))?;
        }
        for name in [
            "quick", "standard", "deep", "brief", "web", "code", "image", "decision", "memory",
        ] {
            costs["features"][name] = self.db.get(&format!("{month}:{name}"))?;
        }
        let m = |key| self.metric_today(key);
        let mut policies = vec![];
        for name in economy::FEATURES {
            policies.push(json!({"name":name,"mode":self.db.get(&format!("access:{name}"))?.as_str().unwrap_or("everyone"),"cents":self.feature_limit(name)?/10000}));
        }
        let integrations = json!({
            "GitHub owner":!var("GITHUB_TOKEN").is_empty() && !var("GITHUB_REPOS").is_empty(),
            "GitHub member sign-in":accounts::configured(),
            "AgentMail":!var("AGENTMAIL_API_KEY").is_empty() && !var("AGENTMAIL_INBOX").is_empty(),
            "Local emoji preparation":true,
            "Owner search token":!var("SLACK_OWNER_SEARCH_TOKEN").is_empty(),
            "Instabox":!var("INSTABOX_MACHINE_ID").is_empty() && !var("INSTABOX_API_KEY").is_empty()
        });
        let ops = json!({"grants":self.db.get("directory:grants")?,"integrations":integrations,"auto":self.automatic_status()?,"balance":self.balance()?,"build":identity::build(),"repo":identity::REPO,"timeline":self.timeline()?,"policies":policies,"machine":self.db.get("machine")?,
            "visual":m("visual_recalls"),"semantic":m("semantic_hits"),"relays":m("relays"),"recalls":m("memory_recalls"),"searches":m("memory_searches"),"reflections":m("reflections"),"observed":m("observed"),"skipped":m("observer_skipped"),
            "memory":self.db.list(&format!("memo:{}:",self.owner))?,"suggestions":self.db.list("suggestion:")?,
            "published":self.db.list("published:")?,"pending":self.db.get("strategy:pending")?,"previous":self.db.get("strategy:previous")?,
            "avoided":m("avoided"),"local":m("local"),"monitors":self.db.list("observe:")?});
        Ok(
            json!({"ops":ops,"requests":self.db.list("request:")?,"profile":self.public_profile()?,"costs":costs,"owner":self.owner,"stopped":self.stopped()?,"optin":self.db.get("optin")?==true,"cpu":cpu,"memory":memory,"week":week,"jobs":jobs,"tasks":tasks,"audit":audit,"errors":m("provider_errors"),"spend":self.db.get(&month)?,"projected":self.pace()?.0,"images":self.db.get(&format!("images:{month}"))?,"vm":self.vm_status()?,"skills":self.db.list("skill:")?,"diagnostics":self.diagnostics()?,"performance":self.performance()?,"strategy":self.db.get("strategy")?,"gate":self.threshold()?,"feedback":[m("good"),m("bad")],"routes":[m("quick"),m("standard"),m("deep"),m("web")],"preferences":m("preferences"),"toolReads":m("tool_reads"),"reuse":m("reuse"),"plans":m("local_plans"),"omitted":m("saved_bytes")+m("context_bytes"),"delta":m("delta"),"recaps":m("recaps"),"lookups":m("lookups"),"reminders":self.db.live_count("reminder:")?,"prs":self.db.live_count("pr:")?,"ci":self.db.live_count("ci:")?}),
        )
    }

    fn administer(&self, data: &Value) -> Result<()> {
        let op = s(&data["op"]);
        let target = s(&data["target"]);
        let owner = &self.owner;
        match op {
            "snapshot" => return Ok(()),
            "resolve_request" => {
                ensure!(
                    target.len() == 16 && target.bytes().all(|b| b.is_ascii_hexdigit()),
                    "id"
                );
                self.db.take(&format!("request:{target}"))?;
                self.db.take(&format!("reports:{target}"))?;
            }
            "auto_on" | "auto_off" => return self.toggle_auto(op == "auto_on"),
            "auto_undo" => return self.undo_auto(target, "owner rollback"),
            "policy" => {
                return self.policy(
                    target,
                    s(&data["mode"]),
                    data["cents"].as_i64().context("cents")?,
                );
            }
            "remember" | "edit_memory" | "drop_memory" => {
                self.memory(owner, "DWEB", &format!("!{op}"), target)?;
                self.audit(owner, op);
                return Ok(());
            }
            "publish" | "dismiss" | "withdraw" => return self.review_skill(op, target),
            "stop_watch" => {
                ensure!(
                    target.len() == 10 && target.bytes().all(|b| b.is_ascii_hexdigit()),
                    "id"
                );
                self.db.take(&format!("observe:{target}"))?;
            }
            "profile" => {
                let profile = data["target"].as_str().context("profile")?.trim();
                ensure!(
                    profile.chars().count() <= 320 && !profile.chars().any(char::is_control),
                    "invalid bio"
                );
                self.db.put(
                    &format!("public_profile:{owner}"),
                    &json!(profile),
                    3650 * DAY,
                )?;
                self.audit(owner, "updated public profile");
                return Ok(());
            }
            "stopall" | "startall" | "optin" | "limit" => {
                self.manage(owner, "DWEB", &format!("!{op}"), target)?;
                return Ok(());
            }
            "pause" | "resume" | "cancel" => {
                let who = research::member(s(&data["user"]))?;
                ensure!(op != "resume" || who == owner, "owner jobs only");
                let j = self.db.get(&format!("work:{who}:{target}"))?;
                self.change_job(who, s(&j["channel"]), target, &format!("!job_{op}"))?;
            }
            "pause_task" | "resume_task" | "delete_task" => {
                let k = format!("task:{target}");
                let mut t = self.db.get(&k)?;
                ensure!(t["id"] == target && t["user"] == self.owner, "wrong task");
                if op == "delete_task" {
                    self.db.take(&k)?;
                } else {
                    t["paused"] = json!(op == "pause_task");
                    if op == "resume_task" {
                        t["due"] = json!(schedule::next(&t, now())?);
                        t["failures"] = json!(0)
                    }
                    self.db.put(&k, &t, 36500 * DAY)?;
                }
                self.schedule_changed.notify_one();
            }
            "remove_skill" => {
                self.skill_command(owner, "DWEB", "", "!drop_skill", target)?;
                self.db.take(&format!("published:{target}"))?;
            }
            _ => anyhow::bail!("invalid action"),
        }
        self.audit(owner, &format!("web {op} {}", cut(target, 40)));
        Ok(())
    }
}

async fn api(State(bot): State<Arc<Bot>>, headers: HeaderMap, bytes: Bytes) -> Response {
    let fail = |status| (status, HEADERS, "{}").into_response();
    if headers.get("origin").and_then(|v| v.to_str().ok()) != Some(ORIGIN)
        || headers.get("x-breezy").is_none_or(|v| v != "1")
    {
        return fail(StatusCode::FORBIDDEN);
    }
    let Ok(data) = serde_json::from_slice::<Value>(&bytes) else {
        return fail(StatusCode::BAD_REQUEST);
    };
    let op = s(&data["op"]);
    if op == "login" {
        let code = s(&data["code"]);
        if code.len() != 32
            || bot.db.take(&secret_key("login", code)).ok() != Some(json!(bot.owner))
        {
            return fail(StatusCode::UNAUTHORIZED);
        }
        let session = id();
        if bot
            .db
            .put(&secret_key("session", &session), &json!(bot.owner), 3600)
            .is_err()
        {
            return fail(StatusCode::SERVICE_UNAVAILABLE);
        }
        bot.audit(&bot.owner, "Web sign-in");
        return (
            HEADERS,
            [(
                "set-cookie",
                format!(
                    "{COOKIE}{session}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=3600"
                ),
            )],
            "{}",
        )
            .into_response();
    }
    let session = headers
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .and_then(|c| {
            c.split(';')
                .find_map(|part| part.trim().strip_prefix(COOKIE))
        })
        .unwrap_or_default();
    let k = secret_key("session", session);
    if session.len() != 32 || bot.db.get(&k).ok() != Some(json!(bot.owner)) {
        return fail(StatusCode::UNAUTHORIZED);
    }
    if op == "logout" {
        if bot.db.take(&k).is_err() {
            return fail(StatusCode::SERVICE_UNAVAILABLE);
        }
        return (
            HEADERS,
            [(
                "set-cookie",
                format!("{COOKIE}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0"),
            )],
            "{}",
        )
            .into_response();
    }
    if op == "timeline" {
        return match bot.timeline() {
            Ok(rows) => (
                HEADERS,
                [("content-type", "application/json")],
                json!(rows).to_string(),
            )
                .into_response(),
            Err(_) => fail(StatusCode::SERVICE_UNAVAILABLE),
        };
    }
    let action = match op {
        "vm_state" | "vm_wake" | "vm_pause" => bot.vm_control(op).await,
        "rollback" if bot.auto_change().is_ok_and(|v| !v.is_null()) => {
            return fail(StatusCode::CONFLICT);
        }
        "apply" | "rollback" => bot
            .improve(&format!("!{op}"), s(&data["target"]))
            .await
            .map(|_| bot.audit(&bot.owner, op)),
        _ => bot.administer(&data),
    };
    if action.is_err() {
        return fail(StatusCode::BAD_REQUEST);
    }
    match bot.dashboard() {
        Ok(v) => (
            HEADERS,
            [("content-type", "application/json")],
            v.to_string(),
        )
            .into_response(),
        Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn owner_web_sessions_require_origin_single_use_code_and_cookie() -> Result<()> {
        let b = crate::tests::fixture();
        assert!(b.web_code("UOTHER", "signed").is_err());
        let code = b
            .web_code("UOWNER", "signed")?
            .lines()
            .last()
            .unwrap()
            .to_string();
        assert!(b.web_code("UOWNER", "signed").is_err());
        let mut h = HeaderMap::new();
        let call = |headers: HeaderMap, data: Value| {
            api(State(b.clone()), headers, Bytes::from(data.to_string()))
        };
        let login = json!({"op":"login","code":code});
        assert_eq!(call(h.clone(), login.clone()).await.status(), 403);
        h.insert("origin", ORIGIN.parse()?);
        h.insert("x-breezy", "1".parse()?);
        assert_eq!(call(h.clone(), json!({"op":"stopall"})).await.status(), 401);
        let auth = call(h.clone(), login.clone()).await;
        assert_eq!(auth.status(), 200);
        let cookie = auth.headers()["set-cookie"].to_str()?;
        assert!(cookie.contains("Secure; SameSite=Strict") && cookie.contains("HttpOnly"));
        assert_eq!(call(h.clone(), login).await.status(), 401);
        h.insert("cookie", cookie.split(';').next().unwrap().parse()?);
        assert_eq!(
            call(h.clone(), json!({"op":"snapshot"})).await.status(),
            200
        );
        assert_eq!(call(h.clone(), json!({"op":"run"})).await.status(), 400);
        assert_eq!(
            call(h.clone(), json!({"op":"profile","target":"builds robots"}))
                .await
                .status(),
            200
        );
        assert!(b.community("who made you?")?.contains("builds robots"));
        assert!(b.community("honestly, how does rust work?")?.is_empty());
        assert!(
            b.administer(&json!({"op":"profile","target":"a".repeat(321)}))
                .is_err()
        );
        b.administer(&json!({"op":"profile","target":""}))?;
        assert!(b.public_profile()?.is_empty());
        assert!(!b.stopped()?);
        assert_eq!(call(h.clone(), json!({"op":"stopall"})).await.status(), 200);
        assert!(b.stopped()?);
        assert_eq!(
            call(h.clone(), json!({"op":"startall"})).await.status(),
            200
        );
        assert!(!b.stopped()?);
        assert_eq!(call(h.clone(), json!({"op":"logout"})).await.status(), 200);
        assert_eq!(call(h, json!({"op":"snapshot"})).await.status(), 401);
        Ok(())
    }

    #[test]
    fn member_job_bodies_stay_private() -> Result<()> {
        let b = crate::tests::fixture();
        b.job_command("UMEMBER", "D1", "1", "!background_work", "private question")?;
        let view = b.dashboard()?;
        assert!(!view.to_string().contains("private question"));
        assert_eq!(view["jobs"][0]["state"], "queued");
        let id = &view["jobs"][0]["id"];
        b.administer(&json!({"op":"pause","user":"UMEMBER","target":id}))?;
        assert!(
            b.administer(&json!({"op":"resume","user":"UMEMBER","target":id}))
                .is_err()
        );
        Ok(())
    }
}

#[test]
fn owner_controls_never_export_other_memories() -> Result<()> {
    let b = crate::tests::fixture();
    b.memory("UMEMBER", "D2", "!remember", "private member note")?;
    b.project("UOWNER", "project Tandem: next: demo")?;
    let view = b.dashboard()?;
    let note = &view["ops"]["memory"][0];
    assert!(s(&note["text"]).contains("demo"));
    assert!(!view.to_string().contains("private member note"));
    b.administer(&json!({"op":"edit_memory","target":format!("{} revised",s(&note["id"]))}))?;
    assert_eq!(b.dashboard()?["ops"]["memory"][0]["text"], "revised");
    b.administer(&json!({"op":"policy","target":"web","cents":300,"mode":"owner"}))?;
    assert_eq!(b.feature_limit("web")?, 3_000_000);
    assert!(
        b.administer(&json!({"op":"policy","target":"web","cents":2501,"mode":"everyone"}))
            .is_err()
    );
    Ok(())
}

#[test]
fn grouped_reports_do_not_export_channel_text() -> Result<()> {
    let b = crate::tests::fixture();
    for user in ["UOWNER", "UA"] {
        b.product_feedback(user, "C1", "bug report: missing images in project violet")?;
    }
    let view = b.dashboard()?;
    let reports = &view["requests"];
    assert_eq!(reports[0]["count"], 2);
    assert!(!view.to_string().contains("violet"));
    b.administer(&json!({"op":"resolve_request","target":reports[0]["id"]}))?;
    assert_eq!(b.db.live_count("request:")?, 0);
    b.product_feedback("UOWNER", "D1", "feature request: group identical reminders")?;
    assert!(b.dashboard()?.to_string().contains("identical reminders"));
    b.product_feedback("UOWNER", "D1", "feature request: test secret key first")?;
    assert!(!b.dashboard()?.to_string().contains("secret key"));
    Ok(())
}
