mod accounts;
mod adaptive;
mod admin;
mod agent;
mod artifacts;
mod bot;
mod browser;
mod budget;
mod calls;
mod canvas;
mod community;
mod connectors;
mod consent;
mod control;
mod economy;
mod emoji;
mod gh_tasks;
mod github;
mod home;
mod identity;
mod intelligence;
mod jobs;
mod observations;
mod programs;
mod projects;
mod reflection;
mod relay;
mod reminders;
mod repository;
mod research;
mod runtime;
mod schedule;
mod semantic;
mod store;
mod stream;
#[cfg(test)]
mod tests;
mod thread;
mod tools;
mod workspace;

use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    collections::HashMap,
    env,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use store::{DAY, Store};
use tokio::sync::Semaphore;

struct Bot {
    db: Store,
    http: reqwest::Client,
    token: String,
    secret: String,
    team: String,
    workspace: String,
    id: String,
    owner: String,
    pending: std::sync::Mutex<HashMap<String, consent::Pending>>,
    flights: economy::Flights,
    slots: Semaphore,
    work_changed: tokio::sync::Notify,
    schedule_changed: tokio::sync::Notify,
    reminders_changed: tokio::sync::Notify,
}

fn var(key: &str) -> String {
    env::var(key).unwrap_or_default().trim().to_owned()
}
fn required(key: &str) -> Result<String> {
    let value = var(key);
    ensure!(!value.is_empty(), "Missing {key}");
    Ok(value)
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn cut(v: &str, n: usize) -> String {
    v.chars().take(n).collect()
}
fn id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn verified(secret: &str, headers: &HeaderMap, bytes: &[u8]) -> Option<()> {
    let timestamp = headers.get("x-slack-request-timestamp")?.to_str().ok()?;
    if now().abs_diff(timestamp.parse().ok()?) > 300 {
        return None;
    }
    let signature = headers
        .get("x-slack-signature")?
        .to_str()
        .ok()?
        .strip_prefix("v0=")?;
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).ok()?;
    mac.update(format!("v0:{timestamp}:").as_bytes());
    mac.update(bytes);
    mac.verify_slice(&hex::decode(signature).ok()?).ok()
}

// Use Slack's signed envelope and actor fields exclusively. A forwarded message,
// quoted name or mention never substitutes for the authenticated sender.
fn local_actor(body: &Value, team: &str) -> bool {
    let event = &body["event"];
    let envelope = if body["type"] == "block_actions" {
        &body["team"]["id"]
    } else {
        &body["team_id"]
    };
    envelope == team
        && body["is_ext_shared_channel"] != true
        && [
            &body["team_id"],
            &body["team"]["id"],
            &body["user"]["team_id"],
            &event["team"],
            &event["user_team"],
            &event["source_team"],
        ]
        .iter()
        .all(|v| v.is_null() || s(v) == team)
        && event["bot_id"].is_null()
        && event["bot_profile"].is_null()
        && event["app_id"].is_null()
        && body["user"]["is_bot"] != true
}

