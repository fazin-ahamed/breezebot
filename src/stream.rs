use crate::{tools::notice, *};

fn event(line: &[u8]) -> Result<Option<Value>> {
    let Some(data) = line.strip_prefix(b"data:") else {
        return Ok(None);
    };
    if data.trim_ascii() == b"[DONE]" {
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(data)?))
}

#[derive(Default)]
pub struct Progress {
    pub foreground: bool,
    pub failed: bool,
    started: bool,
    finished: bool,
    task: usize,
    title: String,
    pub event_ts: Option<String>,
    pub recent_repos: Vec<String>,
    pub listed_threads: Vec<String>,
    pub ts: Option<String>,
    pub tokens: u64,
    pub repo: Option<String>,
    pub image_file: Option<String>,
    steps: Vec<&'static str>,
    summary: Option<String>,
}

// Slack's native AI block handles Markdown, including tables and code fences.
// Never translate model text into Slack mention tokens or broadcast directives.
pub fn markdown(text: &str) -> Value {
    let safe = text
        .replace("<@", "&lt;@")
        .replace("<!", "&lt;!")
        .replace("<#", "&lt;#");
    let mut body = cut(&safe, 11970);
    let truncated = body.len() != safe.len();
    if body.matches("```").count() % 2 != 0 {
        body.push_str("\n```");
    }
    if truncated {
        body.push_str("\n\n[Output truncated.]");
    }
    json!({"type":"markdown","text":body})
}

// Retry only after Slack explicitly rejects the Markdown schema. Preserve
// source links and action controls in the fallback message.
pub fn plain_fallback(params: &Value) -> Option<Value> {
    let blocks = params["blocks"].as_array()?;
    let mut next = vec![];
    let mut changed = false;
    for block in blocks {
        if block["type"] != "markdown" {
            next.push(block.clone());
            continue;
        }
        changed = true;
        let chars: Vec<_> = s(&block["text"]).chars().collect();
        for chunk in chars.chunks(2900) {
            next.push(json!({"type":"section","text":{"type":"plain_text","text":chunk.iter().collect::<String>(),"emoji":false}}));
        }
    }
    if !changed {
        return None;
    }
    let mut fallback = params.clone();
    fallback["blocks"] = Value::Array(next);
    Some(fallback)
}

fn context(text: &str) -> Value {
    json!({"type":"context","elements":[{"type":"plain_text","text":text,"emoji":false}]})
}

pub fn finish(blocks: &mut Vec<Value>, answer: bool) {
    let _ = control::RUN.try_with(|r| {
        let state = r.stream.lock().unwrap();
        if answer && let Some(summary) = &state.summary {
            blocks.push(context(&format!("Approach · {summary}")));
        }
        if !state.foreground && !state.steps.is_empty() {
            blocks.push(context(&format!("Tools · {}", state.steps.join("  →  "))));
        }
    });
}

// Only the provider's optional public summary is displayable. Keep it local to
// this run and never serialize encrypted content or internal reasoning fields.
fn public_summary(text: &str) -> Option<String> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| l.len() > 20 && !l.starts_with(['#', '*']))?;
    if line.contains(['<', '>', '`'])
        || line.contains("://")
        || line.contains("xox")
        || line.contains("sk-")
    {
        return None;
    }
    let end = line.find(". ").map_or(line.len(), |i| i + 1);
    (end <= 260).then(|| polish(&line[..end]).into_owned())
}

pub fn capture(result: &Value) {
    if let Some(summary) = result["output"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["type"] == "reasoning")
        .flat_map(|v| v["summary"].as_array().into_iter().flatten())
        .filter(|v| v["type"] == "summary_text")
        .find_map(|v| public_summary(s(&v["text"])))
    {
        let _ = control::RUN.try_with(|r| r.stream.lock().unwrap().summary = Some(summary));
    }
}

fn native() -> bool {
    control::RUN
        .try_with(|r| r.stream.lock().unwrap().task > 0)
        .unwrap_or(false)
}
fn task_chunk(id: usize, title: &str, status: &str) -> Value {
    json!({"type":"task_update","id":format!("step-{id}"),"title":title,"status":status})
}

