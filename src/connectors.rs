// Optional owner integrations. No provider key, inbox, or write operation is a model tool.
use crate::{
    tools::{notice, request},
    *,
};
use reqwest::Url;

fn email_target(to: &str) -> Result<&str> {
    let to = to.trim();
    let to = to
        .strip_prefix("<mailto:")
        .and_then(|t| t.strip_suffix('>'))
        .map(|t| t.split('|').next().unwrap_or(""))
        .unwrap_or(to);
    if to.len() > 254
        || !to
            .split_once('@')
            .is_some_and(|(a, b)| !a.is_empty() && !b.contains('@') && b.contains('.'))
        || !to
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+_-@".contains(&b))
    {
        return Err(notice("use one email address."));
    }
    Ok(to)
}

fn mail_url(inbox: &str, path: &[&str]) -> Result<Url> {
    let mut url = Url::parse("https://api.agentmail.to/v0/inboxes/")?;
    ensure!(
        path.iter().all(|v| !matches!(*v, "" | "." | "..")
            && v.len() <= 400
            && !v.contains(['/', '\\', '\r', '\n'])),
        "invalid mail identifier"
    );
    url.path_segments_mut()
        .unwrap()
        .pop_if_empty()
        .push(inbox)
        .extend(path);
    Ok(url)
}

fn mail_config() -> Result<(String, String)> {
    let key = var("AGENTMAIL_API_KEY");
    let inbox = var("AGENTMAIL_INBOX");
    if key.is_empty() || inbox.is_empty() {
        return Err(notice("AgentMail isn’t connected."));
    }
    Ok((key, inbox))
}

impl Bot {
    pub async fn find_emoji(&self, term: &str) -> Result<String> {
        if !(2..=48).contains(&term.len())
            || projects::private(term)
            || !term
                .chars()
                .all(|c| c.is_alphanumeric() || " _-".contains(c))
        {
            return Err(notice("give me a short emoji search term."));
        }
        if let Ok(names) = self.workspace_emoji(term).await
            && !names.is_empty()
        {
            return Ok(names);
        }
        let key = format!("web:emoji:{}", intelligence::fingerprint(&[term]));
        let _guard = self.flight(&key).await;
        if let Some(cached) = self.db.get(&key)?.as_str() {
            return Ok(cached.into());
        }
        let data = request(
            self.http
                .get("https://emojis.raygen.dev/v1/search")
                .query(&[("q", term), ("limit", "6"), ("mode", "hybrid")])
                .timeout(Duration::from_secs(5)),
            "Emoji search",
            64000,
        )
        .await?;
        let result = data["results"]
            .as_array()
            .context("emoji results")?
            .iter()
            .take(6)
            .filter_map(|v| {
                let name = emoji::name(s(&v["name"])).ok()?;
                Some(format!(":{name}: {}", cut(s(&v["summary"]), 95)))
            })
            .collect::<Vec<_>>()
            .join("\n");
        if result.is_empty() {
            return Ok("no matching emoji found.".into());
        }
        self.db.put(&key, &json!(result), 3600)?;
        Ok(result)
    }

    pub async fn inbox(&self, cmd: &str, id: &str) -> Result<String> {
        let (key, inbox) = mail_config()?;
        if cmd == "!mail_attachment" {
            let (msg, file) = id
                .split_once(' ')
                .ok_or_else(|| notice("give a message ID and an attachment ID."))?;
            let data = request(
                self.http
                    .get(mail_url(&inbox, &["messages", msg, "attachments", file])?)
                    .bearer_auth(key),
                "AgentMail",
                64000,
            )
            .await?;
            let download = Url::parse(s(&data["download_url"]))?;
            ensure!(
                download.scheme() == "https"
                    && download.username().is_empty()
                    && download.password().is_none(),
                "invalid download link"
            );
            return Ok(format!(
                "{} · temporary private download, don’t share this link.\n{download}",
                s(&data["filename"])
            ));
        }
        let collection = if cmd == "!mail_threads" {
            "threads"
        } else {
            "messages"
        };
        let mut path = vec![collection];
        if !id.is_empty() {
            path.push(id)
        }
        let mut url = mail_url(&inbox, &path)?;
        if id.is_empty() {
            url.query_pairs_mut().append_pair("limit", "10");
        }
        let data = request(self.http.get(url).bearer_auth(key), "AgentMail", 1_000_000).await?;
        let rows = if id.is_empty() {
            data[collection].as_array().context("mail list")?.as_slice()
        } else if collection == "threads" {
            data["messages"]
                .as_array()
                .context("thread messages")?
                .as_slice()
        } else {
            std::slice::from_ref(&data)
        };
        let mut result = Vec::new();
        for row in rows {
            let field = if collection == "threads" && id.is_empty() {
                "thread_id"
            } else {
                "message_id"
            };
            let mut content = if id.is_empty() {
                cut(s(&row["preview"]), 160)
            } else {
                s(&row["text"]).to_owned()
            };
            if !id.is_empty() {
                for file in row["attachments"].as_array().into_iter().flatten() {
                    content.push_str(&format!(
                        "\n{} · get email attachment {} {}",
                        s(&file["filename"]),
                        s(&row["message_id"]),
                        s(&file["attachment_id"])
                    ))
                }
            }
            result.push(format!(
                "{} · {} · {}\n{}\n{}",
                s(&row["timestamp"]),
                s(&row["from"]),
                s(&row["subject"]),
                s(&row[field]),
                content
            ));
        }
        if result.is_empty() {
            return Ok("no mail found.".into());
        }
        Ok(result.join("\n\n"))
    }

