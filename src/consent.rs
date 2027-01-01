// Unapproved text stays in a bounded, short-lived memory queue. Never log it.
use crate::*;
pub struct Pending {
    user: String,
    channel: String,
    pub thread: String,
    event_ts: String,
    pub text: String,
    nonce: String,
    session: Value,
    pub token: String,
    expires: i64,
}

impl Pending {
    pub fn belongs_to(&self, user: &str) -> bool {
        self.user == user
    }
}
// Don't invite bystanders for ordinary questions in somebody else's thread.
pub fn addressed(prompt: &str) -> bool {
    let q = prompt.trim().to_ascii_lowercase();
    (q == "breezy"
        || ["breezy ", "breezy,", "hey breezy", "breezy?"]
            .iter()
            .any(|p| q.starts_with(p)))
        && q.len() <= 12000
}
// Slack sends plain-text greetings as message events.
pub fn called(text: &str) -> bool {
    let q = text.trim().to_ascii_lowercase();
    if let Some(prefix) = q
        .trim_end_matches(['!', '?', '.', ' '])
        .strip_suffix("breezy")
    {
        let greeting = prefix.trim_end_matches([',', ' ', '!']);
        if greeting != prefix
            && (matches!(
                greeting,
                "hi" | "hey" | "hello" | "sup" | "what's up" | "whats up"
            ) || greeting
                .strip_prefix("yo")
                .is_some_and(|r| r.bytes().all(|b| b == b'o')))
        {
            return true;
        }
    }
    let Some(rest) = q
        .strip_prefix("hey breezy")
        .or_else(|| q.strip_prefix("breezy"))
    else {
        return false;
    };
    if !rest.starts_with([' ', ',', ':', '?', '!']) {
        return false;
    }
    let direct = rest.starts_with([',', ':']) || q.starts_with("hey breezy");
    let rest = rest.trim_start_matches([' ', ',', ':', '?', '!']);
    !rest.is_empty()
        && !agent::quiet(rest)
        && (direct
            || ![
                "is ",
                "was ",
                "has ",
                "seems ",
                "looks ",
                "didn’t ",
                "doesn’t ",
                "doesn't ",
                "didn't ",
            ]
            .iter()
            .any(|part| rest.starts_with(part)))
}

// A tag can be the subject of a question or its addressee.
pub fn aside(text: &str) -> bool {
    let q = text.trim().to_ascii_lowercase();
    if [
        "anyone ",
        "anybody ",
        "who wants ",
        "hey everyone",
        "hey folks",
        "hey guys",
        "breezy is ",
        "breezy was ",
        "breezy has ",
        "the bot is ",
        "thanks ",
        "thank you ",
    ]
    .iter()
    .any(|phrase| q.starts_with(phrase))
        || q.contains("<!")
        || q.starts_with("hey ") && q.contains(',')
    {
        return true;
    }
    if let Some((before, _)) = q.split_once("<@") {
        return !community::pointer(text)
            && !community::asks_activity(&q)
            && ![
                "about ",
                "of ",
                "by ",
                "on ",
                "who is ",
                "who's ",
                "whos ",
                "look up ",
                "find member ",
                "does ",
                "did ",
                "has ",
            ]
            .iter()
            .any(|phrase| before.ends_with(phrase));
    }
    false
}