impl Bot {
    pub async fn interrupt_turn(
        &self,
        user: &str,
        channel: &str,
        thread: &str,
        at: &str,
        event: &Value,
    ) -> Result<()> {
        let job = format!("job:history:{channel}:{thread}:{user}");
        let active = self.db.get(&job)?;
        let Some(key) = active.as_str() else {
            return Ok(());
        };
        let start = self.db.get(&format!("turn-start:{key}"))?;
        if start.is_string() && !thread::newer(at, s(&start)) {
            return Ok(());
        }
        let stream = self.db.get(&format!("turn-stream:{key}"))?;
        if let Some(ids) = event["streaming_message_ts"].as_array()
            && !ids.is_empty()
            && !ids.contains(&stream)
        {
            return Ok(());
        }
        if self.db.take(key)? != true {
            return Ok(());
        }
        self.db.take(&job)?;
        if event["type"] == "agent_session_stopped" {
            let _ = self
                .slack(
                    "agents.sessions.setStatus",
                    json!({"channel_id":channel,"thread_ts":thread,"status":"active"}),
                )
                .await;
        }
        // A streamed turn edits its own message on cancellation.
        if stream.is_null() {
            self.post(channel, thread, "Stopped.", vec![]).await?;
        }
        Ok(())
    }

    pub async fn start_session(&self) {
        let Ok(Some(params))=control::RUN.try_with(|r| {
            let mut state=r.stream.lock().unwrap();
            if !state.foreground || state.started {return None}
            state.started=true;
            Some(json!({"channel_id":r.channel,"thread_ts":r.thread,"initiator_user_id":r.user,"status":"processing"}))
        }) else {return};
        if self.cancelled() {
            return;
        }
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            self.slack("agents.sessions.setStatus", params),
        )
        .await;
    }

    pub async fn close_session(&self) {
        let (started, finished, channel, thread) = control::RUN.with(|r| {
            let state = r.stream.lock().unwrap();
            (
                state.started,
                state.finished,
                r.channel.clone(),
                r.thread.clone(),
            )
        });
        if started && !finished {
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                self.slack(
                    "agents.sessions.setStatus",
                    json!({"channel_id":channel,"thread_ts":thread,"status":"active"}),
                ),
            )
            .await;
        }
    }

    async fn task_update(&self, title: &str) -> Result<bool> {
        let (channel, thread, user, key, ts, task, previous, foreground) = control::RUN.with(|r| {
            let state = r.stream.lock().unwrap();
            (
                r.channel.clone(),
                r.thread.clone(),
                r.user.clone(),
                r.key.clone(),
                state.ts.clone(),
                state.task,
                state.title.clone(),
                state.foreground,
            )
        });
        if !foreground || ts.is_some() && task == 0 {
            return Ok(false);
        }
        if previous == title {
            return Ok(true);
        }
        let mut chunks = vec![];
        if task > 0 {
            chunks.push(task_chunk(task, &previous, "complete"))
        }
        chunks.push(task_chunk(task + 1, title, "in_progress"));
        let new_ts = if let Some(ts) = ts {
            self.slack(
                "chat.appendStream",
                json!({"channel":channel,"ts":ts,"chunks":chunks}),
            )
            .await?;
            ts
        } else {
            let result=self.slack("chat.startStream",json!({"channel":channel,"thread_ts":thread,
                "recipient_team_id":self.team,"recipient_user_id":user,"task_display_mode":"plan","chunks":chunks})).await?;
            result["ts"]
                .as_str()
                .context("missing stream timestamp")?
                .to_owned()
        };
        control::RUN.with(|r| {
            let mut state = r.stream.lock().unwrap();
            state.ts = Some(new_ts.clone());
            state.task = task + 1;
            state.title = title.to_owned();
        });
        self.db
            .put(&format!("turn-stream:{key}"), &json!(new_ts), 420)?;
        Ok(true)
    }

    pub async fn end_stream(&self, blocks: &Value) -> bool {
        let Ok(Some(params))=control::RUN.try_with(|r|{
            let state=r.stream.lock().unwrap();
            if state.task==0 || state.finished {return None}
            let chunk=task_chunk(state.task,&state.title, if self.cancelled() || state.failed {"error"} else {"complete"});
            Some(json!({"channel":r.channel,"ts":state.ts,"chunks":[chunk],"blocks":blocks,"session_status":"active"}))
        }) else {return false};
        if self.slack("chat.stopStream", params).await.is_err() {
            return false;
        }
        control::RUN.with(|r| r.stream.lock().unwrap().finished = true);
        true
    }
    pub async fn progress(&self, tool: &'static str, status: &str) {
        if control::actor().is_none() || self.cancelled() {
            return;
        }
        self.start_session().await;
        control::RUN.with(|r| {
            self.trace(&r.key, "running", Some(tool));
            let mut state = r.stream.lock().unwrap();
            if !tool.is_empty() && state.steps.last() != Some(&tool) && state.steps.len() < 8 {
                state.steps.push(tool);
            }
        });
        let title = cut(status.trim_end_matches('…'), 150);
        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            if self.cancelled() {
                return;
            }
            if self.task_update(&title).await.unwrap_or(false) || native() {
                return;
            }
            let _ = self.partial(status, true).await;
        })
        .await;
    }

    async fn partial(&self, text: &str, status: bool) -> Result<()> {
        if native() || self.cancelled() {
            return Ok(());
        }
        let (channel, thread) = control::RUN.with(|r| (r.channel.clone(), r.thread.clone()));
        let block = if status {
            context(text)
        } else {
            markdown(&format!("{} …", cut(text, 2800)))
        };
        let mut body = json!({"channel":channel,"text":cut(text,2800),"mrkdwn":false,"parse":"none","unfurl_links":false,"unfurl_media":false,"blocks":[block]});
        if let Some(ts) = control::stream_ts() {
            body["ts"] = json!(ts);
            self.slack("chat.update", body).await?;
        } else {
            body["thread_ts"] = json!(thread);
            let response = self.slack("chat.postMessage", body).await?;
            let ts = response["ts"]
                .as_str()
                .context("missing stream timestamp")?;
            control::RUN.with(|r| {
                r.stream.lock().unwrap().ts = Some(ts.into());
                let _ = self
                    .db
                    .put(&format!("turn-stream:{}", r.key), &json!(ts), 420);
            });
        }
        Ok(())
    }
    pub async fn sse(&self, req: reqwest::RequestBuilder) -> Result<Value> {
        let mut r = req.send().await?.error_for_status()?;
        let mut buf = vec![];
        let mut text = String::new();
        let mut last = std::time::Instant::now();
        let mut updates = true;
        let mut size = 0;
        while let Some(chunk) = r.chunk().await? {
            size += chunk.len();
            ensure!(size <= 4_000_000, "Oversized stream");
            buf.extend_from_slice(&chunk);
            let mut consumed = 0;
            while let Some(n) = buf[consumed..].iter().position(|&b| b == b'\n') {
                let line = &buf[consumed..consumed + n];
                consumed += n + 1;
                let Some(v) = event(line)? else { continue };
                match s(&v["type"]) {
                    "response.reasoning_summary_text.done"
                        if text.is_empty() && last.elapsed().as_millis() >= 1400 =>
                    {
                        if let Some(line) = public_summary(s(&v["text"])) {
                            self.progress("", &format!("Approach · {line}")).await;
                            last = std::time::Instant::now();
                        }
                    }
                    "response.output_text.delta" => {
                        text.push_str(s(&v["delta"]));
                        if updates
                            && text.len() >= 80
                            && text.len() < 3000
                            && last.elapsed().as_millis() >= 1400
                        {
                            updates = self.partial(&polish(&text), false).await.is_ok();
                            last = std::time::Instant::now();
                        }
                    }
                    "response.completed" | "response.incomplete" => {
                        return Ok(v["response"].clone());
                    }
                    "response.failed" | "error" => return Err(notice("Generation failed.")),
                    _ => (),
                }
            }
            buf.drain(..consumed);
        }
        Err(notice("The answer stream ended early. Please retry."))
    }
}
#[test]
fn parse_stream_events() {
    assert!(event(b"data: [DONE]\r").unwrap().is_none());
    assert!(event(b"event: example").unwrap().is_none());
    assert_eq!(
        event("data: {\"delta\":\"✨\"}".as_bytes())
            .unwrap()
            .unwrap()["delta"],
        "✨"
    );
}

