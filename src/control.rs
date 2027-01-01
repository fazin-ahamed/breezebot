use crate::{tools::notice, *};
use std::sync::Mutex;

pub struct Run {
    pub user: String,
    pub channel: String,
    pub thread: String,
    pub key: String,
    pub stream: Mutex<stream::Progress>,
}

tokio::task_local!(pub static RUN: Run);

pub fn actor() -> Option<String> {
    RUN.try_with(|r| r.user.clone()).ok()
}
pub fn stream_ts() -> Option<String> {
    RUN.try_with(|r| r.stream.lock().unwrap().ts.clone())
        .ok()
        .flatten()
}

impl Bot {
    pub fn enabled(&self, user: &str) -> Result<bool> {
        let member = self.db.get(&format!("member:{user}"))?;
        Ok(user == self.owner
            || member == true
            || (member.is_null() && self.db.get("optin")? != true))
    }
    pub fn stopped(&self) -> Result<bool> {
        Ok(self.db.get("stopped")? == true)
    }

    pub fn cancelled(&self) -> bool {
        self.stopped().unwrap_or(true)
            || RUN
                .try_with(|r| self.db.get(&r.key).map(|v| v != true).unwrap_or(true))
                .unwrap_or(false)
    }

    pub fn audit(&self, user: &str, action: &str) {
        let _ = self.db.put(
            &format!("audit:{}:{}", now(), id()),
            &json!({"time":now(),"actor":user,"action":action}),
            30 * DAY,
        );
    }

    pub fn audit_lines(&self, n: usize) -> Result<String> {
        let mut lines = Vec::new();
        self.db.scan("audit:", Some(n), |v| {
            lines.push(format!(
                "{} · {} · {}",
                v["time"],
                s(&v["actor"]),
                s(&v["action"])
            ))
        })?;
        Ok(lines.join("\n"))
    }

    pub fn manage(&self, user: &str, channel: &str, cmd: &str, args: &str) -> Result<String> {
        if !self.privileged(user, channel) {
            return Err(notice("Only the owner can use that in a DM."));
        }
        let (target, value) = args.split_once(' ').unwrap_or((args, ""));
        let answer = match cmd {
            "!stopall" | "!startall" | "!optin" => {
                let (key, enabled) = match cmd {
                    "!optin" if matches!(args, "on" | "off") => ("optin", args == "on"),
                    "!optin" => return Err(notice("Use !optin on or !optin off.")),
                    _ => ("stopped", cmd == "!stopall"),
                };
                self.db.put(key, &json!(enabled), 3650 * DAY)?;
                if key == "stopped" {
                    self.schedule_changed.notify_one();
                    self.work_changed.notify_one();
                    self.reminders_changed.notify_one();
                }
                if key == "stopped" && enabled {
                    self.db.clear("running:")?;
                    self.suspend_jobs()?;
                    self.db.clear("skill_preview:")?;
                    self.db.clear("staged:")?;
                    self.db.clear("offer:")?;
                    self.db.clear("input:gh-draft:")?;
                    self.db.clear("input:relay:")?;
                    self.db.clear("input:device:")?;
                    for prefix in ["pr:", "outbox:", "strategy:pending", "consent:", "job:"] {
                        self.db.clear(prefix)?;
                    }
                    self.pending.lock().unwrap().clear();
                }
                format!("{key} = {enabled}. Use !startall to resume after an emergency stop.")
            }
            "!mod" | "!unmod" | "!limit" => {
                let member = research::member(target)?;
                if member == self.owner || member == self.id {
                    return Err(notice("Select a regular member."));
                }
                if cmd == "!limit" {
                    let cents = value
                        .trim()
                        .parse::<i64>()
                        .ok()
                        .filter(|n| (0..=2500).contains(n))
                        .ok_or_else(|| notice("Use !limit @member monthly-cents, up to 2500."))?;
                    self.db.put(
                        &format!("limit:{member}"),
                        &json!(cents * 10000),
                        3650 * DAY,
                    )?;
                    format!("Monthly limit for {member} · {cents} cents.")
                } else {
                    self.db
                        .put(&format!("mod:{member}"), &json!(cmd == "!mod"), 365 * DAY)?;
                    format!("Moderator {member} · {}", cmd == "!mod")
                }
            }
            "!audit" => return self.audit_lines(20),
            _ => return Err(notice("Unknown control.")),
        };
        self.audit(user, &answer);
        Ok(answer)
    }

    pub fn personal_cost(&self, user: &str) -> Result<String> {
        let used = self
            .db
            .get(&format!("personal:{}:{user}", self.db.month()?))?
            .as_i64()
            .unwrap_or(0);
        let limit = self
            .db
            .get(&format!("limit:{user}"))?
            .as_i64()
            .unwrap_or(budget::LIMIT);
        Ok(format!(
            "Your estimated usage this month · ${:.3} of ${:.2} · shared workspace budget also applies",
            used as f64 / 1e6,
            limit as f64 / 1e6
        ))
    }
}