pub fn continuation(text: &str) -> bool {
    let q = text.trim().to_ascii_lowercase();
    if agent::quiet(&q) || q.contains("<@") || q.len() > 12000 {
        return false;
    }
    let q = q.trim_end_matches(['!', '?', '.', ' ']);
    agent::follow_up(q)
        || matches!(
            q,
            "go ahead"
                | "yea go ahead"
                | "yes do it"
                | "do it"
                | "go for it"
                | "try that"
                | "yep do that"
                | "read it"
                | "check it"
                | "open it"
                | "do that"
                | "and then"
                | "why"
                | "how so"
                | "say more"
                | "go deeper"
                | "link"
                | "links"
                | "send the link"
                | "send me the link"
                | "send links"
                | "show the urls"
                | "raw links"
        )
        || [
            "can u ",
            "could u ",
            "can you also ",
            "can you check ",
            "could you also ",
            "and also ",
            "what about ",
            "how about ",
            "now check ",
            "look at ",
            "check the ",
            "open the ",
            "read the ",
            "search slack ",
            "search for ",
            "go through ",
            "i meant ",
            "i mean ",
            "no i meant ",
            "actually ",
            "use that ",
            "do the same ",
            "make it ",
            "show me ",
            "try it ",
            "go ahead and ",
        ]
        .iter()
        .any(|v| q.starts_with(v))
}

pub fn candidate(prompt: &str) -> bool {
    let p = prompt.trim().to_lowercase();
    if agent::quiet(&p) || p.contains("<@") || p.len() > 12000 {
        return false;
    }
    continuation(&p)
        || economy::steer(&p).is_some()
        || p.starts_with("breezy")
        || p.starts_with("hey breezy")
        || [
            "can you ",
            "could you ",
            "would you ",
            "please ",
            "how do ",
            "how can ",
            "why ",
            "what about ",
            "what if ",
            "and what ",
            "explain ",
            "show me ",
            "give me ",
            "tell me ",
            "make it ",
            "try again",
            "go on",
            "continue",
            "elaborate",
            "expand on ",
            "draw ",
            "generate an image ",
            "summarize ",
            "search the web ",
        ]
        .iter()
        .any(|s| p.starts_with(s))
        || (p.ends_with('?')
            && !["anyone ", "anybody ", "hey ", "are we ", "who wants "]
                .iter()
                .any(|s| p.starts_with(s)))
}

impl Bot {
    pub fn prune_pending(&self) {
        self.pending
            .lock()
            .unwrap()
            .retain(|_, p| p.expires > now());
    }

    fn permission_key(&self, user: &str) -> String {
        format!("permission:{}:{user}", self.team)
    }
    pub fn consented(&self, user: &str) -> Result<bool> {
        Ok(self.db.get(&self.permission_key(user))? == true && self.enabled(user)?)
    }
    pub fn set_consent(&self, user: &str, allow: bool) -> Result<()> {
        // No renewal timer. The member can revoke this at any time.
        let ttl = i64::MAX - now() - DAY;
        if !allow {
            self.db.take(&self.permission_key(user))?;
            self.forget_github(user)?;
            self.db.clear(&format!("visual:{user}:"))?;
            self.db.clear(&format!("input:relay:{user}:"))?;
            self.db.clear_glob(&format!("obs:*:*:*:{user}"))?;
            self.db
                .clear_glob(&format!("input:observer:*:*:*:{user}"))?;
            self.db.clear_glob(&format!("input:channels:*:*:{user}"))?;
        }
        self.db.put(&format!("member:{user}"), &json!(allow), ttl)?;
        if allow {
            self.db.put(&self.permission_key(user), &json!(true), ttl)?;
        }
        self.pending
            .lock()
            .unwrap()
            .retain(|_, p| !p.belongs_to(user));
        Ok(())
    }

