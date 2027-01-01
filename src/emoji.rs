use crate::{tools::notice, *};
use image::{ImageFormat, ImageReader, RgbaImage, imageops};
use sha2::Digest;
use std::io::Cursor;

const CHANNEL: &str = "C02T3CU03T3";
const HELP: &str = "attach one PNG, JPEG or WebP with “make this an emoji called breeze”. add aliases after commas.";
const CUSTOMIZE: &str = "https://hackclub.slack.com/customize/emoji";

pub fn name(input: &str) -> Result<&str> {
    let v = input.trim().trim_matches(':');
    if !(1..=64).contains(&v.len())
        || !v
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-+".contains(&b))
    {
        return Err(notice(
            "use letters, numbers, underscores, plus signs and hyphens in emoji names.",
        ));
    }
    Ok(v)
}
fn names(input: &str) -> Result<String> {
    let lower = input.to_ascii_lowercase();
    let mut result = vec![];
    for part in lower.split(',') {
        let value = name(part)?;
        if !result.contains(&value) {
            result.push(value)
        }
    }
    if result.len() > 6 {
        return Err(notice("use one name with up to five aliases."));
    }
    Ok(result.join(","))
}

pub fn attachment_request(text: &str) -> Option<&str> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    [
        "make this an emoji called ",
        "make this an emoji named ",
        "make this an emoji ",
        "turn this into an emoji called ",
        "upload emoji ",
        "add emoji ",
        "emoji ",
        "!emoji upload ",
    ]
    .iter()
    .find_map(|prefix| {
        lower
            .starts_with(prefix)
            .then(|| text[prefix.len()..].trim_end_matches(['.', '?', '!']))
    })
    .or_else(|| {
        matches!(
            lower.as_str(),
            "make this an emoji"
                | "turn this into an emoji"
                | "!emoji"
                | "upload emoji"
                | "add emoji"
        )
        .then_some("")
    })
}

// Decode a single bounded image off the event loop. Re-encoding just the pixels
// discards comments, GPS, original filename and other metadata before sharing.
fn prepare(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    ensure!(
        matches!(
            reader.format(),
            Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
        ),
        "unsupported image"
    );
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode()?;
    let thumb = decoded.thumbnail(128, 128).into_rgba8();
    let mut square = RgbaImage::new(128, 128);
    imageops::replace(
        &mut square,
        &thumb,
        ((128 - thumb.width()) / 2).into(),
        ((128 - thumb.height()) / 2).into(),
    );
    let mut out = Cursor::new(Vec::new());
    square.write_to(&mut out, ImageFormat::Png)?;
    ensure!(out.get_ref().len() < 128 * 1024, "oversize output");
    Ok(out.into_inner())
}

