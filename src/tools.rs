use crate::*;
use std::fmt;

#[derive(Debug)]
pub struct Notice(pub String);
impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Notice {}
pub fn notice(msg: &str) -> anyhow::Error {
    Notice(msg.into()).into()
}
pub fn explain(e: &anyhow::Error) -> String {
    e.downcast_ref::<Notice>()
        .map(ToString::to_string)
        .unwrap_or_else(|| "Request failed. Check the integration settings or try again.".into())
}

pub async fn request(
    builder: reqwest::RequestBuilder,
    service: &str,
    limit: usize,
) -> Result<Value> {
    response_json(builder.send().await?, service, limit).await
}
pub(crate) async fn response_json(
    response: reqwest::Response,
    service: &str,
    limit: usize,
) -> Result<Value> {
    Ok(serde_json::from_slice(
        &response_bytes(response, service, limit).await?,
    )?)
}

pub(crate) async fn response_bytes(
    mut response: reqwest::Response,
    service: &str,
    limit: usize,
) -> Result<Vec<u8>> {
    if !response.status().is_success() {
        return Err(notice(&format!(
            "{service} returned HTTP {}. Check access and quota.",
            response.status().as_u16()
        )));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if buf.len() + chunk.len() > limit {
            return Err(notice("Response too large. Narrow your request."));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Work {
    Chat,
    Quick,
    Search,
    Code,
    Deep,
    Brief,
}

impl Work {
    pub fn label(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Chat => "standard",
            Self::Search => "web",
            Self::Code => "code",
            Self::Deep => "deep",
            Self::Brief => "brief",
        }
    }
}
pub fn model() -> String {
    let configured = var("OPENAI_MODEL");
    if configured.is_empty() {
        "gpt-6.2-sol".into()
    } else {
        configured
    }
}

pub fn ai_params(model: &str, input: Value, instructions: &str, work: Work) -> Value {
    let budget = match work {
        Work::Quick => 400,
        Work::Chat => 768,
        Work::Search => 1100,
        Work::Brief => 720,
        Work::Code => 2400,
        Work::Deep => 3200,
    };
    let instructions = if instructions.starts_with("You're Breezy,") {
        instructions.to_owned()
    } else {
        format!("English prose only. {instructions}")
    };
    let mut params = json!({"model":model,"store":false,"input":input,"instructions":instructions,
                           "max_output_tokens":budget});
    if model.starts_with("gpt-6") {
        params["prompt_cache_key"] = json!(format!(
            "breezy-{}",
            &intelligence::fingerprint(&[model, &instructions])[..16]
        ));
        let effort = if matches!(work, Work::Code | Work::Deep) {
            "medium"
        } else {
            "low"
        };
        params["reasoning"] = json!({"effort":effort});
        if work == Work::Deep && instructions.starts_with("You're Breezy,") {
            params["reasoning"]["summary"] = json!("auto");
        }
        params["text"] = json!({"verbosity":"low"});
    }
    if work == Work::Search {
        params["tools"] = json!([{"type":"web_search","search_context_size":"low"}]);
        params["tool_choice"] = json!("required");
        params["max_tool_calls"] = json!(2);
    }
    params
}

impl Bot {
    pub async fn slack(&self, method: &str, params: Value) -> Result<Value> {
        // A history burst must not keep retrying a throttled method across
        // concurrent runs. Other endpoints (especially stop/update) stay live.
        let cooldown = method
            .starts_with("conversations.")
            .then(|| format!("input:cooldown:{method}"));
        let limited = || notice("Slack is rate limiting this lookup. Try again shortly.");
        if let Some(key) = &cooldown
            && self.db.get(key)? == true
        {
            return Err(limited());
        }
        #[cfg(test)]
        if self.token == "fake" {
            self.db.put(&format!("mock:{method}"), &params, DAY)?;
            if let Some(cursor) = params["cursor"].as_str() {
                return self.db.get(&format!("fixture:{method}:{cursor}"));
            }
            if method == "users.info" {
                let fixture = self
                    .db
                    .get(&format!("fixture:{method}:{}", s(&params["user"])))?;
                if !fixture.is_null() {
                    return Ok(fixture);
                }
            }
            let response = self.db.get(&format!("fixture:{method}"))?;
            if !response.is_null() {
                return Ok(response);
            }
            if method == "chat.startStream" {
                return Err(notice("fixture only supports standard messages"));
            }
            return Ok(json!({"ok":true,"ts":"999.1"}));
        }
        let url = format!("https://slack.com/api/{method}");
        let req = self.http.post(&url).bearer_auth(&self.token);
        let req = if matches!(
            method,
            "files.info"
                | "files.list"
                | "users.info"
                | "pins.list"
                | "reactions.get"
                | "conversations.info"
                | "conversations.members"
                | "conversations.history"
                | "conversations.replies"
                | "users.conversations"
        ) {
            self.http.get(&url).bearer_auth(&self.token).query(&params)
        } else if method == "files.getUploadURLExternal" {
            req.header("Content-Type", "application/x-www-form-urlencoded")
                .body(serde_urlencoded::to_string(&params)?)
        } else {
            req.json(&params)
        };
        let res = req.send().await?;
        if res.status().as_u16() == 429
            && let Some(key) = &cooldown
        {
            let seconds = res
                .headers()
                .get("retry-after")
                .and_then(|h| h.to_str().ok()?.parse::<i64>().ok())
                .unwrap_or(60)
                .clamp(1, 3600);
            self.db.put(key, &json!(true), seconds)?;
            return Err(limited());
        }
        if let Some(raw) = res
            .headers()
            .get("x-oauth-scopes")
            .and_then(|v| v.to_str().ok())
        {
            let flags = [
                "users:read",
                "search:read.users",
                "search:read.public",
                "files:write",
                "reactions:write",
                "users:read.email",
                "chat:write.customize",
                "pins:read",
                "bookmarks:read",
            ]
            .map(|name| raw.split(',').any(|s| s.trim() == name));
            let key = "directory:grants";
            if self.db.get(key).unwrap_or_default() != json!(flags) {
                let _ = self.db.put(key, &json!(flags), DAY);
                let _ = self.db.take("directory:unavailable");
            }
        }
        let mut response = response_json(res, "Slack", 2_000_000).await?;
        if matches!(
            method,
            "chat.postMessage" | "chat.update" | "chat.stopStream"
        ) && matches!(
            s(&response["error"]),
            "invalid_blocks" | "invalid_blocks_format" | "msg_too_long"
        ) && let Some(fallback) = stream::plain_fallback(&params)
        {
            self.metric("format_fallback");
            response = request(
                self.http
                    .post(&url)
                    .bearer_auth(&self.token)
                    .json(&fallback),
                "Slack",
                2_000_000,
            )
            .await?;
        }
        if matches!(
            (method, s(&response["error"])),
            ("reactions.add", "already_reacted") | ("reactions.remove", "no_reaction")
        ) {
            return Ok(json!({"ok":true}));
        }
        if response["ok"] != true {
            eprintln!("Slack {method} failed: {}", s(&response["error"]));
            return Err(notice(
                "Slack declined this action. Check the app scopes and channel membership.",
            ));
        }
        Ok(response)
    }

    pub fn usage_today(&self) -> Result<Value> {
        Ok(self.db.get(&format!("usage:{}", now() / DAY))?)
    }

    pub fn record_usage(&self, result: &Value, elapsed: u64) -> Result<()> {
        let key = format!("usage:{}", now() / DAY);
        let mut totals = self.db.get(&key)?;
        let usage = &result["usage"];
        for (k, v) in [
            ("requests", 1),
            ("input", usage["input_tokens"].as_u64().unwrap_or_default()),
            (
                "cached",
                usage["input_tokens_details"]["cached_tokens"]
                    .as_u64()
                    .unwrap_or_default(),
            ),
            (
                "output",
                usage["output_tokens"].as_u64().unwrap_or_default(),
            ),
            ("ms", elapsed),
        ] {
            totals[k] = json!(totals[k].as_u64().unwrap_or_default() + v);
        }
        self.db.put(&key, &totals, 7 * DAY)
    }

    pub async fn ai(&self, input: Value, instructions: &str, work: Work) -> Result<String> {
        let economy = work == Work::Chat && self.pace()?.1;
        let model = if work == Work::Quick || economy {
            "gpt-6.1-terra".into()
        } else {
            model()
        };
        let mut params = ai_params(&model, input, instructions, work);
        self.tune_request(&mut params, work)?;
        if control::actor().is_some()
            && matches!(work, Work::Deep | Work::Chat)
            && instructions.starts_with("You're Breezy,")
        {
            params["stream"] = json!(true);
        }
        let result = self.call_provider(&params, work.label()).await?;
        self.metric(match work {
            Work::Quick => "quick",
            Work::Deep | Work::Code => "deep",
            Work::Search => "web",
            _ => "standard",
        });
        if work == Work::Search
            && !result["output"].as_array().is_some_and(|rows| {
                rows.iter().any(|v| {
                    v["content"].as_array().is_some_and(|parts| {
                        parts.iter().any(|part| {
                            part["annotations"].as_array().is_some_and(|a| {
                                a.iter().any(|v| s(&v["url"]).starts_with("https://"))
                            })
                        })
                    })
                })
            })
        {
            return Err(notice(
                "The search returned no verifiable source links. Try a narrower query.",
            ));
        }
        if params["reasoning"]["summary"] == "auto" {
            stream::capture(&result);
        }
        response_text(&result)
    }
}

pub fn response_text(v: &Value) -> Result<String> {
    let mut text = String::new();
    let mut links = Vec::new();
    for part in v["output"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|o| o["content"].as_array().into_iter().flatten())
    {
        if part["type"] != "output_text" {
            continue;
        }
        text.push_str(s(&part["text"]));
        for a in part["annotations"].as_array().into_iter().flatten() {
            let url = s(&a["url"]);
            if url.starts_with("https://") && !links.contains(&url) && links.len() < 5 {
                links.push(url)
            }
        }
    }
    if v["status"] == "incomplete"
        && v["incomplete_details"]["reason"] == "max_output_tokens"
        && !text.trim().is_empty()
    {
        text.push_str("\n\n[Output limit reached. Ask for the next part.]");
    } else if text.trim().is_empty() || v["status"] != "completed" {
        return Err(notice(
            "OpenAI couldn't complete this request. Try a shorter prompt.",
        ));
    }
    if !links.is_empty() {
        text.push_str("\n\nSources\n");
        text.push_str(&links.join("\n"))
    }
    Ok(text)
}

// Both owner commands and GitHub checks share one VM. Never allocate a fallback.
static VM: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn wake_action(machine: &Value, id: &str) -> Result<Option<&'static str>> {
    if machine["id"] != id
        || machine["template"]["id"] != "agent-browser"
        || machine["spec"]["vcpus"] != 4
        || machine["spec"]["memMiB"] != 8192
    {
        return Err(notice(
            "Expected the configured Linux Medium VM (4 vCPUs, 8 GiB).",
        ));
    }
    match s(&machine["state"]) {
        "running" => Ok(None),
        "paused" | "suspended" => Ok(Some("resume")),
        "stopped" => Ok(Some("start")),
        _ => Err(notice(
            "The Instabox VM isn't ready. Check its state and retry.",
        )),
    }
}

pub fn sandbox_command(key: &str, id: &str, op: &str, args: &[&str]) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("instabox");
    cmd.env_clear()
        .env(
            "HOME",
            std::env::current_dir().unwrap_or_default().join(".breezy"),
        )
        .env("PATH", var("PATH"))
        .env("INSTABOX_API_KEY", key)
        .env("INSTABOX_NO_UPDATE_CHECK", "1")
        .args([op, id, "--json"])
        .args(args)
        .kill_on_drop(true);
    cmd
}

