// Only two typed settings can be trialled. The owner's baseline stays untouched.
// Dropping the single override restores it, including across process restarts.
use crate::{tools::notice, *};
const CHANGE: &str = "auto:change";
const WEEK: i64 = 7 * DAY;
const STYLES: [&str; 4] = ["balanced", "compact", "example", "verify"];

impl Bot {
    pub fn auto_change(&self) -> Result<Value> {
        let v = self.db.get(CHANGE)?;
        if !v.is_null() && v["until"].as_i64().unwrap_or_default() <= now() {
            self.undo_auto(s(&v["id"]), "insufficient fresh evidence")?;
            return Ok(Value::Null);
        }
        Ok(v)
    }

    pub fn automatic_status(&self) -> Result<Value> {
        let v = self.auto_change()?;
        let enabled = self.db.get("auto:enabled")? != false;
        let description = if !enabled {
            "Off. Owner settings are active.".into()
        } else if !v.is_null() {
            let stage = if v["confirmed"] == true {
                "Confirmed"
            } else {
                "Testing"
            };
            format!(
                "{stage} · {} · {} → {}. {}",
                s(&v["kind"]),
                v["base"],
                v["next"],
                s(&v["why"])
            )
        } else if self.db.get("auto:cooldown")? == true {
            "Cooling down after rollback. New trials are paused for seven days.".into()
        } else if !self.db.get("strategy:trial")?.is_null()
            || !self.db.get("strategy:pending")?.is_null()
        {
            "Waiting for the current owner review or trial to finish.".into()
        } else {
            "Watching feedback and owner examples. No automatic change is active.".into()
        };
        Ok(
            json!({"enabled":enabled,"description":description,"id":v["id"],"until":v["until"],"confirmed":v["confirmed"],"count":v["checks"].as_object().map_or(0,|m|m.len())}),
        )
    }

    pub fn toggle_auto(&self, on: bool) -> Result<()> {
        let current = self.auto_change()?;
        if !on && !current.is_null() {
            self.undo_auto(s(&current["id"]), "owner disabled automatic changes")?;
        }
        self.db.put("auto:enabled", &json!(on), 3650 * DAY)?;
        if !on {
            for row in self.db.list("published:")? {
                if row["revision"].is_string() {
                    self.withdraw_auto_skill(s(&row["name"]), "owner disabled automatic changes")?;
                }
            }
            self.db.clear("skill-rating:")?;
            self.db.clear("staged:")?;
        }
        self.audit(
            &self.owner,
            if on {
                "Enabled automatic improvements"
            } else {
                "Disabled automatic improvements"
            },
        );
        Ok(())
    }
    pub fn undo_auto(&self, expected: &str, reason: &str) -> Result<()> {
        let v = self.db.get(CHANGE)?;
        if expected.is_empty() || v["id"] != expected {
            return Err(notice("That trial is no longer active."));
        }
        self.db.put("auto:cooldown", &json!(true), WEEK)?;
        self.db.put("auto:cutoff", &json!(now()), 90 * DAY)?;
        self.db.take(CHANGE)?;
        self.audit(
            "Breezy",
            &format!("Restored {} to {} · {reason}", s(&v["kind"]), v["base"]),
        );
        Ok(())
    }
    pub fn can_trial(&self) -> Result<bool> {
        Ok(!self.stopped()?
            && self.db.get("auto:enabled")? != false
            && self.auto_change()?.is_null()
            && self.db.get("auto:cooldown")?.is_null()
            && self.db.get("strategy:pending")?.is_null()
            && self.db.get("strategy:trial")?.is_null())
    }
    fn begin_trial(&self, kind: &str, base: Value, next: Value, why: String) -> Result<()> {
        ensure!(
            self.can_trial()?
                && match kind {
                    "style" => STYLES.contains(&s(&next)) && base != next,
                    "threshold" =>
                        matches!((base.as_u64(),next.as_u64()),(Some(a),Some(b)) if b>a && b<=95 && b-a<=3),
                    _ => false,
                },
            "ineligible trial"
        );
        let change = json!({"kind":kind,"base":base,"next":next,"id":id(),"until":now()+WEEK,"why":why,"checks":{},"confirmed":false});
        self.db.put(CHANGE, &change, 365 * DAY)?;
        self.audit(
            "Breezy",
            &format!("Started {kind} trial · {base} → {next} · {why}"),
        );
        Ok(())
    }

