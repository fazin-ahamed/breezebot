use crate::{tools::notice, *};
use sha2::Digest;
use std::collections::HashSet;

pub const NO_MATCH: &str = "couldn’t find that in your saved DM notes.";

pub fn note_terms(query: &str) -> HashSet<String> {
    terms(query)
        .into_iter()
        .filter(|w| {
            w.len() <= 48
                && !matches!(
                    w.as_str(),
                    "did"
                        | "was"
                        | "have"
                        | "from"
                        | "about"
                        | "remember"
                        | "notes"
                        | "memory"
                        | "when"
                        | "our"
                        | "your"
                        | "can"
                        | "could"
                        | "please"
                        | "tell"
                )
        })
        .collect()
}

fn label(name: &str) -> bool {
    (2..=32).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

pub(crate) fn terms(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3)
        .map(str::to_lowercase)
        .filter(|w| {
            !matches!(
                w.as_str(),
                "and"
                    | "you"
                    | "the"
                    | "this"
                    | "what"
                    | "how"
                    | "for"
                    | "that"
                    | "can"
                    | "with"
                    | "are"
            )
        })
        .collect()
}

// Conservative equivalence for self-contained explanations only. Preserve subject,
// case, numbers, order and negations. Never reuse answers across users or threads.
pub fn equivalent(prompt: &str) -> Option<&str> {
    let text = prompt.trim().trim_end_matches(['?', '.']).trim_end();
    let lower = text.to_ascii_lowercase();
    let mut start = 0;
    for qualifier in ["can you ", "could you ", "please "] {
        if lower[start..].starts_with(qualifier) {
            start += qualifier.len();
        }
    }
    let request = &lower[start..];
    let (prefix, suffix) = [
        ("explain ", ""),
        ("what is ", ""),
        ("what's ", ""),
        ("!explain ", ""),
        ("what does ", " mean"),
        ("define ", ""),
        ("give me a definition of ", ""),
    ]
    .into_iter()
    .find(|(p, q)| {
        request.starts_with(p) && request.ends_with(q) && request.len() > p.len() + q.len()
    })?;
    let topic = text[start + prefix.len()..text.len() - suffix.len()].trim();
    if !(4..=120).contains(&topic.len())
        || !topic
            .chars()
            .all(|c| c.is_alphanumeric() || " -+".contains(c))
        || topic.to_ascii_lowercase().split_whitespace().any(|w| {
            matches!(
                w,
                "this"
                    | "that"
                    | "those"
                    | "it"
                    | "my"
                    | "your"
                    | "our"
                    | "above"
                    | "earlier"
                    | "here"
                    | "current"
                    | "today"
                    | "latest"
                    | "weather"
                    | "now"
                    | "price"
                    | "previous"
                    | "again"
                    | "time"
                    | "these"
                    | "they"
                    | "new"
                    | "recent"
                    | "its"
                    | "he"
                    | "she"
                    | "them"
                    | "tomorrow"
                    | "yesterday"
                    | "currently"
                    | "live"
                    | "news"
                    | "status"
                    | "version"
                    | "release"
                    | "next"
                    | "last"
                    | "same"
                    | "other"
                    | "both"
                    | "then"
                    | "instead"
                    | "also"
                    | "more"
                    | "less"
                    | "first"
                    | "second"
                    | "former"
                    | "latter"
                    | "answer"
                    | "reply"
                    | "thread"
                    | "me"
                    | "you"
            )
        })
    {
        return None;
    }
    Some(topic)
}

// Keep context for related subjects, corrections and ordinary conversation.
pub fn unrelated_concepts(previous: &str, topic: &str) -> bool {
    equivalent(previous).is_some_and(|prior| {
        let (a, b) = (terms(prior), terms(topic));
        !a.is_empty() && !b.is_empty() && a.is_disjoint(&b)
    })
}

pub fn fingerprint(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for part in parts {
        h.update(part.len().to_le_bytes());
        h.update(part.as_bytes())
    }
    hex::encode(h.finalize())
}