async fn instabox(key: &str, id: &str, op: &str, args: &[&str]) -> Result<(Value, bool)> {
    let output = tokio::time::timeout(
        Duration::from_secs(if op == "exec" { 120 } else { 75 }),
        sandbox_command(key, id, op, args).output(),
    )
    .await
    .map_err(|_| notice("Instabox timed out. Check the VM state."))?
    .map_err(|_| notice("Couldn't start the Instabox CLI."))?;
    let data: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| notice("Instabox failed. Check the workspace key and VM ID."))?;
    if !data["error"].is_null() || (!output.status.success() && op != "exec") {
        return Err(notice(&format!(
            "Instabox {op} failed. Check VM access, state and cooldown."
        )));
    }
    Ok((data, output.status.success()))
}

pub fn thread_dir(channel: &str, thread: &str) -> String {
    use sha2::Digest;
    format!(
        "breezy/{}",
        hex::encode(Sha256::digest(format!("{channel}/{thread}")))
    )
}

impl Bot {
    pub fn vm_status(&self) -> Result<String> {
        let used = self
            .db
            .get(&format!("vm-time:{}", now() / DAY))?
            .as_i64()
            .unwrap_or_default();
        let jobs = self.db.list("vm-job:")?;
        Ok(format!(
            "VM · {used}/1800 execution seconds reserved or used today UTC · {}",
            jobs.first()
                .map(|job| format!("{} since {}", s(&job["id"]), job["start"]))
                .unwrap_or_else(|| "idle".into())
        ))
    }

