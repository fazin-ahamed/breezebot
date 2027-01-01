use crate::{tools::notice, *};

pub(crate) fn parse(args: &str) -> Option<(i64, &str)> {
    let (amount, rest) = args.split_once(char::is_whitespace)?;
    let (seconds, text) = if let Some(n) = bot::duration(&amount.to_ascii_lowercase()) {
        (n, rest)
    } else {
        let (unit, text) = rest.trim_start().split_once(char::is_whitespace)?;
        let suffix = match unit.to_ascii_lowercase().trim_end_matches('s') {
            "minute" | "min" => 'm',
            "hour" | "hr" => 'h',
            "day" => 'd',
            "week" => 'w',
            _ => return None,
        };
        (bot::duration(&format!("{amount}{suffix}"))?, text)
    };
    let text = text.trim();
    let text = text.strip_prefix("to ").unwrap_or(text).trim();
    (!text.is_empty() && text.len() <= 500 && seconds <= 30 * DAY).then_some((seconds, text))
}

impl Bot {
    pub fn reminder(&self, user: &str, channel: &str, cmd: &str, args: &str) -> Result<String> {
        if !channel.starts_with('D') {
            return Err(notice("Use a DM for personal reminders."));
        }
        let prefix = format!("reminder:{user}:");
        if cmd == "!reminders" {
            let mut rows = self.db.list(&prefix)?;
            if rows.is_empty() {
                return Ok("You have no pending reminders.".into());
            }
            rows.sort_by_key(|r| r["due"].as_i64());
            return Ok(rows
                .iter()
                .map(|r| {
                    format!(
                        "{} · {} · {}",
                        s(&r["id"]),
                        r["at"].as_str().unwrap_or_default(),
                        s(&r["text"])
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"));
        }
        if cmd == "!unremind" {
            if args.len() != 10
                || !args.bytes().all(|b| b.is_ascii_hexdigit())
                || self.db.take(&format!("{prefix}{args}"))?.is_null()
            {
                return Err(notice(
                    "No matching reminder. Say “show my reminders” for IDs.",
                ));
            }
            self.reminders_changed.notify_one();
            return Ok(format!("Cancelled reminder {args}."));
        }
        let (seconds,text) = parse(args).ok_or_else(||notice("Try “remind me in 20 minutes to check CI”. Use 1 minute to 30 days and up to 500 bytes."))?;
        if self.db.live_count(&prefix)? >= 10 || self.db.live_count("reminder:")? >= 256 {
            return Err(notice(
                "Reminder limit reached. Cancel a reminder or try again later.",
            ));
        }
        let id = cut(&id(), 10);
        let due = now() + seconds;
        let at = jiff::Timestamp::from_second(due)?.to_string();
        self.db.put(
            &format!("{prefix}{id}"),
            &json!({"id":id,"due":due,"at":at,"user":user,"channel":channel,"text":text}),
            seconds + DAY,
        )?;
        self.reminders_changed.notify_one();
        Ok(format!(
            "I’ll remind you here at {at}. Say “cancel reminder {id}” to cancel."
        ))
    }

    // A separate sleeper keeps delivery independent of slow scheduled AI and CI jobs.
    pub async fn deliver_reminders(self: Arc<Self>) {
        loop {
            let delay = match self.reminder_step().await {
                Ok(seconds) => seconds,
                Err(_) => {
                    self.metric("reminder_errors");
                    30
                }
            };
            if delay > 0 {
                let _ = tokio::time::timeout(
                    Duration::from_secs(delay),
                    self.reminders_changed.notified(),
                )
                .await;
            }
        }
    }

    pub async fn reminder_step(&self) -> Result<u64> {
        if self.stopped()? {
            return Ok(3600);
        }
        let Some((key, due)) = self.db.next_reminder()? else {
            return Ok(3600);
        };
        let remaining = due - now();
        if remaining > 0 {
            return Ok(remaining.min(3600) as u64);
        }
        // Claim before posting. Retrying an ambiguous Slack failure could duplicate a DM.
        let r = self.db.take(&key)?;
        let user = s(&r["user"]);
        let channel = s(&r["channel"]);
        if channel.starts_with('D')
            && key == format!("reminder:{user}:{}", s(&r["id"]))
            && self.enabled(user)?
            && !self.banned(user)?
        {
            self.post(
                channel,
                "",
                &format!("Reminder · {}", s(&r["text"])),
                vec![],
            )
            .await?;
        }
        Ok(1)
    }
}

// A statement of intent only offers a reminder. No timer exists before the click.
pub fn commitment(text: &str) -> Option<String> {
    let text = text.trim_end_matches(['.', '!']);
    let lower = text.to_lowercase();
    let prefix = ["i'll ", "i’ll ", "i will "]
        .into_iter()
        .find(|p| lower.starts_with(p))?;
    let (task, when) = text.get(prefix.len()..)?.rsplit_once(" in ")?;
    let args = format!("{when} to {task}");
    parse(&args)?;
    Some(args)
}