    pub async fn invite(
        &self,
        user: &str,
        channel: &str,
        thread: &str,
        text: &str,
        token: &str,
        event_ts: &str,
    ) -> Result<()> {
        self.prune_pending();
        let history = format!("history:{channel}:{thread}:{user}");
        let session = self.db.get(&format!("watch:{channel}:{thread}"))?["generation"].clone();
        // A private Slack prompt can disappear on reload. A direct retry must
        // resurface it, even when another conversation has an unanswered card.
        let nonce = {
            let mut pending = self.pending.lock().unwrap();
            if let Some(old) = pending
                .get(&history)
                .filter(|p| p.session == session && p.text == text)
            {
                old.nonce.clone()
            } else {
                if pending.values().filter(|p| p.belongs_to(user)).count() >= 4
                    && let Some(oldest) = pending
                        .iter()
                        .filter(|(_, p)| p.belongs_to(user))
                        .min_by_key(|(_, p)| p.expires)
                        .map(|(k, _)| k.clone())
                {
                    pending.remove(&oldest);
                }
                if pending.len() >= 128 && !pending.contains_key(&history) {
                    return Ok(());
                }
                let nonce = id();
                pending.insert(
                    history,
                    Pending {
                        user: user.into(),
                        channel: channel.into(),
                        thread: thread.into(),
                        event_ts: event_ts.into(),
                        text: text.into(),
                        token: token.into(),
                        nonce: nonce.clone(),
                        session,
                        expires: now() + 600,
                    },
                );
                nonce
            }
        };
        let hint = "use Breezy across this workspace? requests, attached files and relevant thread context go to OpenAI. replies and 30-day thread notes are shared here. DM “opt out” anytime.";
        let choice = |name: &str, label: &str| json!({"type":"button","action_id":name,"value":nonce,"text":{"type":"plain_text","text":label}});
        let mut card = json!({"channel":channel,"text":hint,"blocks":[
            {"type":"section","text":{"type":"plain_text","text":hint}},
            {"type":"actions","elements":[choice("breezy_allow","Agree and continue"),choice("breezy_deny","No thanks")]}]});
        // A top-level ephemeral message must not be the only reply in a hidden thread.
        if event_ts != thread {
            card["thread_ts"] = json!(thread);
        }
        let method = if channel.starts_with('D') {
            "chat.postMessage"
        } else {
            card["user"] = json!(user);
            "chat.postEphemeral"
        };
        if let Err(e) = self.slack(method, card).await {
            self.pending.lock().unwrap().retain(|_, p| p.nonce != nonce);
            return Err(e);
        }
        self.metric("invited");
        Ok(())
    }

    pub fn resolve(
        &self,
        user: &str,
        channel: &str,
        nonce: &str,
        allow: bool,
    ) -> Result<Option<Pending>> {
        let p = {
            let mut queue = self.pending.lock().unwrap();
            let Some(key) = queue
                .iter()
                .find(|(_, p)| p.user == user && p.channel == channel && p.nonce == nonce)
                .map(|(k, _)| k.clone())
            else {
                return Ok(None);
            };
            queue.remove(&key).unwrap()
        };
        if p.expires <= now() {
            return Ok(None);
        }
        self.set_consent(user, allow)?;
        self.metric(if allow { "approved" } else { "rejected" });
        Ok(Some(p))
    }

    pub async fn finish_invite(
        &self,
        body: &Value,
        user: &str,
        channel: &str,
        nonce: &str,
        allow: bool,
    ) -> Result<()> {
        let Some(p) = self.resolve(user, channel, nonce, allow)? else {
            return Ok(());
        };
        // Only use Slack's signed action callback to clear this person's prompt.
        if let Some(url) = body["response_url"]
            .as_str()
            .filter(|url| url.starts_with("https://hooks.slack.com/actions/"))
        {
            let payload = if allow {
                json!({"delete_original":true})
            } else {
                json!({"replace_original":true,"text":"i’ll stay quiet. DM “opt in” if you change your mind.","blocks":[]})
            };
            let _ = self
                .http
                .post(url)
                .timeout(Duration::from_secs(2))
                .json(&payload)
                .send()
                .await;
        }
        if !allow || self.stopped()? || self.banned(user)? || !self.consented(user)? {
            return Ok(());
        }
        let watch = format!("watch:{channel}:{}", p.thread);
        let current = self.db.get(&watch)?;
        let cmd = bot::route(&p.text).0;
        if current["generation"] != p.session
            && (p.session.is_string() || current["active"] != true)
        {
            return Ok(());
        }
        if cmd == "!enable" {
            return self
                .post(channel, &p.thread, "you’re in. ask me anytime.", vec![])
                .await;
        }
        if cmd == "!bookmark" {
            self.db.put(
                &format!("bookmark:history:{channel}:{}:{user}", p.thread),
                &json!(format!("{}.000000", now())),
                30 * DAY,
            )?;
            return self
                .post(channel, &p.thread, "marked your place for 30 days.", vec![])
                .await;
        }
        if cmd == "!join" {
            return self
                .join_thread(channel, &p.thread, user, &p.event_ts)
                .await;
        }
        self.answer(
            user,
            channel,
            &p.thread,
            &p.text,
            &p.token,
            false,
            &p.event_ts,
        )
        .await
    }