    pub async fn sandbox(&self, command: &str) -> Result<(bool, String)> {
        self.run_sandbox(command, false).await
    }

    pub(crate) async fn repository_report(&self, command: &str) -> Result<Value> {
        ensure!(
            control::actor().as_ref() == Some(&self.owner),
            "owner required"
        );
        self.permitted("code")?;
        let (ok, stdout) = self.run_sandbox(command, true).await?;
        ensure!(ok && stdout.len() <= 24000, "repository reader failed");
        Ok(serde_json::from_str(&stdout)?)
    }

    async fn run_sandbox(&self, command: &str, report: bool) -> Result<(bool, String)> {
        if command.trim().is_empty() || command.len() > 96000 {
            return Err(notice("Choose a shorter, non-empty command."));
        }
        let key = required("INSTABOX_API_KEY")
            .map_err(|_| notice("Configure the Instabox key first."))?;
        let id = var("INSTABOX_MACHINE_ID");
        if !id
            .strip_prefix("m_")
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return Err(notice(
                "Set INSTABOX_MACHINE_ID to your existing Linux Medium VM ID.",
            ));
        }
        let _guard = VM
            .try_lock()
            .map_err(|_| notice("The VM is busy. Retry when the current job finishes."))?;
        let meter = format!("vm-time:{}", now() / DAY);
        if self.db.get(&meter)?.as_i64().unwrap_or_default() > 1710 || self.cancelled() {
            return Err(notice("VM allowance exhausted or stopped."));
        }
        let job = cut(&crate::id(), 12);
        let (machine, _) = instabox(&key, &id, "get", &[]).await?;
        let wake = wake_action(&machine, &id)?;
        self.db.put("machine", &machine_info(&machine), DAY)?;
        if let Some(op) = wake {
            cooldown(&machine)?;
            if self.cancelled() {
                return Err(notice("Stopped."));
            }
            self.progress(
                "Instabox",
                if op == "start" {
                    "Starting Linux Medium…"
                } else {
                    "Resuming Linux Medium…"
                },
            )
            .await;
            let (ready, _) = instabox(&key, &id, op, &["--no-vault"]).await?;
            let _ = self.db.put("machine", &machine_info(&ready), DAY);
            if wake_action(&ready, &id)?.is_some() {
                return Err(notice("The VM didn't start."));
            }
        }
        self.progress(
            if wake.is_some() {
                "VM ready"
            } else {
                "VM already running"
            },
            "Running the sandbox job…",
        )
        .await;
        let execution=async{
        if self.cancelled(){return Err(notice("Stopped."));}
        let job_key=format!("vm-job:{job}");
        self.db.put(&job_key,&json!({"id":job,"start":now()}),180)?;
        ensure!(self.db.charge(&meter,90,1800)?,"VM budget exceeded");
        let start=std::time::Instant::now();
        let limit=if report {24000} else {8000};
        let script=format!(r#"set -eu
work=$(mktemp -d)
trap 'rm -rf -- "$work" /tmp/breezy-{job}.stop' EXIT
cat > "$work/job" <<'BREEZY_{job}'
{command}
BREEZY_{job}
setsid timeout -k 2 80 bash "$work/job" > "$work/out" 2>&1 &
pid=$!
while kill -0 "$pid" 2>/dev/null; do
  if test -f /tmp/breezy-{job}.stop; then kill -TERM -- "-$pid" || true; sleep 1; kill -KILL -- "-$pid" 2>/dev/null || true; echo Cancelled; exit 130; fi
  sleep 0.3
done
rc=0
wait "$pid" || rc=$?
tail -c {limit} "$work/out"
exit $rc"#);
        let args=["--timeout","90","--","bash","-lc",script.as_str()];
        let task=instabox(&key,&id,"exec",&args);
        tokio::pin!(task);
        let result=tokio::select!{
            v=&mut task=>v,
            _=async{loop{
                tokio::time::sleep(Duration::from_millis(500)).await;
                if self.cancelled() || self.db.get(&format!("vm-stop:{job}")).unwrap_or_default()==true{break;}
            }}=>{
                let _=instabox(&key,&id,"exec",&["--timeout","5","--","touch",&format!("/tmp/breezy-{job}.stop")]).await;
                task.await
            }
        };
        self.db.take(&job_key)?;
        if result.is_ok(){self.db.charge(&meter,(start.elapsed().as_secs() as i64+1).min(90)-90,1800)?;}
        result
    }.await;
        if wake.is_some() {
            self.progress("Instabox exec", "Pausing the VM…").await;
            let paused = instabox(&key, &id, "pause", &[]).await;
            if !matches!(paused,Ok((ref v,_)) if v["id"]==id && matches!(s(&v["state"]),"paused"|"suspended"|"stopped"))
            {
                return Err(notice(
                    "Couldn't confirm the VM paused. Check Instabox before retrying.",
                ));
            }
            if let Ok((v, _)) = &paused {
                let _ = self.db.put("machine", &machine_info(v), DAY);
            }
            self.progress("VM paused", "Collecting output…").await;
        }
        let (result, success) = execution?;
        if report {
            ensure!(
                success
                    && result["exitCode"] == 0
                    && result["timedOut"] != true
                    && result["truncated"] != true,
                "incomplete repository report"
            );
            return Ok((true, s(&result["stdout"]).into()));
        }
        sandbox_result(&result, success, wake.is_some())
    }
}

