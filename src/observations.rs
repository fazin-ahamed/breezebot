use crate::*;

pub const NO_MATCH: &str = "no matching notes in this thread.";

fn safe(text: &str) -> bool {
    (4..=360).contains(&text.len())
        && !text.contains(['\n', '?', '<', '>', '@'])
        && !projects::private(text)
}

pub fn negative_feedback(lower: &str) -> bool {
    [
        "that was wrong, ",
        "that's wrong, ",
        "that’s wrong, ",
        "your answer was wrong",
        "you got that wrong",
        "that didn't help, ",
        "that didn’t help, ",
    ]
    .iter()
    .any(|p| lower.starts_with(p))
}
fn correction(lower: &str) -> bool {
    negative_feedback(lower)
        || [
            "correction: ",
            "no, i meant ",
            "no i meant ",
            "actually, it is ",
            "actually it's ",
            "actually, it's ",
            "actually we use ",
            "i meant ",
        ]
        .iter()
        .any(|p| lower.starts_with(p))
}

impl Bot {
    pub fn observe_thread(
        &self,
        user: &str,
        channel: &str,
        thread: &str,
        ts: &str,
        text: &str,
    ) -> Result<()> {
        let lower = text.to_ascii_lowercase();
        if channel.starts_with('D')
            || !safe(text)
            || (!correction(&lower)
                && ![
                    "we switched to ",
                    "we settled on ",
                    "we are using ",
                    "the plan is ",
                    "the deadline is ",
                    "deadline: ",
                    "we fixed ",
                    "the fix was ",
                    "we verified ",
                    "we ruled out ",
                    "we still need to ",
                    "we're blocked by ",
                    "we’re blocked by ",
                    "the owner is ",
                    "constraint: ",
                    "decision: ",
                    "we decided ",
                    "we chose ",
                    "we agreed ",
                    "we're using ",
                    "next: ",
                    "the next step is ",
                    "blocked by ",
                    "bug: ",
                ]
                .iter()
                .any(|p| lower.starts_with(p)))
        {
            return Ok(());
        }
        if self.db.get(&format!("learning:{user}"))? == false
            || self.db.get(&format!("observing:{user}"))? == false
        {
            return Ok(());
        }
        let watch = self.db.get(&format!("watch:{channel}:{thread}"))?;
        let (allowed, cutoff) = self.thread_access(channel, thread, user, &watch)?;
        if watch["active"] != true
            || watch["private_lookup"] == true
            || !allowed
            || !thread::newer(ts, s(&cutoff))
        {
            return Ok(());
        }
        let key = format!("obs:{channel}:{thread}:{ts}:{user}");
        self.db.put(
            &key,
            &json!({"user":user,"id":&id()[..8],"ts":ts,"body":text}),
            30 * DAY,
        )
    }