    // A candidate must beat the baseline for the same people doing the same type
    // of work. A prolific voter still contributes only one comparison.
    pub fn consider_style(&self) -> Result<()> {
        if !self.can_trial()? || self.db.live_count("vote:")? < 12 {
            return Ok(());
        }
        let current = self.db.get("strategy")?;
        let base = current.as_str().unwrap_or("balanced");
        let cutoff = self
            .db
            .get("auto:cutoff")?
            .as_i64()
            .unwrap_or(0)
            .max(now() - 30 * DAY);
        let mut counts: HashMap<String, [[u64; 2]; 4]> = HashMap::new();
        self.db.scan("vote:", None, |v| {
            if v["at"].as_i64().unwrap_or(0) <= cutoff
                || !v["voter"].is_string()
                || !matches!(s(&v["route"]), "quick" | "standard")
            {
                return;
            }
            let Some(i) = STYLES.iter().position(|k| v["style"] == *k) else {
                return;
            };
            let key = format!("{}:{}", s(&v["voter"]), s(&v["route"]));
            let pair = &mut counts.entry(key).or_default()[i];
            pair[0] += u64::from(v["rating"] == "good");
            pair[1] += 1;
        })?;
        let Some(old) = STYLES.iter().position(|s| *s == base) else {
            return Ok(());
        };
        for (i, style) in STYLES.iter().enumerate() {
            if i == old {
                continue;
            }
            let mut people = HashMap::new();
            for (key, rows) in &counts {
                let [a, n] = rows[old];
                let [b, m] = rows[i];
                if n == 0 || m == 0 {
                    continue;
                }
                // At least 80% helpful and a 20 percentage point gain.
                let qualifies = b * 5 >= 4 * m && 5 * b * n >= 5 * a * m + n * m;
                *people.entry(key.split(':').next().unwrap()).or_insert(true) &= qualifies;
            }
            let wins = people.values().filter(|v| **v).count();
            if wins >= 6 && wins * 10 >= people.len() * 9 {
                self.begin_trial("style",json!(base),json!(style),format!("{wins} of {} matched voters rated this style at least 20 percentage points higher.",people.len()))?;
                break;
            }
        }
        Ok(())
    }
    pub fn consider_threshold(&self, current: u64, next: u64, why: String) -> Result<()> {
        self.begin_trial("threshold", json!(current), json!(next), why)
    }