pub fn sandbox_result(result: &Value, success: bool, paused: bool) -> Result<(bool, String)> {
    let code = result["exitCode"].as_i64().context("no exit code")?;
    let log = format!("{}\n{}", s(&result["stdout"]), s(&result["stderr"]));
    let tail: String = log
        .chars()
        .skip(log.chars().count().saturating_sub(2200))
        .collect();
    Ok((
        success && code == 0 && result["timedOut"] != true,
        format!(
            "Instabox · exit {code} · {}\n{}",
            if paused {
                "VM paused"
            } else {
                "VM already running"
            },
            tail.trim()
        ),
    ))
}

impl Bot {
    pub async fn render(&self, user: &str, prompt: &str) -> Result<Vec<u8>> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use sha2::Digest;
        if prompt.is_empty() || prompt.len() > 2000 {
            return Err(notice("Describe the image in up to 2000 bytes."));
        }
        let request_body = json!({"model":budget::IMAGE_MODEL,"prompt":prompt,"n":1,
            "user":hex::encode(Sha256::digest(user.as_bytes())),
            "quality":"medium","complexity":"medium","size":"1024x1024","output_format":"png"});
        self.progress("Image generation", "Rendering the image…")
            .await;
        let result = self.call_provider(&request_body, "image").await?;
        let image = result["data"][0]["b64_json"]
            .as_str()
            .ok_or_else(|| notice("No image was returned."))?;
        let bytes = STANDARD.decode(image)?;
        ensure!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG");
        Ok(bytes)
    }

    pub async fn upload_image(&self, channel: &str, thread: &str, bytes: Vec<u8>) -> Result<()> {
        self.upload(channel, thread, "breezy.png", bytes).await
    }

    pub async fn upload(
        &self,
        channel: &str,
        thread: &str,
        name: &str,
        bytes: Vec<u8>,
    ) -> Result<()> {
        self.upload_with_caption(channel, thread, name, bytes, "")
            .await
    }

    pub async fn upload_with_caption(
        &self,
        channel: &str,
        thread: &str,
        name: &str,
        bytes: Vec<u8>,
        caption: &str,
    ) -> Result<()> {
        if self.cancelled() {
            return Err(notice("Stopped."));
        }
        let upload = self
            .slack(
                "files.getUploadURLExternal",
                json!({"filename":name,"length":bytes.len()}),
            )
            .await?;
        if !cfg!(test) || self.token != "fake" {
            let url = reqwest::Url::parse(s(&upload["upload_url"]))?;
            ensure!(
                url.scheme() == "https" && url.host_str() == Some("files.slack.com"),
                "unexpected upload URL"
            );
            self.http
                .post(url)
                .header("Content-Type", "application/octet-stream")
                .body(bytes)
                .send()
                .await?
                .error_for_status()?;
        }
        if self.cancelled() {
            return Err(notice("Stopped."));
        }
        let mut params =
            json!({"files":[{"id":upload["file_id"],"title":name}],"channel_id":channel});
        if !thread.is_empty() {
            params["thread_ts"] = json!(thread)
        }
        if !caption.is_empty() {
            params["initial_comment"] = json!(caption)
        }
        self.slack("files.completeUploadExternal", params).await?;
        Ok(())
    }
}