#[test]
fn markdown_keeps_code_and_safe_links_and_falls_back_without_repeating_actions() {
    let raw = "**build**\n- _docs_ [Rust](https://www.rust-lang.org/)\n```rs\nlet x = a < b;\n```";
    assert_eq!(markdown(raw)["text"], raw);
    let long = markdown(&format!("```\n{}", "界".repeat(13000)));
    let body = s(&long["text"]);
    assert!(body.chars().count() <= 12000 && body.ends_with("```\n\n[Output truncated.]"));
    let params = json!({"ts":"1.0","blocks":[long,{"type":"actions","elements":[]} ]});
    let plain = plain_fallback(&params).unwrap();
    assert_eq!(plain["blocks"][0]["text"]["type"], "plain_text");
    assert_eq!(
        plain["blocks"].as_array().unwrap().last().unwrap()["type"],
        "actions"
    );
    assert!(plain_fallback(&plain).is_none());
}

#[tokio::test]
async fn one_message_shows_tool_progress_and_only_public_summary() -> Result<()> {
    let b = crate::tests::fixture();
    let run = control::Run {
        user: "UOWNER".into(),
        channel: "DTEST".into(),
        thread: "1.0".into(),
        key: "running:test".into(),
        stream: Default::default(),
    };
    b.db.put("running:test", &json!(true), DAY)?;
    control::RUN.scope(run,async{
        b.progress("Instabox","Starting Linux Medium…").await;
        b.progress("VM ready","Running the sandbox job…").await;
        b.progress("VM paused","Collecting output…").await;
        capture(&json!({"output":[{"type":"reasoning","encrypted_content":"opaque","summary":[{"type":"other","text":"private"},{"type":"summary_text","text":"The checks compare both versions against the same input."}]}]}));
        b.deliver("DTEST","1.0","**Done**",vec![],true).await?;
        let first=b.db.get("mock:chat.postMessage")?;
        assert!(s(&first["text"]).contains("Starting Linux Medium"));
        let last=b.db.get("mock:chat.update")?;
        assert_eq!(last["ts"],"999.1");
        let blocks=last["blocks"].to_string();
        assert!(blocks.contains("Instabox  →  VM ready  →  VM paused"));
        assert!(blocks.contains("The checks compare") && !blocks.contains("private")&&!blocks.contains("opaque"));
        Ok(())
    }).await
}