impl Bot {
    async fn emoji_image(&self, file: &str) -> Result<Vec<u8>> {
        static LIMIT: Semaphore = Semaphore::const_new(1);
        let permit = LIMIT
            .try_acquire()
            .map_err(|_| notice("i’m already preparing another emoji. try again shortly."))?;
        let (mime, bytes) = self.slack_file(&self.owner, file).await?;
        if !mime.starts_with("image/") {
            return Err(notice(HELP));
        }
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            prepare(&bytes)
        })
        .await?
        .map_err(|_| notice("use a static PNG, JPEG or WebP up to 2048 × 2048 and 1.5 MB."))
    }

    async fn emoji_destination(&self) -> bool {
        let Ok(data) = self
            .slack("conversations.info", json!({"channel":CHANNEL}))
            .await
        else {
            return false;
        };
        let c = &data["channel"];
        c["id"] == CHANNEL
            && c["name"] == "emojibot"
            && research::public(c)
            && c["is_member"] == true
    }

    pub async fn emoji_request(
        &self,
        user: &str,
        channel: &str,
        thread: &str,
        args: &str,
    ) -> Result<(String, Vec<Value>)> {
        if !self.privileged(user, channel)
            || control::actor().as_deref() != Some(user)
            || !self.consented(user)?
        {
            return Err(notice("only the owner can prepare emoji in a DM."));
        }
        let args = args.trim();
        let fields = args.split_whitespace().collect::<Vec<_>>();
        match fields.as_slice() {
            ["alias", alias, original] => {
                return Ok((
                    format!(
                        "add {} as an alias of :{}: in Slack’s emoji settings.\n{CUSTOMIZE}",
                        name(alias)?,
                        name(original)?
                    ),
                    vec![],
                ));
            }
            ["remove", old] => {
                return Ok((
                    format!(
                        "find :{}: in Slack’s emoji settings and choose delete if you have permission.\n{CUSTOMIZE}",
                        name(old)?
                    ),
                    vec![],
                ));
            }
            _ => {}
        }
        let (raw, file) = args
            .strip_prefix("upload ")
            .and_then(|v| v.rsplit_once(' '))
            .ok_or_else(|| notice(HELP))?;
        if raw.is_empty() {
            return Err(notice(HELP));
        }
        let names = names(raw)?;
        let file = workspace::slack_id(file, 'F')?;
        let png = self.emoji_image(file).await?;
        let primary = names.split(',').next().unwrap();
        let digest = hex::encode(sha2::Sha256::digest(&png));
        let member = self.emoji_destination().await;
        ensure!(self.consented(user)? && !self.cancelled(), "stopped");
        self.upload(channel, thread, &format!("{primary}.png"), png)
            .await?;
        self.metric("local");
        let link = format!("{}archives/{CHANNEL}", self.workspace);
        if !member {
            return Ok((
                format!(
                    "ready. post the PNG in #emojibot with just this caption and choose “as is” in its thread.\n{names}\n{link}"
                ),
                vec![],
            ));
        }
        let key = id();
        self.db.put(
            &format!("outbox:{channel}:{key}"),
            &json!({"cmd":"!emoji","op":"submit","target":file,"names":names,"digest":digest}),
            600,
        )?;
        let button = |action: &str, label: &str| json!({"type":"button","action_id":action,"value":key,"text":{"type":"plain_text","text":label}});
        Ok((
            format!(
                "send this PNG publicly to #emojibot as {names}? you’ll finish in its thread. expires in 10 min."
            ),
            vec![
                button("out_send", "Send to #emojibot"),
                button("out_cancel", "Discard"),
            ],
        ))
    }

    pub async fn submit_emoji(&self, p: &Value) -> Result<String> {
        if p["op"] != "submit" || !self.emoji_destination().await {
            return Err(notice(
                "i can’t submit this. post the prepared PNG in #emojibot yourself.",
            ));
        }
        let caption = names(s(&p["names"]))?;
        let png = self.emoji_image(s(&p["target"])).await?;
        if p["digest"] != hex::encode(sha2::Sha256::digest(&png)) {
            return Err(notice("the image changed. prepare a fresh preview."));
        }
        ensure!(self.consented(&self.owner)? && !self.stopped()?, "disabled");
        let filename = format!("{}.png", caption.split(',').next().unwrap());
        self.upload_with_caption(CHANNEL, "", &filename, png, &caption)
            .await?;
        Ok(format!(
            "submitted to #emojibot. choose “as is” in the thread to finish.\n{}archives/{CHANNEL}",
            self.workspace
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prepares_square_png_and_valid_aliases() -> Result<()> {
        let mut raw = Cursor::new(Vec::new());
        RgbaImage::from_pixel(300, 150, image::Rgba([40, 100, 70, 255]))
            .write_to(&mut raw, ImageFormat::Png)?;
        let bytes = prepare(raw.get_ref())?;
        let result = image::load_from_memory(&bytes)?.into_rgba8();
        assert_eq!(result.dimensions(), (128, 128));
        assert_eq!(result[(0, 0)][3], 0);
        assert_eq!(result[(64, 64)][3], 255);
        assert!(prepare(b"not a picture").is_err());
        assert_eq!(
            names(attachment_request("Make this an emoji called :Wind:, breeze,wind!").unwrap())?,
            "wind,breeze"
        );
        assert!(names("quiet,<!here>").is_err());
        assert!(attachment_request("explain this screenshot").is_none());
        Ok(())
    }

    #[tokio::test]
    async fn emoji_handoff_requires_owner_membership_and_one_confirmation() -> Result<()> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let b = crate::tests::fixture();
        let mut raw = Cursor::new(Vec::new());
        RgbaImage::new(32, 32).write_to(&mut raw, ImageFormat::Png)?;
        b.db.put("fixture:files.info", &json!({
            "file":{"id":"F12345","user":"UOWNER","url_private_download":"https://files.slack.com/files-pri/x","mimetype":"image/png","size":raw.get_ref().len(),"is_external":false},
            "fixture_base64":STANDARD.encode(raw.get_ref())
        }), DAY)?;
        let event = |ts: &str, user: &str| {
            json!({"event":{
                "user":user,"channel":"D1","type":"message","ts":ts,"subtype":"file_share",
                "text":"make this an emoji called breeze, wind","files":[{"id":"F12345"}]
            }})
        };
        b.handle(&event("1.1", "UA")).await?;
        assert!(b.db.get("mock:files.info")?.is_null());
        b.handle(&event("1.2", "UOWNER")).await?;
        let preview = b.db.take("mock:files.completeUploadExternal")?;
        assert_eq!(preview["channel_id"], "D1");
        assert_eq!(preview["files"][0]["title"], "breeze.png");
        assert!(preview["initial_comment"].is_null());
        assert_eq!(b.db.live_count("outbox:")?, 0);
        assert!(s(&b.db.get("mock:chat.postMessage")?["text"]).contains("breeze,wind"));
        b.db.put(
            "fixture:conversations.info",
            &json!({"channel":{
                "id":CHANNEL,"name":"emojibot","is_member":true,"is_channel":true,
                "is_private":false,"is_archived":false,"is_ext_shared":false
            }}),
            DAY,
        )?;
        b.handle(&event("1.3", "UOWNER")).await?;
        assert_eq!(
            b.db.take("mock:files.completeUploadExternal")?["channel_id"],
            "D1"
        );
        let msg = b.db.get("mock:chat.postMessage")?;
        let actions = msg["blocks"].as_array().unwrap().last().unwrap();
        let key = s(&actions["elements"][0]["value"]);
        assert!(!key.is_empty());
        b.send_draft("D1", key, true).await?;
        let posted = b.db.take("mock:files.completeUploadExternal")?;
        assert_eq!(posted["channel_id"], CHANNEL);
        assert_eq!(posted["initial_comment"], "breeze,wind");
        assert!(posted["thread_ts"].is_null());
        assert_eq!(
            b.send_draft("D1", key, true).await?,
            "Already used or expired."
        );
        assert!(b.db.get("mock:files.completeUploadExternal")?.is_null());
        assert!(b.db.get("mock:ai")?.is_null());
        Ok(())
    }
}

// A workspace can have tens of thousands of emoji. Borrow each URL only
// while decoding, then keep one newline-delimited name index for the team.
fn directory(bytes: &[u8]) -> Result<String> {
    use serde_json::value::RawValue;
    let data: HashMap<&str, &RawValue> = serde_json::from_slice(bytes)?;
    ensure!(
        data.get("ok").is_some_and(|v| v.get() == "true"),
        "emoji list unavailable"
    );
    let entries: HashMap<String, &RawValue> =
        serde_json::from_str(data.get("emoji").context("emoji map")?.get())?;
    let mut names = entries
        .into_keys()
        .filter(|n| name(n).is_ok_and(|clean| clean == n))
        .collect::<Vec<_>>();
    names.sort_unstable();
    Ok(names.join("\n"))
}

impl Bot {
    pub(crate) async fn workspace_emoji(&self, term: &str) -> Result<String> {
        let term = term.to_ascii_lowercase();
        let words = term.split_whitespace().collect::<Vec<_>>();
        ensure!(!words.is_empty() && term.len() <= 48, "invalid emoji query");
        let key = "directory:emoji";
        let _guard = self.flight(key).await;
        let cached = self.db.get(key)?;
        let fresh;
        let names = if let Some(v) = cached.as_str() {
            v
        } else {
            if self.db.get("directory:emoji-retry")? == true {
                return Err(notice("Slack emoji are temporarily unavailable."));
            }
            self.db.put("directory:emoji-retry", &json!(true), 120)?;
            let bytes = if cfg!(test) && self.token == "fake" {
                serde_json::to_vec(&self.db.get("fixture:emoji.list")?)?
            } else {
                let response = self
                    .http
                    .get("https://slack.com/api/emoji.list")
                    .bearer_auth(&self.token)
                    .timeout(Duration::from_secs(15))
                    .send()
                    .await?;
                tools::response_bytes(response, "Slack", 12 * 1024 * 1024).await?
            };
            fresh = tokio::task::spawn_blocking(move || directory(&bytes)).await??;
            self.db.put(key, &json!(fresh), 3600)?;
            &fresh
        };
        let mut matches = names
            .lines()
            .filter(|n| words.iter().all(|w| n.contains(w)))
            .collect::<Vec<_>>();
        matches.sort_unstable_by_key(|n| (*n != term, !n.starts_with(words[0]), n.len(), *n));
        Ok(matches
            .into_iter()
            .take(8)
            .map(|s| format!(":{s}:"))
            .collect::<Vec<_>>()
            .join("  "))
    }

    pub(crate) async fn post_emoji_text(
        &self,
        channel: &str,
        thread: &str,
        text: &str,
    ) -> Result<()> {
        self.slack(
            "chat.postMessage",
            json!({"channel":channel,"thread_ts":thread,"text":text,
            "blocks":[{"type":"section","text":{"type":"mrkdwn","verbatim":true,"text":text}}],
            "unfurl_links":false,"unfurl_media":false}),
        )
        .await?;
        Ok(())
    }

    pub(crate) async fn reaction(
        &self,
        channel: &str,
        root: &str,
        current: &str,
        cmd: &str,
        args: &str,
    ) -> Result<Option<String>> {
        if cmd == "!reactions" {
            let data = self
                .slack("reactions.get", json!({"channel":channel,"timestamp":root}))
                .await?;
            let msg = &data["message"];
            ensure!(
                msg["ts"] == root && (data["channel"].is_null() || data["channel"] == channel),
                "wrong message"
            );
            let counts = msg["reactions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| {
                    Some(format!(
                        ":{}: × {}",
                        name(s(&r["name"])).ok()?,
                        r["count"].as_u64()?
                    ))
                })
                .take(24)
                .collect::<Vec<_>>();
            return Ok(Some(if counts.is_empty() {
                "no reactions on the original message yet.".into()
            } else {
                counts.join("  ")
            }));
        }
        let (emoji, target) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
        let emoji = name(emoji)?;
        let target = target
            .trim()
            .strip_prefix("on ")
            .or_else(|| target.trim().strip_prefix("from "))
            .unwrap_or(target.trim());
        let ts = match target.trim_end_matches(['.', '?']) {
            "" if cmd == "!unreact" => root.to_owned(),
            "" | "this" | "this message" => current.to_owned(),
            "the original message" | "the first message" | "the thread" | "the parent" => {
                root.to_owned()
            }
            link => {
                let link = link
                    .trim_matches(['<', '>'])
                    .split(['|', '?'])
                    .next()
                    .unwrap_or("");
                let digits = link
                    .strip_prefix(&format!("{}archives/{channel}/p", self.workspace))
                    .unwrap_or("");
                if !(7..=18).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit())
                {
                    return Err(notice(
                        "Choose this message, the original message or a message link from this conversation.",
                    ));
                }
                let (secs, micros) = digits.split_at(digits.len() - 6);
                format!("{secs}.{micros}")
            }
        };
        let method = if cmd == "!react" {
            "reactions.add"
        } else {
            "reactions.remove"
        };
        self.slack(
            method,
            json!({"channel":channel,"timestamp":ts,"name":emoji}),
        )
        .await?;
        Ok(None)
    }
}