    // Keep enough routing state to follow a reply without putting channel
    // results, control commands or private answers in shared model history.
    pub fn follow_thread(&self, channel: &str, thread: &str, user: &str, ts: &str) -> Result<()> {
        if channel.starts_with('D') || self.cancelled() {
            return Ok(());
        }
        let key = format!("watch:{channel}:{thread}");
        let mut state = self.db.get(&key)?;
        if state["active"] != true || state["private_lookup"] == true {
            state = json!({"active":true,"generation":id()});
        }
        if state["user"] != user {
            state["reply"] = Value::Null;
            state["repo"] = Value::Null;
        }
        state["user"] = json!(user);
        state["at"] = json!(now());
        state["last_event"] = json!(ts);
        state["seen"] = json!(ts);
        self.db.put(&key, &state, 7 * DAY)
    }

    pub async fn join_thread(
        &self,
        channel: &str,
        thread: &str,
        user: &str,
        ts: &str,
    ) -> Result<()> {
        if channel.starts_with('D') {
            let key = format!("watch:{channel}:{thread}");
            if self.db.get(&key)?["active"] != true {
                self.db
                    .put(&key, &json!({"active":true,"generation":id()}), 7 * DAY)?;
            }
        } else {
            self.follow_thread(channel, thread, user, ts)?;
        }
        self.post(
            channel,
            thread,
            "got it, i’ll follow your questions here.",
            vec![],
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn single_use_invitation_bound_to_person_channel_and_workspace() -> Result<()> {
        let b = crate::tests::fixture();
        b.invite(
            "UNEW",
            "C1",
            "1.0",
            "secret question",
            "secret token",
            "1.1",
        )
        .await?;
        let card = b.db.get("mock:chat.postEphemeral")?;
        assert!(!card.to_string().contains("secret"));
        let nonce = s(&card["blocks"][1]["elements"][0]["value"]);
        b.invite("UNEW", "C2", "2.0", "other", "", "2.0").await?;
        assert_eq!(b.pending.lock().unwrap().len(), 2);
        assert!(b.resolve("UOTHER", "C1", nonce, true)?.is_none());
        assert!(b.resolve("UNEW", "C2", nonce, true)?.is_none());
        assert!(!b.consented("UNEW")?);
        assert!(b.resolve("UNEW", "C1", nonce, true)?.is_some());
        assert!(b.resolve("UNEW", "C1", nonce, false)?.is_none());
        assert!(b.consented("UNEW")?);
        assert!(b.pending.lock().unwrap().is_empty());
        assert!(b.db.get("permission:OTHER:UNEW")?.is_null());
        b.invite("UFRESH", "C1", "1.0", "hello", "", "1.0").await?;
        let mut queue = b.pending.lock().unwrap();
        let item = queue.values_mut().next().unwrap();
        item.expires = now();
        let nonce = item.nonce.clone();
        drop(queue);
        assert!(b.resolve("UFRESH", "C1", &nonce, true)?.is_none());
        assert!(!b.consented("UFRESH")?);
        Ok(())
    }
    #[test]
    fn only_invite_likely_questions() {
        for p in [
            "thanks!",
            "anyone free?",
            "hi <@UOTHER> can you explain?",
            "great",
            "hey Sam, lunch?",
        ] {
            assert!(!candidate(p));
        }
        for p in ["Can you elaborate?", "how about Rust?", "Breezy help me"] {
            assert!(candidate(p));
        }
    }
}