    pub async fn stage_connector(
        &self,
        channel: &str,
        cmd: &str,
        args: &str,
    ) -> Result<(String, String)> {
        let (preview, record) = {
            let (key, inbox) = mail_config()?;
            let (file, args) = if cmd == "!email_file" {
                let (id, rest) = args
                    .split_once(' ')
                    .ok_or_else(|| notice("supply your Slack file ID before the address."))?;
                (Some(workspace::slack_id(id, 'F')?), rest)
            } else {
                (None, args)
            };
            let parts = args.splitn(3, '|').map(str::trim).collect::<Vec<_>>();
            let (target, title, body) = match (cmd, parts.as_slice()) {
                ("!email" | "!email_file", [address, subject, body])
                    if !subject.is_empty()
                        && subject.len() <= 180
                        && !subject.contains(['\r', '\n']) =>
                {
                    (email_target(address)?, subject.to_string(), body)
                }
                ("!reply_email", [message, body]) => {
                    let msg = request(
                        self.http
                            .get(mail_url(&inbox, &["messages", message])?)
                            .bearer_auth(key),
                        "AgentMail",
                        1_000_000,
                    )
                    .await?;
                    ensure!(msg["message_id"] == *message, "unexpected email");
                    (
                        *message,
                        format!("Reply to {} · {}", s(&msg["from"]), s(&msg["subject"])),
                        body,
                    )
                }
                _ => {
                    return Err(notice(
                        "use !email address | subject | message or !reply_email message_id | message.",
                    ));
                }
            };
            if body.is_empty() || body.len() > 2500 {
                return Err(notice("provide up to 2500 bytes of text."));
            }
            let mut record = json!({"cmd":if file.is_some(){"!email"}else{cmd},"target":target,"inbox":inbox,"title":title,"body":body});
            let mut preview = format!("From {inbox} · {target}\n{title}\n{body}");
            if let Some(file) = file {
                use sha2::Digest;
                let (mime, bytes) = self.slack_file(&self.owner, file).await?;
                let suffix = match mime.as_str() {
                    "image/png" => "png",
                    "image/jpeg" => "jpg",
                    "image/webp" => "webp",
                    _ if std::str::from_utf8(&bytes).is_ok() && !bytes.contains(&0) => "txt",
                    _ => return Err(notice("use a text or image attachment.")),
                };
                let filename = format!("{file}.{suffix}");
                preview.push_str(&format!("\nAttach {filename} ({} bytes)", bytes.len()));
                record["file"] = json!({"id":file,"name":filename,"sha":hex::encode(sha2::Sha256::digest(&bytes))});
            }
            (preview, record)
        };
        let key = id();
        self.db
            .put(&format!("outbox:{channel}:{key}"), &record, 600)?;
        Ok((
            format!("{preview}\n\nReview before confirming. Expires in 10 minutes."),
            key,
        ))
    }

    pub async fn send_connector(&self, p: &Value, key: &str) -> Result<String> {
        ensure!(!self.stopped()? && self.consented(&self.owner)?, "disabled");
        let op = s(&p["cmd"]);
        let target = s(&p["target"]);
        self.audit(&self.owner, &format!("approved {op}"));
        if op == "!emoji" {
            return self.submit_emoji(p).await;
        }
        let (auth, inbox) = mail_config()?;
        ensure!(p["inbox"] == inbox, "inbox changed");
        let (url, mut body) = match op {
            "!email" => (
                mail_url(&inbox, &["messages", "send"])?,
                json!({"to":[email_target(target)?],"subject":p["title"],"text":p["body"]}),
            ),
            "!reply_email" => (
                mail_url(&inbox, &["messages", target, "reply"])?,
                json!({"text":p["body"]}),
            ),
            _ => return Err(notice("unknown email action.")),
        };
        if let Some(file) = p["file"]["id"].as_str() {
            use base64::{Engine, engine::general_purpose::STANDARD};
            use sha2::Digest;
            let (_, bytes) = self.slack_file(&self.owner, file).await?;
            ensure!(
                p["file"]["sha"] == hex::encode(sha2::Sha256::digest(&bytes)),
                "attachment changed"
            );
            body["attachments"] =
                json!([{"filename":p["file"]["name"],"content":STANDARD.encode(bytes)}]);
        }
        ensure!(!self.stopped()? && self.consented(&self.owner)?, "disabled");
        request(
            self.http
                .post(url)
                .bearer_auth(auth)
                .header("Idempotency-Key", key)
                .json(&body),
            "AgentMail",
            64000,
        )
        .await?;
        Ok("sent.".into())
    }
}

#[test]
fn address_link_is_not_a_recipient_override() -> Result<()> {
    assert_eq!(
        email_target("<mailto:me@example.org|other@example.org>")?,
        "me@example.org"
    );
    assert!(email_target("a@b.co,evil@evil.org").is_err());
    assert!(email_target("a@b.co\nBcc:x@y.co").is_err());
    assert!(mail_url("x", &["messages", "../send"]).is_err());
    assert!(emoji::name(":a/b:").is_err());
    Ok(())
}
