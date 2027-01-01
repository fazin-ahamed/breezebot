// Only the signed Slack event can stage a DM. There is no model-callable send tool.
use crate::{
    bot::{button, section},
    tools::{explain, notice},
    *,
};

pub fn request<'a>(lower: &str, text: &'a str) -> Option<&'a str> {
    [
        "dm ",
        "dm as me ",
        "send as me to ",
        "message ",
        "send a dm to ",
        "send a message to ",
        "send a direct message to ",
    ]
    .into_iter()
    .find_map(|prefix| {
        lower
            .strip_prefix(prefix)?
            .trim_start()
            .starts_with("<@")
            .then(|| text[prefix.len()..].trim_start())
    })
}

impl Bot {
    fn relay_allowed(&self, user: &str, target: &str) -> Result<()> {
        if self.cancelled()
            || user == target
            || target == self.id
            || target == "USLACKBOT"
            || !self.consented(user)?
            || self.banned(user)?
            || self.banned(target)?
            || self.db.get(&format!("member:{target}"))? == false
            || self.db.get(&format!("relay-off:{target}"))? == true
        {
            return Err(notice("i can’t deliver a DM to that account."));
        }
        Ok(())
    }

    async fn relay_name(&self, id: &str) -> Result<String> {
        let data = self.slack("users.info", json!({"user":id})).await?;
        let u = &data["user"];
        if u["id"] != id
            || u["team_id"] != self.team
            || u["deleted"] != false
            || u["is_bot"] != false
            || u["is_app_user"] == true
            || u["is_stranger"] == true
        {
            return Err(notice("choose an active member of this workspace."));
        }
        let label = [&u["profile"]["display_name"], &u["real_name"], &u["name"]]
            .into_iter()
            .map(s)
            .map(str::trim)
            .find(|v| !v.is_empty())
            .unwrap_or(id);
        let name: String = label
            .chars()
            .filter(|c| {
                !c.is_control()
                    && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'<'|'>')
            })
            .take(48)
            .collect();
        Ok(name)
    }

    pub async fn preview_relay(
        &self,
        user: &str,
        channel: &str,
        thread: &str,
        args: &str,
    ) -> Result<()> {
        if !channel.starts_with('D') {
            return Err(notice(
                "DM me “dm @member your message” to preview it privately.",
            ));
        }
        let (tag, rest) = args
            .split_once('>')
            .filter(|(tag, _)| tag.starts_with("<@"))
            .ok_or_else(|| notice("try “dm @member your message”."))?;
        let target = research::member(&tag[2..])?;
        let body = rest.trim_start_matches([':', ',']).trim();
        if body.is_empty() || body.len() > 2500 || projects::private(body) {
            return Err(notice(
                "write a short message without secrets after the @mention.",
            ));
        }
        self.relay_allowed(user, target)?;
        let (sender, recipient) = tokio::try_join!(self.relay_name(user), self.relay_name(target))?;
        self.relay_allowed(user, target)?;
        let key = id();
        let pending = format!("input:relay:{user}:{channel}:{key}");
        self.db.put(
            &pending,
            &json!({"target":target,"sender":sender,"recipient":recipient,"body":body}),
            600,
        )?;
        let label = format!(
            "DM to {recipient} ({target}) from {sender} ({user}) via Breezy · expires in 10 min"
        );
        let result=self.slack("chat.postMessage",json!({"channel":channel,"thread_ts":thread,
            "text":format!("{label}\n{body}"),"mrkdwn":false,"parse":"none","unfurl_links":false,"unfurl_media":false,
            "blocks":[section(&label),section(body),json!({"type":"actions","elements":[button("relay_send","Send DM",&key),button("relay_cancel","Discard",&key)]})]})).await;
        if result.is_err() {
            self.db.take(&pending)?;
        }
        result.map(|_| ())
    }

    async fn deliver_relay(&self, user: &str, p: &Value) -> Result<String> {
        let target = s(&p["target"]);
        self.relay_allowed(user, target)?;
        let (sender, recipient) = tokio::try_join!(self.relay_name(user), self.relay_name(target))?;
        if p["sender"] != sender || p["recipient"] != recipient {
            return Err(notice("a profile changed. preview the DM again."));
        }
        let dest = self
            .slack("conversations.open", json!({"users":target}))
            .await?;
        let channel = workspace::slack_id(s(&dest["channel"]["id"]), 'D')?;
        self.relay_allowed(user, target)?;
        let day = now() / DAY;
        if !self.db.charge_all(&[
            (&format!("relay:{day}:{user}"), 1, 12),
            (&format!("relay:{day}:{user}:{target}"), 1, 3),
            (&format!("inbox:{day}:{target}"), 1, 12),
        ])? {
            return Err(notice("daily DM limit reached."));
        }
        let from = format!("From {sender} ({user}) via Breezy");
        let body = s(&p["body"]);
        self.slack("chat.postMessage",json!({"channel":channel,"username":format!("{sender} via Breezy"),
            "text":format!("{from}\n{body}"),"mrkdwn":false,"parse":"none","unfurl_links":false,"unfurl_media":false,
            "blocks":[section(&from),section(body),{"type":"context","elements":[{"type":"plain_text","text":"Reply “stop relay DMs” to mute these messages."}]}]})).await?;
        self.metric("relays");
        Ok(format!("sent to {recipient}."))
    }

    pub async fn finish_relay(
        &self,
        user: &str,
        channel: &str,
        key: &str,
        ts: &str,
        send: bool,
    ) -> Result<()> {
        if !channel.starts_with('D') || ts.is_empty() || !self.consented(user)? {
            return Ok(());
        }
        let p = self
            .db
            .take(&format!("input:relay:{user}:{channel}:{key}"))?;
        if p.is_null() {
            return Ok(());
        }
        let result = if send {
            self.deliver_relay(user, &p)
                .await
                .unwrap_or_else(|e| explain(&e))
        } else {
            "discarded.".into()
        };
        self.slack(
            "chat.update",
            json!({"channel":channel,"ts":ts,"text":result,"blocks":[section(&result)]}),
        )
        .await?;
        Ok(())
    }
}
