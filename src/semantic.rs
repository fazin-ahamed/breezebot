// Rerank an authorized shortlist only. A vector never grants access to its source.
use crate::*;

pub const MODEL: &str = "text-embedding-3-small";
const DIM: usize = 256;
#[derive(Clone, Copy, PartialEq)]
pub enum Scope {
    Personal,
    Thread,
    Conversation,
}

#[derive(PartialEq)]
struct Note {
    key: String,
    body: String,
    label: String,
    link: String,
}

fn vector(v: &Value) -> Option<Vec<u8>> {
    let data = v.as_array()?;
    if data.len() != DIM {
        return None;
    }
    let mut norm = 0.;
    for item in data {
        norm += item.as_f64()?.powi(2);
    }
    let norm = norm.sqrt();
    if !norm.is_finite() || norm == 0. {
        return None;
    }
    Some(
        data.iter()
            .map(|x| (x.as_f64().unwrap() / norm * 127.).round() as i8 as u8)
            .collect(),
    )
}

fn similarity(a: &[u8], b: &[u8]) -> f32 {
    let (mut ab, mut aa, mut bb) = (0, 0, 0);
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (x as i8 as i32, y as i8 as i32);
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    ab as f32 / ((aa as f32) * (bb as f32)).sqrt().max(1.)
}

impl Bot {
    fn candidates(
        &self,
        user: &str,
        channel: &str,
        thread: &str,
        scope: Scope,
    ) -> Result<Vec<Note>> {
        if self.cancelled()
            || !self.consented(user)?
            || self.banned(user)?
            || self.db.get(&format!("learning:{user}"))? == false
            || self.db.get(&format!("observing:{user}"))? == false
        {
            return Ok(vec![]);
        }
        let mut notes = Vec::new();
        let mut observations = Vec::new();
        let dm = channel.starts_with('D');
        if dm && scope != Scope::Thread {
            let focus = self.db.get(&format!("focus:{user}"))?;
            if let Some(name) = focus.as_str() {
                observations = self.focus_notes(user, name)?;
            }
            let mut memos = self.db.list(&format!("memo:{user}:"))?;
            memos.sort_by_key(|m| std::cmp::Reverse(m["at"].as_i64()));
            for m in memos {
                if m["value"].is_string()
                    || (m["project"].is_string()
                        && m["project"] != focus
                        && scope != Scope::Personal)
                {
                    continue;
                }
                let id = s(&m["id"]);
                notes.push(Note {
                    key: format!("memo:{user}:{id}"),
                    body: s(&m["text"]).to_owned(),
                    label: format!("DM note {id}"),
                    link: format!("`{id}`"),
                });
            }
        }
        if scope != Scope::Personal {
            let watch = self.db.get(&format!("watch:{channel}:{thread}"))?;
            if watch["private_lookup"] != true && watch["active"] != false {
                let mut recent = Vec::new();
                self.db
                    .scan(&format!("obs:{channel}:{thread}:"), Some(24), |r| {
                        recent.push(r)
                    })?;
                for mut row in recent {
                    let author = s(&row["user"]);
                    if (dm && author != user)
                        || self.db.get(&format!("learning:{author}"))? == false
                        || self.db.get(&format!("observing:{author}"))? == false
                    {
                        continue;
                    }
                    let (allowed, cutoff) = self.thread_access(channel, thread, author, &watch)?;
                    if !allowed || !thread::newer(s(&row["ts"]), s(&cutoff)) {
                        continue;
                    }
                    row["channel"] = json!(channel);
                    row["thread"] = json!(thread);
                    observations.push(row);
                }
            }
        }
        for row in observations {
            if row["replaced_by"].is_string() {
                continue;
            }
            let (c, t, ts, author) = (
                s(&row["channel"]),
                s(&row["thread"]),
                s(&row["ts"]),
                s(&row["user"]),
            );
            notes.push(Note {
                key: format!("obs:{c}:{t}:{ts}:{author}"),
                body: s(&row["body"]).into(),
                label: format!("{author} at {ts}"),
                link: format!(
                    "[original]({}archives/{c}/p{})",
                    self.workspace,
                    ts.replace('.', "")
                ),
            });
        }
        let mut seen = std::collections::HashSet::new();
        notes.retain(|n| {
            !n.body.is_empty() && !projects::private(&n.body) && seen.insert(n.body.to_lowercase())
        });
        Ok(notes)
    }

    pub async fn semantic_recall(
        &self,
        user: &str,
        channel: &str,
        thread: &str,
        query: &str,
        scope: Scope,
    ) -> Result<String> {
        if query.len() > 450
            || projects::private(query)
            || query.contains("://")
            || query.contains(['<', '>', '`', '\n'])
            || intelligence::note_terms(query).is_empty()
            || agent::follow_up(query)
            || self.permitted("memory").is_err()
            || self.pace()?.1
        {
            return Ok(String::new());
        }
        if scope == Scope::Conversation {
            let q = query.to_ascii_lowercase();
            if !q.split(|c: char| !c.is_alphanumeric()).any(|w| {
                matches!(
                    w,
                    "my" | "our"
                        | "we"
                        | "earlier"
                        | "previous"
                        | "previously"
                        | "again"
                        | "recall"
                        | "remember"
                        | "decide"
                        | "decided"
                        | "last"
                        | "before"
                        | "yesterday"
                        | "remind"
                )
            }) {
                return Ok(String::new());
            }
        }
        let notes = self.candidates(user, channel, thread, scope)?;
        if notes.is_empty() {
            return Ok(String::new());
        }
        let mut batch = vec![query];
        let mut pending = vec![];
        let mut vectors = vec![];
        for (i, n) in notes.iter().enumerate() {
            let cached = self.db.note_vector(&n.key)?;
            if cached.is_none() && pending.len() < 24 {
                batch.push(&n.body);
                pending.push(i);
            }
            vectors.push(cached);
        }
        let params = json!({"model":MODEL,"dimensions":DIM,"input":batch});
        let data = self.call_provider(&params, "memory").await?;
        let Some(rows) = data["data"]
            .as_array()
            .filter(|rows| rows.len() == batch.len())
        else {
            return Ok(String::new());
        };
        let mut result = vec![None; batch.len()];
        for row in rows {
            let slot = row["index"].as_u64().context("embedding index")? as usize;
            ensure!(
                slot < result.len() && result[slot].is_none(),
                "embedding order"
            );
            result[slot] = Some(vector(&row["embedding"]).context("embedding dimensions")?);
        }
        if self.permitted("memory").is_err()
            || self.candidates(user, channel, thread, scope)? != notes
        {
            return Ok(String::new());
        }
        let q = result[0].take().unwrap();
        for (slot, i) in pending.into_iter().enumerate() {
            let bytes = result[slot + 1].take().unwrap();
            self.db.cache_note_vector(&notes[i].key, &bytes)?;
            vectors[i] = Some(bytes);
        }
        let mut scored: Vec<_> = notes
            .iter()
            .zip(vectors)
            .filter_map(|(n, v)| {
                let score = similarity(&q, &v?);
                (score >= 0.38).then_some((score, n))
            })
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        if !scored.is_empty() {
            self.metric("semantic_hits");
            self.metric("memory_recalls");
        }
        Ok(scored
            .into_iter()
            .take(2)
            .map(|(_, n)| {
                if scope == Scope::Conversation {
                    format!("[{}] {}", n.label, n.body)
                } else {
                    format!("• {} · {}", n.link, n.body)
                }
            })
            .collect::<Vec<_>>()
            .join("\n"))
    }
}