fn cooldown(machine: &Value) -> Result<()> {
    if let Some(value) = machine["cooldownUntil"].as_str()
        && value.parse::<jiff::Timestamp>()?.as_second() > now()
    {
        return Err(notice(&format!(
            "Instabox is cooling down until {value}. Your files are still on the VM."
        )));
    }
    Ok(())
}
fn machine_info(m: &Value) -> Value {
    json!({"state":m["state"],"at":now(),"free":m["free"],"idle":m["autoSuspendAfterSeconds"],"maximum":m["maxRunMinutes"],"since":m["runStartedAt"],"cooldown":m["cooldownUntil"]})
}
impl Bot {
    pub async fn vm_control(&self, op: &str) -> Result<()> {
        let _guard = VM.try_lock().map_err(|_| notice("The VM is busy."))?;
        let key = required("INSTABOX_API_KEY")?;
        let id = required("INSTABOX_MACHINE_ID")?;
        ensure!(
            id.starts_with("m_") && id[2..].bytes().all(|b| b.is_ascii_alphanumeric()),
            "machine"
        );
        let (mut m, _) = instabox(&key, &id, "get", &[]).await?;
        let wake = wake_action(&m, &id)?;
        self.db.put("machine", &machine_info(&m), DAY)?;
        match op {
            "vm_state" => return Ok(()),
            "vm_wake" => {
                ensure!(!self.stopped()?, "paused");
                cooldown(&m)?;
                if let Some(action) = wake {
                    (m, _) = instabox(&key, &id, action, &["--no-vault"]).await?;
                    ensure!(wake_action(&m, &id)?.is_none(), "wake failed");
                }
            }
            "vm_pause" => {
                if wake.is_none() {
                    (m, _) = instabox(&key, &id, "pause", &[]).await?;
                    ensure!(wake_action(&m, &id)?.is_some(), "pause failed");
                }
            }
            _ => anyhow::bail!("invalid VM action"),
        }
        self.audit(&self.owner, op);
        self.db.put("machine", &machine_info(&m), DAY)
    }
}