impl Bot {
    pub fn trace(&self, key: &str, state: &str, step: Option<&str>) {
        let k = format!("trace:{key}");
        let mut row = self.db.get(&k).unwrap_or_default();
        if row.is_null() {
            row = json!({"id":cut(key.rsplit(':').next().unwrap_or_default(),8),"started":now(),"steps":[]})
        }
        if let Some(tool) = step
            && !tool.is_empty()
            && let Some(steps) = row["steps"].as_array_mut()
            && steps.len() < 12
            && steps.last().is_none_or(|s| s["tool"] != tool)
        {
            steps.push(json!({"tool":tool,"at":now()}));
        }
        row["at"] = json!(now());
        if row["state"] != "failed" || state != "complete" {
            row["state"] = json!(state);
        }
        let _ = self
            .db
            .put(&k, &row, if state == "running" { 900 } else { 600 });
    }
    pub fn timeline(&self) -> Result<Vec<Value>> {
        let mut rows = self.db.list("trace:")?;
        rows.sort_by_key(|r| std::cmp::Reverse(r["at"].as_i64()));
        rows.truncate(20);
        Ok(rows)
    }
}

pub fn wants_urls(prompt: &str) -> bool {
    prompt
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphabetic())
        .any(|v| matches!(v, "link" | "links" | "url" | "urls" | "sources"))
}

pub fn visible_urls(text: &str) -> String {
    let mut result = String::new();
    let mut code = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            code = !code
        }
        if code {
            result.push_str(line);
            continue;
        }
        let mut rest = line;
        while let Some((left, right)) = rest.split_once("](") {
            let Some((label, caption)) = left.rsplit_once('[') else {
                break;
            };
            let Some((url, tail)) = right.split_once(')') else {
                break;
            };
            if !(url.starts_with("https://") || url.starts_with("http://"))
                || url.contains(char::is_whitespace)
            {
                break;
            }
            result.push_str(label);
            if !caption.is_empty() && caption != url {
                result.push_str(caption);
                result.push_str(" · ")
            }
            result.push_str(url);
            rest = tail;
        }
        result.push_str(rest)
    }
    result
}