    pub fn thread_notes(
        &self,
        channel: &str,
        thread: &str,
        requester: &str,
        cmd: &str,
        arg: &str,
    ) -> Result<String> {
        let prefix = format!("obs:{channel}:{thread}:");
        let search = cmd == "!notes" && !arg.is_empty();
        let indexed = if search || cmd == "recall" {
            self.db.search_notes(&prefix, arg)?
        } else {
            vec![]
        };
        let matched: std::collections::HashSet<_> =
            indexed.iter().map(|v| s(&v["id"]).to_owned()).collect();
        let mut rows = indexed;
        if !search {
            // Old matches remain editable even after newer observations arrive.
            if matches!(cmd, "!forget_note" | "!correct_note") {
                let wanted = arg.split_whitespace().next().unwrap_or_default();
                self.db.scan(&prefix, None, |v| {
                    if v["user"] == requester && v["id"] == wanted {
                        rows.push(v)
                    }
                })?;
            } else {
                self.db.scan(&prefix, Some(24), |v| rows.push(v))?;
            }
        }
        if rows.is_empty() && cmd == "recall" {
            return Ok(String::new());
        }
        if cmd == "recall" {
            rows.sort_by_key(|r| !correction(&s(&r["body"]).to_ascii_lowercase()));
        }
        let watch = self.db.get(&format!("watch:{channel}:{thread}"))?;
        let (target, new) = arg.split_once(' ').unwrap_or((arg, ""));
        let mut shown = vec![];
        let mut seen = std::collections::HashSet::new();
        let mut access = HashMap::new();
        let words = arg.to_ascii_lowercase();
        let all = agent::follow_up(arg)
            || [
                "decided",
                "decision",
                "next step",
                "blocker",
                "what did we",
                "remind me",
            ]
            .iter()
            .any(|k| words.contains(k));
        for mut row in rows {
            let author = s(&row["user"]).to_owned();
            let body = s(&row["body"]);
            if cmd == "!correct_note" || cmd == "!forget_note" {
                if author != requester || row["id"] != target {
                    continue;
                }
                let key = format!("{prefix}{}:{author}", s(&row["ts"]));
                if cmd == "!forget_note" {
                    self.db.take(&key)?;
                    return Ok("deleted that note.".into());
                }
                if !safe(new) {
                    return Ok("use a short statement without tags or secrets.".into());
                }
                row["replaced_by"] = Value::Null;
                row["auto"] = json!(false);
                row["body"] = json!(new);
                self.db.put(&key, &row, 30 * DAY)?;
                return Ok("updated that note.".into());
            }
            let normalized = body.to_ascii_lowercase();
            if cmd == "recall"
                && !all
                && !matched.contains(s(&row["id"]))
                && !(author == requester
                    && correction(&normalized)
                    && words.split_whitespace().count() <= 6)
                && !words
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|w| w.len() >= 4 && normalized.contains(w))
            {
                continue;
            }
            if channel.starts_with('D') && author != requester {
                continue;
            }
            if !access.contains_key(&author) {
                let (allowed, cutoff) = self.thread_access(channel, thread, &author, &watch)?;
                access.insert(
                    author.clone(),
                    (
                        allowed
                            && self.db.get(&format!("learning:{author}"))? != false
                            && self.db.get(&format!("observing:{author}"))? != false,
                        cutoff,
                    ),
                );
            }
            let (allowed, cutoff) = &access[&author];
            let superseded = row["replaced_by"].is_string();
            if !allowed
                || (cutoff.is_string() && !thread::newer(s(&row["ts"]), s(cutoff)))
                || (cmd == "recall" && superseded)
                || !seen.insert(normalized)
            {
                continue;
            }
            let kind = if superseded {
                "superseded"
            } else {
                s(&row["kind"])
            };
            let tag = if kind.is_empty() {
                String::new()
            } else {
                format!(" · {kind}")
            };
            if cmd == "recall" {
                shown.push(format!("[{} at {}{tag}] {body}", author, s(&row["ts"])));
                if shown.len() == if all { 6 } else { 3 } {
                    break;
                }
            } else {
                let ts = s(&row["ts"]).replace('.', "");
                shown.push(format!(
                    "• [original]({}archives/{channel}/p{ts}) · `{}`{tag} {body}",
                    self.workspace,
                    s(&row["id"])
                ));
                if shown.len() == 12 {
                    break;
                }
            }
        }
        if cmd == "recall" {
            if !shown.is_empty() {
                self.metric("memory_recalls")
            }
            return Ok(shown.join("\n"));
        }
        if cmd != "!notes" {
            return Ok("that note is missing or belongs to someone else.".into());
        }
        if search {
            self.metric("memory_searches");
            if shown.is_empty() {
                return Ok(NO_MATCH.into());
            }
        }
        if shown.is_empty() {
            return Ok("no saved notes in this thread.".into());
        }
        Ok(format!(
            "{}\nEdit yours with “correct thread note ID new text” or “forget thread note ID”.",
            shown.join("\n")
        ))
    }
}

#[test]
fn notes_respect_scope_recall_ownership_and_revocation() -> Result<()> {
    let b = tests::fixture();
    b.db.put("watch:C:1", &json!({"active":true}), DAY)?;
    for (ts, text) in [
        ("1.1", "we chose Rust"),
        ("1.2", "decision: secret key"),
        ("1.3", "hey there"),
        ("1.4", "we decided to skip?"),
    ] {
        b.observe_thread("UA", "C", "1", ts, text)?;
    }
    assert_eq!(b.db.live_count("obs:")?, 1);
    let read = |channel| b.thread_notes(channel, "1", "UB", "recall", "why Rust?");
    assert_eq!(read("C")?, "[UA at 1.1] we chose Rust");
    assert_eq!(read("C2")?, "");
    let note = b.db.get("obs:C:1:1.1:UA")?;
    let arg = format!("{} we chose Rust 2024", s(&note["id"]));
    b.thread_notes("C", "1", "UB", "!correct_note", &arg)?;
    assert_eq!(read("C")?, "[UA at 1.1] we chose Rust");
    b.thread_notes("C", "1", "UA", "!correct_note", &arg)?;
    assert_eq!(read("C")?, "[UA at 1.1] we chose Rust 2024");
    b.thread_notes("C", "1", "UA", "!forget_note", s(&note["id"]))?;
    assert_eq!(read("C")?, "");
    b.observe_thread("UA", "C", "1", "1.5", "next: Rust")?;
    b.set_consent("UA", false)?;
    assert_eq!(b.db.live_count("obs:")?, 0);
    Ok(())
}