pub fn checkpoint(channel: &str, thread: &str, name: &str, restore: bool) -> Result<String> {
    if !(1..=32).contains(&name.len())
        || !name.bytes().all(|v| v.is_ascii_alphanumeric() || v == b'-')
    {
        return Err(notice(
            "Use a checkpoint name with letters, digits or hyphens.",
        ));
    }
    let dir = thread_dir(channel, thread);
    let action = if restore {
        r#"
test -d "$snap" && test ! -L "$snap" || { echo "Unknown checkpoint"; exit 1; }
cp -a -- "$snap" "$stage/files"
if test -d "$dir"; then mv -- "$dir" "$stage/previous"; fi
if ! mv -- "$stage/files" "$dir"; then
  if test -d "$stage/previous"; then mv -- "$stage/previous" "$dir"; fi
  exit 1
fi
echo "Restored. Previous files, if any, retained at $stage/previous"
"#
    } else {
        r#"
test -d "$dir" || { echo "Run a command in this thread first"; exit 1; }
test ! -e "$snap" && test ! -L "$snap" || { echo "Name already used"; exit 1; }
test "$(du -sk "$dir" | cut -f1)" -le 102400 || { echo "Workspace exceeds 100 MiB"; exit 1; }
test "$(find "$store" -mindepth 1 -maxdepth 1 -name 'save-*' | wc -l)" -lt 3 || { echo "Three checkpoints already saved"; exit 1; }
cp -a -- "$dir" "$stage/files"
mv -- "$stage/files" "$snap"
rmdir "$stage"
echo "Checkpoint saved at $snap"
"#
    };
    Ok(format!(
        r#"set -eu
umask 077
dir="$HOME/{dir}"
store="$dir-snapshots"
snap="$store/save-{name}"
test ! -L "$dir" && test ! -L "$store" || exit 1
mkdir -p "$store"
stage=$(mktemp -d "$store/restore.XXXXXXXX")
{action}"#
    ))
}