impl Bot {
    pub fn memory(&self, user: &str, channel: &str, cmd: &str, args: &str) -> Result<String> {
        if !channel.starts_with('D') {
            return Err(notice("Use a DM for personal memories."));
        }
        let prefix = format!("memo:{user}:");
        if cmd == "!memories" && !args.is_empty() {
            let mut hits = self.db.search_notes(&prefix, args)?;
            if let Some(name) = self.db.get(&format!("focus:{user}"))?.as_str() {
                let q = terms(args);
                hits.extend(
                    self.focus_notes(user, name)?
                        .into_iter()
                        .filter(|r| !terms(s(&r["text"])).is_disjoint(&q)),
                );
            }
            if hits.is_empty() {
                return Ok(NO_MATCH.into());
            }
            self.metric("memory_searches");
            return Ok(hits
                .iter()
                .take(8)
                .map(|row| {
                    if row["auto"] == true {
                        format!(
                            "• {} · {}archives/{}/p{}",
                            s(&row["text"]),
                            self.workspace,
                            s(&row["channel"]),
                            s(&row["ts"]).replace('.', "")
                        )
                    } else {
                        format!("• {} · {}", s(&row["id"]), s(&row["text"]))
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"));
        }
        let rows = self.db.list(&prefix)?;
        if matches!(cmd, "!learn_on" | "!learn_off") {
            let on = cmd == "!learn_on";
            self.db
                .put(&format!("learning:{user}"), &json!(on), 3650 * DAY)?;
            if !on {
                self.reset_learning(user)?;
            }
            return Ok(if on {"preference learning is on."} else {"learning paused. saved notes are still available. say “clear my memories” to remove them."}.into());
        }
        if cmd == "!memories" {
            let mode = if self.db.get(&format!("learning:{user}"))? == false {
                "paused"
            } else {
                "on"
            };
            let mut lines = vec![format!("DM memories · learning {mode}")];
            if rows.is_empty() {
                lines.push("nothing saved yet. try “remember that I prefer Rust examples”.".into());
            }
            for row in &rows {
                let tag = if row["explicit"] == false {
                    " (learned)"
                } else {
                    ""
                };
                lines.push(format!("{}{tag} · {}", s(&row["id"]), s(&row["text"])));
            }
            if let Some(style) = self.db.get(&format!("learned:{user}"))?.as_str() {
                lines.push(format!("learned reply style · {style}"));
            }
            lines.push("say “forget memory ID”, “update memory ID new text”, “pause learning” or “resume learning”.".into());
            return Ok(lines.join("\n"));
        }
        self.db.clear(&format!("answer:{user}:"))?;
        if cmd == "!clear_memory" {
            self.db.clear(&prefix)?;
            self.db.clear_glob(&format!("obs:D*:*:*:{user}"))?;
            self.reset_learning(user)?;
            return Ok(
                "Personal memories cleared. Existing conversations keep their own history.".into(),
            );
        }
        if cmd == "!edit_memory" {
            let (slot, text) = args.split_once(' ').unwrap_or_default();
            let text = text.trim();
            if !label(slot)
                || text.is_empty()
                || text.len() > 360
                || !rows.iter().any(|v| v["id"] == slot)
            {
                return Err(notice(
                    "Use “update memory ID new text” with an existing ID and up to 360 bytes.",
                ));
            }
            self.db.take(&format!("hint:{user}:{slot}"))?;
            self.db.put(
                &format!("{prefix}{slot}"),
                &json!({"id":slot,"text":text,"at":now(),"explicit":true,"project":rows.iter().find(|r|r["id"]==slot).map(|r|&r["project"]),"kind":rows.iter().find(|r|r["id"]==slot).map(|r|&r["kind"])}),
                90 * DAY,
            )?;
            return Ok("updated that DM memory.".into());
        }
        if cmd == "!drop_memory" {
            if !label(args) || self.db.take(&format!("{prefix}{args}"))?.is_null() {
                return Err(notice("Unknown memory. Say “show my memories”."));
            }
            self.db.take(&format!("hint:{user}:{args}"))?;
            return Ok("Removed that memory.".into());
        }
        if args.is_empty() || args.len() > 360 || rows.len() >= 24 {
            return Err(notice("Use up to 24 memories of 360 bytes each."));
        }
        if rows.iter().any(|v| v["text"] == args) {
            return Ok("Already remembered.".into());
        }
        let id = cut(&id(), 10);
        self.db.put(
            &format!("{prefix}{id}"),
            &json!({"id":id,"text":args,"at":now()}),
            90 * DAY,
        )?;
        Ok(format!(
            "Saved for DM replies for 90 days. Say “forget memory {id}” to remove it."
        ))
    }

    pub fn focus_notes(&self, user: &str, name: &str) -> Result<Vec<Value>> {
        let mut rows = vec![];
        if self.db.get(&format!("learning:{user}"))? != false
            && self.db.get(&format!("observing:{user}"))? != false
            && self.consented(user)?
            && !self.banned(user)?
        {
            for mut row in self.db.project_observations(user, name, false)? {
                if row["replaced_by"].is_string() {
                    continue;
                }
                let channel = s(&row["channel"]);
                let thread = s(&row["thread"]);
                let watch = self.db.get(&format!("watch:{channel}:{thread}"))?;
                let (allowed, cutoff) = self.thread_access(channel, thread, user, &watch)?;
                if !allowed || !thread::newer(s(&row["ts"]), s(&cutoff)) {
                    continue;
                }
                row["text"] = json!(format!(
                    "{name} · {} · {}",
                    s(&row["kind"]),
                    s(&row["body"])
                ));
                row["at"] = json!(
                    s(&row["ts"])
                        .split('.')
                        .next()
                        .and_then(|v| v.parse::<i64>().ok())
                        .unwrap_or_default()
                );
                rows.push(row)
            }
        }
        Ok(rows)
    }

    pub fn recalled(&self, user: &str, prompt: &str) -> Result<String> {
        let q = note_terms(prompt);
        let focus = self.db.get(&format!("focus:{user}"))?;
        let mut matches = Vec::new();
        let prefix = format!("memo:{user}:");
        let mut rows = self.db.list(&prefix)?;
        if let Some(name) = focus.as_str() {
            rows.extend(self.focus_notes(user, name)?);
        }
        if rows.is_empty() {
            return Ok(String::new());
        }
        let hits = self.db.search_notes(&prefix, prompt)?;
        for m in rows {
            if matches!(s(&m["id"]), "links" | "threads") && m["value"].is_string() {
                continue;
            }
            let text = s(&m["text"]);
            let mut score = terms(text).intersection(&q).count();
            if let Some(rank) = hits.iter().position(|r| r["id"] == m["id"]) {
                score += if rank == 0 { 2 } else { 1 };
            }
            if let Some(project) = m["project"].as_str() {
                let direct = prompt
                    .split(|c: char| !c.is_alphanumeric() && c != '-')
                    .any(|w| w.eq_ignore_ascii_case(project));
                if !direct && focus != project {
                    continue;
                }
                score += if direct { 6 } else { 2 };
                if m["kind"] == "correction" {
                    score += 2;
                }
            }
            if m["id"] == "language"
                && score == 0
                && ![
                    "code",
                    "coding",
                    "function",
                    "program",
                    "example",
                    "examples",
                    "script",
                    "implementation",
                    "algorithm",
                    "debug",
                ]
                .iter()
                .any(|word| q.contains(*word))
            {
                continue;
            }
            if score > 0 || text.to_lowercase().starts_with("i prefer ") {
                matches.push((score, m["at"].as_i64().unwrap_or_default(), text.to_owned()));
            }
        }
        if !matches.is_empty() {
            self.metric("memory_recalls")
        }
        matches.sort_unstable_by(|a, b| b.cmp(a));
        Ok(matches
            .into_iter()
            .take(3)
            .map(|v| v.2)
            .collect::<Vec<_>>()
            .join("\n"))
    }

    pub fn skill_command(
        &self,
        user: &str,
        channel: &str,
        history: &str,
        cmd: &str,
        args: &str,
    ) -> Result<String> {
        if cmd == "!skills" {
            let names = self
                .db
                .list("skill:")?
                .iter()
                .map(|v| s(&v["name"]).to_owned())
                .collect::<Vec<_>>();
            return Ok(if names.is_empty() {
                "No custom skills yet.".into()
            } else {
                format!(
                    "Use skill NAME followed by your task.\n{}",
                    names.join(" · ")
                )
            });
        }
        if !self.privileged(user, channel) {
            return Err(notice("Only the owner can edit skills in a DM."));
        }
        let (name, instructions) = args.split_once(' ').unwrap_or((args, ""));
        if !label(name) {
            return Err(notice(
                "Use a 2–32 character name with letters, digits or hyphens.",
            ));
        }
        let key = format!("skill:{name}");
        match cmd {
            "!drop_skill" => {
                self.db.take(&format!("published:{name}"))?;
                self.db.take(&format!("suggestion:{name}"))?;
                self.db
                    .put(&format!("dismissed:{name}"), &json!(true), 30 * DAY)?;
                self.db.take(&key)?;
                self.db.take(&format!("skill_preview:{name}"))?;
                return Ok("Skill removed.".into());
            }
            "!accept_skill" => {
                let proposal = self.db.take(&format!("skill_preview:{name}"))?;
                if proposal["owner"] != user
                    || proposal["channel"] != channel
                    || proposal["base"] != self.db.get(&key)?
                    || proposal["token"] != instructions
                    || instructions.is_empty()
                {
                    return Err(notice("Invalid or expired proposal."));
                }
                if proposal["base"].is_null() && self.db.live_count("skill:")? >= 24 {
                    return Err(notice("Remove a skill before adding another."));
                }
                self.db.put(&key, &proposal["skill"], 365 * DAY)?;
                self.db.take(&format!("published:{name}"))?;
                self.db.take(&format!("suggestion:{name}"))?;
                self.audit(user, &format!("approved skill {name}"));
                return Ok(format!("Published {name}. Say “use skill {name} …”."));
            }
            _ => (),
        }
        let prior = self.db.get(history)?;
        let template = if cmd == "!capture" {
            prior
                .as_array()
                .and_then(|v| v.iter().rev().find(|x| x["role"] == "user"))
                .map(|v| s(&v["content"]))
                .unwrap_or_default()
        } else {
            instructions
        };
        if template.is_empty() || template.len() > 900 || template.starts_with('!') {
            return Err(notice(
                "Provide plain instructions after the name, up to 900 bytes.",
            ));
        }
        let token = cut(&id(), 10);
        self.db.put(&format!("skill_preview:{name}"),&json!({"owner":user,"channel":channel,"token":token,"base":self.db.get(&key)?,"skill":{"name":name,"text":template}}),600)?;
        Ok(format!(
            "Shared skill preview · {name}\n{template}\nEveryone can use these instructions. Remove private details first. No tools or permissions are granted. Say “approve skill {name} {token}” within 10 minutes."
        ))
    }

    pub fn skill_input(&self, args: &str) -> Result<String> {
        let (name, task) = args.split_once(' ').unwrap_or_default();
        let skill = self.db.get(&format!("skill:{name}"))?;
        if !label(name) || task.is_empty() || skill["name"] != name {
            return Err(notice("Use “list skills”, then “use skill NAME task”."));
        }
        Ok(json!({"requested_format":skill["text"],"task":task}).to_string())
    }

    pub fn pace(&self) -> Result<(i64, bool)> {
        let current = self.db.get(&self.db.month()?)?.as_i64().unwrap_or_default();
        let ts = jiff::Timestamp::from_second(now())?.to_zoned_datetime(jiff::tz::TimeZone::UTC);
        let elapsed = (ts.day() as i64 - 1) * DAY + now() % DAY;
        let projected = current * (ts.date().days_in_month() as i64 * DAY) / elapsed.max(DAY);
        Ok((projected, current > 20_000_000 || projected > 23_750_000))
    }

    pub fn record_trial(&self, user: &str, trial_id: &Value, rating: &str) -> Result<()> {
        if !trial_id.is_string() {
            return Ok(());
        }
        let mut trial = self.db.get("strategy:trial")?;
        if trial["id"] != *trial_id || self.db.get("strategy")? != trial["next"] {
            return Ok(());
        }
        trial["members"][user] = json!(rating == "good");
        let members = trial["members"].as_object().context("ratings")?;
        if members.len() < 5 {
            let until = trial["until"].as_i64().unwrap_or_else(|| now() + 7 * DAY);
            trial["until"] = json!(until);
            self.db.put("strategy:trial", &trial, until - now())?;
        } else {
            if members.values().filter(|v| **v == false).count() >= 4 {
                self.db.put("strategy", &trial["prior"], 365 * DAY)?;
                self.db.take("strategy:previous")?;
                self.db.take("strategy:pending")?;
                self.audit("Breezy","Reverted reply style after negative feedback from four or more distinct members");
            }
            self.db.take("strategy:trial")?;
        }
        Ok(())
    }

    pub fn diagnostics(&self) -> Result<String> {
        let (forecast, save) = self.pace()?;
        let m = |k| self.metric_today(k);
        let stats = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let rss = stats
            .lines()
            .find_map(|l| l.strip_prefix("VmRSS:"))
            .unwrap_or("unavailable")
            .trim();
        let cpu = std::fs::read_to_string("/proc/self/schedstat")
            .ok()
            .and_then(|x| x.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or_default()
            / 1_000_000;
        let mut advice = vec![];
        if m("provider_errors") > 0 {
            advice.push("Check provider errors and reserved spend before retrying.")
        }
        if m("job_errors") > 0 {
            advice.push("Inspect failed job checkpoints before resuming.")
        }
        if m("rejected") > m("approved") {
            advice.push("Review participation examples with !teach and !tune.")
        }
        if m("bad") > 0 {
            advice.push("Review feedback with !improve before changing style.")
        }
        if save {
            advice.push("Review recurring searches and schedules. Economy routing active.")
        }
        if advice.is_empty() {
            advice.push("No intervention suggested.")
        }
        let mut active = 0;
        self.db.scan("work:", None, |j| {
            if matches!(s(&j["state"]), "queued" | "running") {
                active += 1
            }
        })?;
        Ok(format!(
            "Nest · {rss} resident · {cpu} ms CPU since start\nProjected monthly AI spend at current pace · ${:.2} · {}\nToday · {} reused answers · {} incremental summaries · {} input bytes omitted from recaps\n{active} active jobs · {} job failures · {} rejected controls\n{}",
            forecast as f64 / 1e6,
            if save { "economy" } else { "normal" },
            m("reuse"),
            m("delta"),
            m("saved_bytes"),
            m("job_errors"),
            self.db
                .get(&format!("denied:{}", now() / DAY))?
                .as_u64()
                .unwrap_or_default(),
            advice.join("\n")
        ))
    }
}

// Learn only these canonical values. Never save arbitrary snippets, quotes,
// names, or inferred traits from ordinary conversation.
pub fn preference(text: &str) -> Option<(&'static str, &'static str, bool)> {
    let text = text
        .trim()
        .trim_end_matches(['.', '!'])
        .to_ascii_lowercase();
    let clean = text.strip_prefix("actually, ").unwrap_or(&text);
    let clean = clean.strip_prefix("please ").unwrap_or(clean);
    let explicit = [
        "i prefer ",
        "i like ",
        "from now on, ",
        "from now on ",
        "always ",
    ]
    .into_iter()
    .find_map(|p| clean.strip_prefix(p));
    let request = explicit.unwrap_or(clean);
    let (slot, value) = match request {
        "use raw links" | "send raw links" | "use full urls" | "show full urls" | "raw links"
        | "full urls" | "use plain links" => ("links", "full URLs"),
        "use inline links" | "use hyperlinks" | "inline links" => ("links", "inline links"),
        "include thread replies"
        | "include replies"
        | "read thread replies"
        | "check the replies too" => ("threads", "include thread replies"),
        "only read top-level posts" | "top-level posts only" | "skip thread replies" => {
            ("threads", "top-level posts only")
        }
        "make it shorter" | "shorter" | "keep it short" | "short answers" | "short replies"
        | "concise answers" | "keep answers short" | "be concise" => ("length", "short answers"),
        "more detail"
        | "more details"
        | "go into detail"
        | "detailed answers"
        | "detailed explanations" => ("length", "detailed answers"),
        "bullet points" | "use bullet points" | "use bullets" | "make it bullets" => {
            ("layout", "bullet points")
        }
        "no bullets" | "use paragraphs" | "paragraphs" | "no bullet points" => {
            ("layout", "paragraphs without bullets")
        }
        "show an example" | "give me an example" | "include examples" | "worked examples" => {
            ("format", "worked examples")
        }
        _ => {
            let raw = request.strip_prefix("use ").unwrap_or(request);
            let name = raw
                .strip_suffix(" for examples")
                .or_else(|| raw.strip_suffix(" examples"))?;
            let lang = [
                "Rust",
                "Python",
                "JavaScript",
                "TypeScript",
                "Go",
                "C",
                "C++",
                "Java",
                "Ruby",
                "Swift",
                "Kotlin",
                "Bash",
                "SQL",
            ]
            .into_iter()
            .find(|x| x.eq_ignore_ascii_case(name))?;
            return Some(("language", lang, explicit.is_some()));
        }
    };
    Some((slot, value, explicit.is_some()))
}

impl Bot {
    // Only these fixed choices can affect a channel. Free-form DM notes and
    // edits never become workspace instructions.
    pub fn raw_links(&self, user: &str, prompt: &str) -> Result<bool> {
        Ok(stream::wants_urls(prompt)
            || self.db.get(&format!("memo:{user}:links"))?["value"] == "full URLs")
    }
    pub fn reset_learning(&self, user: &str) -> Result<()> {
        self.db.clear(&format!("visual:{user}:"))?;
        self.db
            .clear_glob(&format!("input:observer:*:*:*:{user}"))?;
        self.db.take(&format!("focus:{user}"))?;
        self.db.clear(&format!("hint:{user}:"))?;
        for name in ["learned", "samples"] {
            self.db.take(&format!("{name}:{user}"))?;
        }
        Ok(())
    }

    pub fn observe_preference(&self, user: &str, prompt: &str) -> Result<Option<String>> {
        let Some((slot, value, explicit)) = preference(prompt) else {
            return Ok(None);
        };
        if self.db.get(&format!("learning:{user}"))? == false || !self.enabled(user)? {
            return Ok(None);
        }
        let key = format!("memo:{user}:{slot}");
        let saved = self.db.get(&key)?;
        let signal = format!("hint:{user}:{slot}");
        if saved["value"] == value {
            self.db.take(&signal)?;
            return Ok(Some(format!(
                "already saved. say “forget memory {slot}” to remove it."
            )));
        }
        if !explicit {
            // Two consecutive matching signals in this category within a week.
            if saved["explicit"] == true {
                return Ok(None);
            }
            if self.db.get(&signal)? != value {
                self.db.put(&signal, &json!(value), 7 * DAY)?;
                return Ok(None);
            }
        }
        if saved.is_null() && self.db.live_count(&format!("memo:{user}:"))? >= 24 {
            return Ok(Some(
                "your memory is full. say “show my memories” to make room.".into(),
            ));
        }
        self.db.take(&signal)?;
        let text = if slot == "language" {
            format!("I prefer {value} for code examples")
        } else {
            format!("I prefer {value}")
        };
        let days = if explicit { 90 } else { 30 };
        self.db.put(
            &key,
            &json!({"id":slot,"text":text,"at":now(),"value":value,"explicit":explicit}),
            days * DAY,
        )?;
        self.metric("preferences");
        if matches!(slot, "links" | "threads") {
            return Ok(Some(format!(
                "got it, i’ll use {value} for your requests for {days} days. DM “forget memory {slot}” to undo."
            )));
        }
        Ok(Some(format!(
            "got it, i’ll remember that for your DMs for {days} days. say “forget memory {slot}” to undo."
        )))
    }
}