    // Only new labels or signed ratings on responses actually served in this trial count.
    pub fn check_trial(&self, trial_id: &Value, who: &str, good: bool) -> Result<()> {
        if !trial_id.is_string() {
            return Ok(());
        }
        let mut v = self.auto_change()?;
        if v["id"] != *trial_id {
            return Ok(());
        }
        let threshold = v["kind"] == "threshold";
        let key = intelligence::fingerprint(&[who]);
        v["checks"][&key] = json!(good);
        let checks = v["checks"].as_object().context("checks")?;
        let bad = checks.values().filter(|r| **r == false).count();
        if bad >= if threshold { 1 } else { 2 } {
            return self.undo_auto(s(trial_id), "regression in fresh feedback");
        }
        if checks.len() >= if threshold { 3 } else { 5 } {
            if v["confirmed"] != true {
                self.audit(
                    "Breezy",
                    &format!("Confirmed {} after fresh evidence", s(&v["kind"])),
                );
                v["confirmed"] = json!(true);
            }
            v["until"] = json!(now() + 30 * DAY);
            v["checks"] = json!({});
        }
        self.db.put(CHANGE, &v, 365 * DAY)
    }
    pub fn automatic_style(&self, user: &str, route: &str) -> Result<Value> {
        if !matches!(route, "quick" | "standard")
            || self.db.get(&format!("learning:{user}"))? == false
            || !self.db.get(&format!("style:{user}"))?.is_null()
            || !self.db.get(&format!("learned:{user}"))?.is_null()
        {
            return Ok(Value::Null);
        }
        let v = self.auto_change()?;
        if v["kind"] == "style"
            && (v["confirmed"] == true
                || intelligence::fingerprint(&[user, s(&v["id"])]).as_bytes()[0] <= b'3')
        {
            Ok(v)
        } else {
            Ok(Value::Null)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lessons(b: &Bot, quiet: u64) -> Result<()> {
        for i in 0..24 {
            b.db.put(
                &format!("lesson:{i:02}"),
                &json!({"reply":i<12,"score":if i<12{90}else{quiet},"at":now()}),
                90 * DAY,
            )?;
        }
        Ok(())
    }
    fn votes(b: &Bot, n: usize) -> Result<()> {
        for i in 0..n {
            for (style, rating) in [("balanced", "bad"), ("compact", "good")] {
                b.db.put(&format!("vote:{i}:{style}"),&json!({"voter":format!("person{i}"),"style":style,"route":"quick","rating":rating,"at":now()}),DAY)?;
            }
        }
        Ok(())
    }
    #[tokio::test]
    async fn threshold_uses_holdout_and_can_never_relax_consent() -> Result<()> {
        let b = crate::tests::fixture();
        lessons(&b, 73)?;
        assert!(b.tune()?.contains("Testing"));
        let v = b.auto_change()?;
        assert_eq!(b.threshold()?, 74);
        assert!(b.db.get("strategy:pending")?.is_null());
        assert!(b.db.get("threshold")?.is_null());
        assert!(!b.can_trial()?);
        b.check_trial(&v["id"], "fresh", false)?;
        assert_eq!(b.threshold()?, 72);
        assert!(!b.can_trial()?);
        assert!(b.db.get("mock:ai")?.is_null());
        assert!(b.db.get("optin")?.is_null());
        Ok(())
    }
    #[test]
    fn marginal_gains_large_changes_and_new_errors_need_review() -> Result<()> {
        for (quiet, miss) in [(78, false), (73, true), (73, false)] {
            let b = crate::tests::fixture();
            lessons(&b, quiet)?;
            if miss {
                b.db.put(
                    "lesson:00",
                    &json!({"reply":true,"score":72,"at":now()}),
                    DAY,
                )?;
            } else if quiet == 73 {
                for i in [12, 16, 20] {
                    b.db.put(
                        &format!("lesson:{i}"),
                        &json!({"reply":false,"score":40,"at":now()}),
                        DAY,
                    )?;
                }
            }
            b.tune()?;
            assert_eq!(b.threshold()?, 72);
            assert!(b.auto_change()?.is_null());
        }
        Ok(())
    }
    #[tokio::test]
    async fn style_trial_limits_scope_and_preserves_manual_fallback() -> Result<()> {
        let b = crate::tests::fixture();
        votes(&b, 5)?;
        b.consider_style()?;
        assert!(b.auto_change()?.is_null());
        votes(&b, 6)?;
        b.db.put("strategy:previous", &json!(77), DAY)?;
        b.consider_style()?;
        let v = b.auto_change()?;
        assert_eq!(v["next"], "compact");
        let mut included = 0;
        for i in 0..128 {
            if b.automatic_style(&format!("U{i}"), "quick")?.is_object() {
                included += 1;
            }
        }
        assert!(included > 0 && included < 128);
        b.check_trial(&json!("stale"), "other", false)?;
        for _ in 0..7 {
            b.check_trial(&v["id"], "same", true)?;
        }
        assert_eq!(b.automatic_status()?["count"], 1);
        for i in 0..4 {
            b.check_trial(&v["id"], &format!("voter{i}"), true)?;
        }
        assert_eq!(b.auto_change()?["confirmed"], true);
        assert_eq!(b.automatic_style("UA", "standard")?["next"], "compact");
        assert!(b.automatic_style("UA", "deep")?.is_null());
        b.db.put("style:UA", &json!("example"), DAY)?;
        b.db.put("learning:UB", &json!(false), DAY)?;
        assert!(b.automatic_style("UA", "quick")?.is_null());
        assert!(b.automatic_style("UB", "quick")?.is_null());
        assert!(b.undo_auto("older", "test").is_err());
        for who in ["voter1", "voter1", "voter2"] {
            b.check_trial(&v["id"], who, false)?;
        }
        assert!(b.auto_change()?.is_null());
        assert_eq!(b.db.get("strategy:previous")?, 77);
        assert_eq!(b.reply_style("UA")?, "example");
        assert!(b.db.get("strategy")?.is_null());
        Ok(())
    }
    #[tokio::test]
    async fn feedback_on_delivered_trial_replies_rolls_back_without_retraining_people() -> Result<()>
    {
        let b = crate::tests::fixture();
        votes(&b, 6)?;
        b.consider_style()?;
        let trial = b.auto_change()?;
        b.db.put("fixture:ai", &json!("try teal"), DAY)?;
        let mut participants = 0;
        for i in 0..128 {
            let user = format!("U{i:05}");
            b.set_consent(&user, true)?;
            if b.automatic_style(&user, "quick")?.is_null() {
                continue;
            }
            let event = |ts, text| json!({"event":{"type":"app_mention","channel":"C1","thread_ts":format!("{i}.0"),"ts":format!("{i}.{ts}"),"user":user,"text":format!("<@UBOT123> {text}")}});
            b.handle(&event(1, "pick a color")).await?;
            let last =
                b.db.list("last:")?
                    .into_iter()
                    .find(|v| v["user"] == user)
                    .context("response receipt")?;
            assert_eq!(last["auto"], trial["id"]);
            assert_eq!(last["style"], "compact");
            for ts in [2, 3] {
                b.handle(&event(ts, "that was wrong")).await?;
            }
            assert!(b.db.get(&format!("learned:{user}"))?.is_null());
            participants += 1;
            if participants == 2 {
                break;
            }
            assert_eq!(b.automatic_status()?["count"], 1);
        }
        assert_eq!(participants, 2);
        assert!(b.auto_change()?.is_null());
        assert_eq!(b.db.get("auto:cooldown")?, true);
        assert_eq!(b.db.get("mock:ai")?, 2);
        Ok(())
    }
    #[tokio::test]
    async fn defaults_restore_on_timeout_stop_and_undo() -> Result<()> {
        for cause in ["timeout", "off", "undo"] {
            let b = crate::tests::fixture();
            votes(&b, 6)?;
            b.db.put("strategy:pending", &json!({"id":"manual"}), DAY)?;
            b.consider_style()?;
            assert!(b.auto_change()?.is_null());
            b.db.take("strategy:pending")?;
            b.consider_style()?;
            let mut trial = b.auto_change()?;
            assert!(trial.is_object());
            match cause {
                "timeout" => {
                    trial["until"] = json!(now() - 1);
                    b.db.put(CHANGE, &trial, DAY)?;
                    b.tick().await?;
                }
                "off" => {
                    b.toggle_auto(false)?;
                    assert_eq!(b.automatic_status()?["enabled"], false);
                }
                _ => {
                    b.improve("!rollback", "").await?;
                }
            }
            assert!(b.db.get(CHANGE)?.is_null());
            b.db.take("auto:cooldown")?;
            b.consider_style()?;
            assert!(b.auto_change()?.is_null());
        }
        Ok(())
    }
    #[tokio::test]
    async fn owner_controls_require_signed_owner_dm() -> Result<()> {
        let b = crate::tests::fixture();
        for (i, user, channel) in [
            (1, "UOTHER", "D1"),
            (2, "UOWNER", "C1"),
            (3, "UOWNER", "D2"),
        ] {
            let ty = if channel.starts_with('D') {
                "message"
            } else {
                "app_mention"
            };
            b.handle(&json!({"event":{"type":ty,"channel":channel,"ts":format!("{i}.0"),"user":user,"text":"pause automatic improvements"}})).await?;
            assert_eq!(b.automatic_status()?["enabled"], i != 3);
        }
        assert!(b.db.get("mock:ai")?.is_null());
        Ok(())
    }
}