// Preserve code and pasted URLs when adjusting Slack prose.
pub fn polish(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('—') {
        return text.into();
    }
    prose(text, |part| {
        part.replace(" — ", ", ")
            .replace("— ", ", ")
            .replace(" —", ", ")
            .replace('—', ", ")
    })
    .into()
}

fn prose(text: &str, mut edit: impl FnMut(&str) -> String) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let i = [rest.find('`'), rest.find("https://"), rest.find("http://")]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(rest.len());
        result.push_str(&edit(&rest[..i]));
        rest = &rest[i..];
        if rest.is_empty() {
            break;
        }
        let end = if rest.starts_with('`') {
            let n = rest.bytes().take_while(|b| *b == b'`').count();
            rest[n..].find(&rest[..n]).map_or(rest.len(), |j| j + 2 * n)
        } else {
            rest.find(char::is_whitespace).unwrap_or(rest.len())
        };
        result.push_str(&rest[..end]);
        rest = &rest[end..];
    }
    result
}

// Resolve references only against links built from Slack response timestamps.
// Number-only citations from older recaps move to a single compact source line.
pub fn slack_citations(text: &str, sources: &[String], raw: bool) -> String {
    if sources.is_empty() {
        return text.into();
    }
    let mut used = Vec::new();
    let mut footer = Vec::new();
    let mut body = prose(text, |mut rest| {
        let mut out = String::new();
        while let Some((head, tail)) = rest.split_once('[') {
            out.push_str(head);
            rest = tail;
            let Some((marker, after)) = tail.split_once(']') else {
                out.push('[');
                break;
            };
            let Ok(n) = marker.parse::<usize>() else {
                out.push('[');
                continue;
            };
            if after.starts_with('(') {
                out.push('[');
                continue;
            }
            rest = after;
            let link = n.checked_sub(1).and_then(|index| sources.get(index));
            let label = out
                .strip_suffix(']')
                .and_then(|v| v.rsplit_once('['))
                .filter(|(_, v)| {
                    !v.is_empty()
                        && !v.contains([']', '\n'])
                        && !v.to_lowercase().starts_with("source ")
                });
            let fresh = link.filter(|url| !used.contains(url) && !text.contains(*url));
            if let Some((prefix, label)) = label {
                if let Some(url) = fresh
                    && !raw
                {
                    used.push(url);
                    out.push_str(&format!("({url})"));
                    continue;
                }
                out = format!("{prefix}{label}");
            } else if out.ends_with(' ')
                && (rest.is_empty() || rest.starts_with([' ', '.', ',', '!', '?', ']', '[', '\n']))
            {
                out.pop();
            }
            if let Some(url) = fresh {
                used.push(url);
                footer.push(url);
            }
        }
        out.push_str(rest);
        out
    });
    if !footer.is_empty() {
        body = body.trim_end().to_owned();
        body.push_str("\n\n");
        if raw {
            body.push_str(
                &footer
                    .into_iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        } else if footer.len() == 1 {
            body.push_str(&format!("[view in Slack]({})", footer[0]))
        } else {
            body.push_str("Slack · ");
            body.push_str(
                &footer
                    .iter()
                    .enumerate()
                    .map(|(i, url)| format!("[{}]({url})", i + 1))
                    .collect::<Vec<_>>()
                    .join(" · "),
            );
        }
    }
    body
}

#[test]
fn slack_links_stay_readable_and_leave_code_alone() {
    assert_eq!(polish("yep—look — here `a—b`"), "yep, look, here `a—b`");
    let src = ["https://a".into(), "https://b".into()];
    assert_eq!(
        slack_citations("hit [88 tokens/s][2]. [first post][1]", &src, false),
        "hit [88 tokens/s](https://b). [first post](https://a)"
    );
    assert_eq!(
        slack_citations("yep [2][1]. again [1] [9].", &src, false),
        "yep. again.\n\nSlack · [1](https://b) · [2](https://a)"
    );
    assert_eq!(
        slack_citations("see [Friday][1] and `arr[2]`", &src, true),
        "see Friday and `arr[2]`\n\nhttps://a"
    );
    assert_eq!(
        prose("hi—there `a—b` https://a/— \n```\na—b\n```", |x| x
            .replace('—', ", ")),
        "hi, there `a—b` https://a/— \n```\na—b\n```"
    );
}
