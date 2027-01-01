use crate::{tools::notice, *};

fn label(v: &str) -> bool {
    (2..=32).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
pub fn private(v: &str) -> bool {
    let lower = v.to_ascii_lowercase();
    [
        "password",
        "secret",
        "token",
        "key=",
        "api key",
        "api_key",
        "xox",
        "sk-",
        "ghp_",
        "github_pat_",
        "bearer ",
        "-----begin",
    ]
    .iter()
    .any(|word| lower.contains(word))
        || v.split_whitespace()
            .any(|word| word.len() > 48 && !word.starts_with("https://"))
}

impl Bot {
    // Only declarative DM updates are learned. Neither Slack samples nor model replies are observations.
    pub fn project(&self, user: &str, prompt: &str) -> Result<Option<String>> {
        let focus = format!("focus:{user}");
        let prefix = format!("memo:{user}:");
        let lower = prompt.to_ascii_lowercase();
        if matches!(
            lower.trim_end_matches('?'),
            "show my projects" | "list my projects" | "project index" | "show my project index"
        ) {
            let current = self.db.get(&focus)?;
            let mut projects = std::collections::BTreeMap::new();
            let mut notes = self.db.list(&prefix)?;
            if let Some(name) = current.as_str() {
                notes.extend(self.focus_notes(user, name)?)
            }
            for note in notes {
                if let Some(project) = note["project"].as_str() {
                    projects
                        .entry(project.to_owned())
                        .or_insert_with(Vec::new)
                        .push(s(&note["kind"]).to_owned())
                }
            }
            if projects.is_empty() {
                return Ok(Some(
                    "no projects saved yet. try “work on project NAME”.".into(),
                ));
            }
            return Ok(Some(
                projects
                    .into_iter()
                    .map(|(name, mut kinds)| {
                        kinds.sort();
                        kinds.dedup();
                        let active = if current == name { " (active)" } else { "" };
                        format!("• {name}{active} · {}", kinds.join(", "))
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            ));
        }
        for op in ["work on project ", "forget project ", "show project "] {
            if let Some(name) = lower
                .strip_prefix(op)
                .map(|v| v.trim_end_matches(['?', '.']))
                && label(name)
            {
                let mut items = vec![];
                for row in self
                    .db
                    .list(&prefix)?
                    .iter()
                    .filter(|v| v["project"] == name)
                {
                    items.push(s(&row["text"]).to_owned());
                    if op == "forget project " {
                        self.db.take(&format!("{prefix}{}", s(&row["id"])))?;
                    }
                }
                if op == "forget project " {
                    self.db
                        .clear_glob(&format!("input:observer:D*:*:*:{user}"))?;
                    self.db.project_observations(user, name, true)?;
                    self.db.clear_project_images(user, name)?;
                    if self.db.get(&focus)? == name {
                        self.db.take(&focus)?;
                    }
                    self.db.clear(&format!("answer:{user}:"))?;
                    return Ok(Some(format!("forgot the saved notes for {name}.")));
                }
                for note in self.focus_notes(user, name)?.iter().take(8) {
                    items.push(format!(
                        "{} · {}archives/{}/p{}",
                        s(&note["text"]),
                        self.workspace,
                        s(&note["channel"]),
                        s(&note["ts"]).replace('.', "")
                    ));
                }
                if op == "work on project " {
                    self.db.put(&focus, &json!(name), DAY)?;
                    items.insert(0,format!("focused on {name} for a day. relevant notes can carry across your DM threads. use “decision: …”, “bug: …”, “next: …” or “correction: …”. say “end project focus” to stop."));
                }
                return Ok(Some(if items.is_empty() {
                    format!("no saved notes for {name}.")
                } else {
                    items.join("\n")
                }));
            }
        }
        if lower == "end project focus" {
            self.db.take(&focus)?;
            return Ok(Some("project focus cleared.".into()));
        }
        if self.db.get(&format!("learning:{user}"))? == false || prompt.contains(['\n', '?']) {
            return Ok(None);
        }
        let current = self.db.get(&focus)?;
        let (name, body, forced) = if let Some((name, body)) = lower
            .strip_prefix("project ")
            .and_then(|v| v.split_once(':'))
        {
            (name, body.trim(), "")
        } else if let Some((name, body)) = lower
            .strip_prefix("correction for ")
            .and_then(|v| v.split_once(':'))
        {
            (name, body.trim(), "correction")
        } else if let Some((name, body)) =
            lower.strip_prefix("for ").and_then(|v| v.split_once(", "))
        {
            (name, body, "")
        } else if let Some((name, body)) = lower.split_once(" is blocked by ") {
            (name, body, "blocker")
        } else {
            (s(&current), lower.as_str(), "")
        };
        if !label(name) {
            return Ok(None);
        }
        let (kind, rest) = if !forced.is_empty() {
            (forced, body)
        } else {
            let Some(pair) = [
                ("we decided ", "decision"),
                ("we switched to ", "decision"),
                ("we verified ", "verified"),
                ("we ruled out ", "ruled-out"),
                ("the deadline is ", "deadline"),
                ("deadline:", "deadline"),
                ("status:", "status"),
                ("constraint:", "constraint"),
                ("the owner is ", "owner"),
                ("we chose ", "decision"),
                ("we settled on ", "decision"),
                ("we agreed to ", "decision"),
                ("we still need to ", "next"),
                ("i still need to ", "next"),
                ("the next step is ", "next"),
                ("the bug is ", "bug"),
                ("we fixed ", "fix"),
                ("the fix was ", "fix"),
                ("i was wrong about ", "correction"),
                ("decision:", "decision"),
                ("bug:", "bug"),
                ("blocked by ", "blocker"),
                ("next:", "next"),
                ("todo:", "next"),
                ("fix:", "fix"),
                ("correction:", "correction"),
            ]
            .iter()
            .find_map(|(p, k)| body.strip_prefix(p).map(|v| (*k, v.trim()))) else {
                return Ok(None);
            };
            pair
        };
        if rest.trim().is_empty() || rest.len() > 260 || private(prompt) || lower.contains("://") {
            return Ok(Some(
                "skipped that project note. keep it short and leave out credentials and links."
                    .into(),
            ));
        }
        let original = &prompt.trim_end()[prompt.trim_end().len() - rest.trim_end().len()..];
        let slot = cut(&intelligence::fingerprint(&[name, kind]), 12);
        let key = format!("{prefix}{slot}");
        if self.db.get(&key)?.is_null() && self.db.live_count(&prefix)? >= 24 {
            return Err(notice("Memory full. Forget a note first."));
        }
        let text = format!("{name} · {kind} · {}", original.trim());
        self.db.put(
            &key,
            &json!({"project":name,"kind":kind,"id":slot,"text":text,"at":now(),"explicit":false}),
            30 * DAY,
        )?;
        Ok(Some(format!("saved in DM memory for 30 days · {text}")))
    }

    // Only fixed instruction strings already used by the public dispatcher
    // can become aliases. No user text or model-authored template is promoted.
    fn template(workflow: &str) -> Option<(&'static str, &'static str)> {
        let name = match workflow {
            "!debug" => "reproduce",
            "!plan" => "milestones",
            "!explain" => "worked-example",
            "!write" => "rewrite",
            "!search" => {
                return Some((
                    "evidence",
                    "Summarize the supplied evidence. Separate agreements, contradictions and open questions. Cite only supplied links.",
                ));
            }
            _ => return None,
        };
        Some((name, agent::skill(workflow)?))
    }

    pub fn suggest(&self, workflow: &str) -> Result<()> {
        let Some((name, text)) = Self::template(workflow) else {
            return Ok(());
        };
        if self.db.count(&format!("success:{name}"), 30 * DAY)? >= 2
            && self.db.get(&format!("skill:{name}"))?.is_null()
            && self.db.get(&format!("dismissed:{name}"))?.is_null()
        {
            self.db.put(
                &format!("suggestion:{name}"),
                &json!({"name":name,"text":text}),
                30 * DAY,
            )?;
        }
        Ok(())
    }
    pub fn skill_feedback(&self, receipt: &Value, voter: &str, good: bool) -> Result<()> {
        let workflow = s(&receipt["workflow"]);
        let Some((name, text)) = Self::template(workflow) else {
            return Ok(());
        };
        if agent::skill(workflow) != Some(text)
            || receipt["template"] != intelligence::fingerprint(&[text])
        {
            return Ok(());
        }
        let key = format!("skill:{name}");
        let active = self.db.get(&key)?;
        if let Some(revision) = receipt["alias"].as_str() {
            if active["revision"] == revision
                && active == self.db.get(&format!("published:{name}"))?
                && !good
            {
                let prefix = format!("skill-bad:{revision}:");
                self.db
                    .put(&format!("{prefix}{voter}"), &json!(true), 30 * DAY)?;
                if self.db.live_count(&prefix)? >= 2 {
                    self.withdraw_auto_skill(name, "two negative ratings")?;
                }
            }
            return Ok(());
        }
        if !active.is_null()
            || self.db.get("auto:enabled")? == false
            || self.stopped()?
            || !self.db.get(&format!("dismissed:{name}"))?.is_null()
        {
            return Ok(());
        }
        let prefix = format!("skill-rating:{}:", s(&receipt["template"]));
        self.db
            .put(&format!("{prefix}{voter}"), &json!(good), 30 * DAY)?;
        if !good
            || self.db.live_count(&prefix)? < 5
            || self.db.live_count("skill:")? >= 24
            || !self.db.get(&format!("skill_preview:{name}"))?.is_null()
        {
            return Ok(());
        }
        let ratings = self.db.list(&prefix)?;
        let wins = ratings.iter().filter(|r| **r == true).count();
        if wins < 5 || wins * 10 < ratings.len() * 9 {
            return Ok(());
        }
        let proposal = self.db.get(&format!("suggestion:{name}"))?;
        if proposal != json!({"name":name,"text":text}) {
            return Ok(());
        }
        let row = json!({"name":name,"text":text,"workflow":workflow,"revision":id(),"votes":wins});
        self.db.put(&format!("published:{name}"), &row, 30 * DAY)?;
        self.db.put(&key, &row, 30 * DAY)?;
        self.db.take(&format!("suggestion:{name}"))?;
        self.db.clear(&prefix)?;
        self.audit(
            "Breezy",
            &format!("Enabled {name} from {wins} distinct helpful ratings"),
        );
        Ok(())
    }

    pub fn withdraw_auto_skill(&self, name: &str, reason: &str) -> Result<()> {
        let key = format!("skill:{name}");
        let row = self.db.get(&key)?;
        if row["revision"].is_string() && self.db.get(&format!("published:{name}"))? == row {
            self.db.take(&key)?;
            self.db.take(&format!("published:{name}"))?;
            self.db
                .put(&format!("dismissed:{name}"), &json!(true), 30 * DAY)?;
            self.audit("Breezy", &format!("Withdrew {name} · {reason}"));
        }
        Ok(())
    }

    pub fn builtin_alias(&self, name: &str) -> Result<Value> {
        if label(name) {
            let skill = self.db.get(&format!("skill:{name}"))?;
            let workflow = s(&skill["workflow"]);
            if skill["revision"].is_string()
                && let Some((expected, text)) = Self::template(workflow)
                && agent::skill(workflow) == Some(text)
                && name == expected
                && skill["text"] == text
            {
                return Ok(skill);
            }
        }
        Ok(Value::Null)
    }

    pub fn review_skill(&self, op: &str, name: &str) -> Result<()> {
        ensure!(label(name), "skill");
        let key = format!("skill:{name}");
        let candidate = format!("suggestion:{name}");
        let undo = format!("published:{name}");
        let proposal = self.db.get(&candidate)?;
        match op {
            "publish" => {
                ensure!(
                    proposal["name"] == name
                        && self.db.get(&key)?.is_null()
                        && self.db.live_count("skill:")? < 24,
                    "invalid skill"
                );
                self.db.put(&key, &proposal, 365 * DAY)?;
                self.db.put(&undo, &proposal, 365 * DAY)?;
            }
            "withdraw" => {
                let old = self.db.get(&undo)?;
                ensure!(
                    old["name"] == name && old == self.db.get(&key)?,
                    "skill changed"
                );
                self.db.take(&key)?;
                self.db.take(&undo)?;
            }
            "dismiss" => ensure!(proposal["name"] == name, "expired"),
            _ => anyhow::bail!("invalid skill action"),
        }
        self.db.take(&candidate)?;
        self.db
            .put(&format!("dismissed:{name}"), &json!(true), 30 * DAY)?;
        self.audit(&self.owner, &format!("{op} skill {name}"));
        Ok(())
    }
}