async fn events(
    State(bot): State<Arc<Bot>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> (StatusCode, String) {
    let status = |code| (code, String::new());
    if verified(&bot.secret, &headers, &bytes).is_none() {
        return status(StatusCode::UNAUTHORIZED);
    }
    let payload = if bytes.first() == Some(&b'{') {
        serde_json::from_slice::<Value>(&bytes).ok()
    } else {
        let Ok(form) = serde_urlencoded::from_bytes::<HashMap<String, String>>(&bytes) else {
            return status(StatusCode::BAD_REQUEST);
        };
        if form.get("command").is_some_and(|v| v == "/breezy")
            && form.get("team_id") == Some(&bot.team)
        {
            if form.get("text").is_some_and(|v| v.trim() == "admin") {
                let user = form.get("user_id").map(String::as_str).unwrap_or_default();
                let signature = headers
                    .get("x-slack-signature")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default();
                return (
                    StatusCode::OK,
                    bot.web_code(user, signature).unwrap_or_else(|_| {
                        "Only the configured owner can request a fresh sign-in code.".into()
                    }),
                );
            }
            return (
                StatusCode::OK,
                bot.help(form.get("user_id") == Some(&bot.owner)),
            );
        }
        form.get("payload")
            .and_then(|p| serde_json::from_str(p).ok())
    };
    let Some(body) = payload else {
        return status(StatusCode::BAD_REQUEST);
    };
    if body["type"] == "url_verification" {
        return (StatusCode::OK, s(&body["challenge"]).into());
    }
    if !local_actor(&body, &bot.team) {
        // Slack also delivers our own messages. Acknowledge bot traffic without dispatching it.
        if body["type"] == "event_callback"
            && body["team_id"] == bot.team
            && (!body["event"]["bot_id"].is_null() || !body["event"]["bot_profile"].is_null())
        {
            return status(StatusCode::OK);
        }
        return status(StatusCode::FORBIDDEN);
    }
    // Skip background traffic before allocating a task or writing a retry receipt.
    let e = &body["event"];
    let channel = s(&e["channel"]);
    if e["type"] == "message" && !channel.starts_with('D') {
        let text = s(&e["text"]);
        let thread = s(&e["thread_ts"]);
        let called = consent::called(text);
        let share =
            e["subtype"] == "file_share" && e["files"][0]["id"].is_string() && !text.is_empty();
        if (!e["subtype"].is_null() && !share)
            || community::addressed(text, &bot.id)
            || (thread.is_empty()
                && !called
                && !text.contains(":ultrafastparrot:")
                && !text.contains("super sus"))
        {
            return status(StatusCode::OK);
        }
        if !thread.is_empty() && !called && !matches!(bot::route(text).0, "!cancel") {
            match bot.db.get(&format!("watch:{channel}:{thread}")) {
                Ok(w) if w["active"] != true => {
                    if !bot
                        .flights
                        .lock()
                        .unwrap()
                        .get(&format!("turn:{channel}:{thread}"))
                        .is_some_and(|v| v.strong_count() > 0)
                    {
                        return status(StatusCode::OK);
                    }
                }
                Err(_) => return status(StatusCode::SERVICE_UNAVAILABLE),
                _ => (),
            }
        }
    }
    if !s(&body["event_id"]).is_empty() {
        match bot
            .db
            .count(&format!("event:{}", s(&body["event_id"])), 3600)
        {
            Ok(1) => (),
            Ok(_) => return status(StatusCode::OK),
            Err(_) => return status(StatusCode::SERVICE_UNAVAILABLE),
        }
    }
    tokio::spawn(async move {
        if bot.handle(&body).await.is_err() {
            eprintln!("Slack event failed (payload withheld)")
        }
    });
    status(StatusCode::OK)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    if env::args().nth(1).as_deref() == Some("--check-runtime") {
        ensure!(
            rusqlite::version_number() >= 3_038_000,
            "SQLite 3.38 or later required"
        );
        let db = Store::open(":memory:")?;
        db.next_reminder()?;
        db.take("check")?;
        schedule::parse("!daily", "Asia/Dubai 09:00 test")?;
        return Ok(());
    }
    dotenvy::dotenv().ok();
    let path = var("BREEZY_DB");
    if path.is_empty() {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(".breezy")?;
    }
    let mut bot = Bot {
        db: Store::open(if path.is_empty() {
            ".breezy/state.db"
        } else {
            &path
        })?,
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(80))
            .pool_max_idle_per_host(1)
            .pool_idle_timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("Breezy/0.2")
            .build()?,
        token: required("SLACK_BOT_TOKEN")?,
        secret: required("SLACK_SIGNING_SECRET")?,
        owner: required("SLACK_OWNER_ID")?,
        team: required("SLACK_TEAM_ID")?,
        workspace: String::new(),
        id: String::new(),
        pending: Default::default(),
        flights: Default::default(),
        slots: Semaphore::new(4),
        work_changed: Default::default(),
        schedule_changed: Default::default(),
        reminders_changed: Default::default(),
    };
    let auth = bot
        .slack("auth.test", json!({}))
        .await
        .context("Slack auth.test failed")?;
    ensure!(
        auth["team_id"] == bot.team,
        "SLACK_TEAM_ID does not match bot installation"
    );
    bot.workspace = format!("{}/", s(&auth["url"]).trim_end_matches('/'));
    bot.id = s(&auth["user_id"]).to_owned();
    ensure!(
        !bot.id.is_empty() && bot.owner != bot.id && bot.owner.starts_with(['U', 'W']),
        "Invalid Slack identity"
    );
    bot.suspend_jobs()?;
    let bot = Arc::new(bot);
    tokio::spawn(bot.clone().worker());
    let app = Router::new()
        .merge(admin::routes())
        .route("/healthz", get(|| async { "ok" }))
        .route("/slack/events", post(events))
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .with_state(bot.clone());
    let port = env::var("PORT")
        .unwrap_or_else(|_| "3000".into())
        .parse::<u16>()?;
    let bind = env::var("BREEZY_BIND")
        .unwrap_or_else(|_| "127.0.0.1".into())
        .parse::<std::net::IpAddr>()?;
    let listener = tokio::net::TcpListener::bind((bind, port)).await?;
    println!("Breezy listening on {}", listener.local_addr()?);
    tokio::spawn(bot.clone().deliver_reminders());
    tokio::spawn(async move {
        loop {
            if bot.tick().await.is_err() {
                eprintln!("Scheduler tick failed")
            }
            if bot.db.live_count("input:observer:").unwrap_or(0) > 0 {
                let worker = bot.clone();
                tokio::spawn(async move {
                    if worker.reflect_pending().await.is_err() {
                        worker.metric("observer_skipped")
                    }
                });
            }
            let seconds = bot.scheduler_delay().unwrap_or(30);
            let _ = tokio::time::timeout(
                Duration::from_secs(seconds),
                bot.schedule_changed.notified(),
            )
            .await;
        }
    });
    axum::serve(listener, app).await?;
    Ok(())
}
