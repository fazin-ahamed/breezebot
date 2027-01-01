use super::*;
use axum::response::IntoResponse;
use std::sync::Mutex;

pub(crate) fn fixture() -> Arc<Bot> {
    let b = Arc::new(Bot {
        db: Store::open(":memory:").unwrap(),
        http: reqwest::Client::builder()
            .user_agent("Breezy/0.2")
            .build()
            .unwrap(),
        token: "fake".into(),
        secret: "test-secret".into(),
        team: "T12345".into(),
        workspace: "https://example.slack.com/".into(),
        id: "UBOT123".into(),
        owner: "UOWNER".into(),
        pending: Default::default(),
        flights: Default::default(),
        slots: Semaphore::new(4),
        work_changed: Default::default(),
        schedule_changed: Default::default(),
        reminders_changed: Default::default(),
    });
    // Most tests use returning members. New members have no permission row.
    for user in [
        "UA", "UB", "UC", "UOWNER", "UOTHER", "UDMO", "UTHIRD", "UMUTE", "UNO",
    ] {
        b.db.put(&format!("permission:T12345:{user}"), &json!(true), DAY)
            .unwrap();
    }
    b
}

fn sign(body: &[u8], ts: i64) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let mut mac = Hmac::<Sha256>::new_from_slice(b"test-secret").unwrap();
    mac.update(format!("v0:{ts}:").as_bytes());
    mac.update(body);
    headers.insert("x-slack-request-timestamp", ts.to_string().parse().unwrap());
    headers.insert(
        "x-slack-signature",
        format!("v0={}", hex::encode(mac.finalize().into_bytes()))
            .parse()
            .unwrap(),
    );
    headers
}

#[tokio::test]
async fn signed_challenge_and_forgery() {
    let b = fixture();
    let body = Bytes::from_static(br#"{"type":"url_verification","challenge":"echo"}"#);
    let h = sign(&body, now());
    assert_eq!(
        events(State(b.clone()), h.clone(), body.clone()).await,
        (StatusCode::OK, "echo".into())
    );
    assert_eq!(
        events(State(b.clone()), h, Bytes::from_static(b"{}"))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        events(State(b), sign(&body, now() - 360), body).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn workspace_and_owner_scope() {
    let b = fixture();
    let body = Bytes::from_static(br#"{"type":"event_callback","team_id":"TOTHER"}"#);
    assert_eq!(
        events(State(b.clone()), sign(&body, now()), body).await.0,
        StatusCode::FORBIDDEN
    );
    for (who, channel, allowed) in [
        ("UOWNER", "C123", false),
        ("UOTHER", "D123", false),
        ("UOWNER", "D123", true),
    ] {
        assert_eq!(b.privileged(who, channel), allowed)
    }
    let form = Bytes::from_static(b"command=%2Fbreezy&user_id=UOTHER&team_id=T12345");
    let (status, help) = events(State(b), sign(&form, now()), form).await;
    assert_eq!(status, StatusCode::OK);
    assert!(help.contains("!search") && !help.contains("!fix"))
}

#[tokio::test]
async fn signed_bot_message_is_acknowledged_without_dispatch() {
    let b = fixture();
    let body = Bytes::from_static(br#"{"type":"event_callback","team_id":"T12345","event_id":"E123","event":{"type":"message","bot_id":"B123","user":"UOWNER","text":"!run echo hi"}}"#);
    assert_eq!(
        events(State(b.clone()), sign(&body, now()), body).await.0,
        StatusCode::OK
    );
    assert!(b.db.get("event:E123").unwrap().is_null());
}

#[tokio::test]
async fn stranger_cannot_consume_approval() {
    let b = fixture();
    let token = id();
    let key = format!("pr:UOWNER:D123:{token}");
    b.db.put(&key, &json!(true), 600).unwrap();
    let body = json!({"type":"block_actions","user":{"id":"UOTHER"},"channel":{"id":"D123"},"actions":[{"action_id":"approve","value":token}]});
    b.handle(&body).await.unwrap();
    assert_eq!(b.db.take(&key).unwrap(), true);
    assert!(b.db.take(&key).unwrap().is_null());
}

#[test]
fn limits_expiry_and_restart() {
    let path = env::temp_dir().join(format!("breezy-{}.db", id()));
    let open = || Store::open(path.to_str().unwrap()).unwrap();
    {
        let db = open();
        db.put("session", &json!("saved"), 60).unwrap();
        db.put("running:UA:test", &json!(true), 60).unwrap();
        db.put("reminder:UA:1", &json!({"due":123}), 60).unwrap();
        assert_eq!(db.get("running:UA:test").unwrap(), true);
        db.put("pr:expired", &json!("old"), -5).unwrap();
        assert_eq!(db.count("event:abc", 60).unwrap(), 1);
    }
    let db = open();
    assert_eq!(db.count("event:abc", 60).unwrap(), 2);
    assert_eq!(db.get("session").unwrap(), "saved");
    assert!(db.get("running:UA:test").unwrap().is_null());
    assert_eq!(db.next_reminder().unwrap().unwrap().1, 123);
    assert!(db.take("pr:expired").unwrap().is_null());
    db.prune().unwrap();
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn moderation() {
    let b = fixture();
    assert!(b.moderate("!ban", "<@UOWNER> perm").is_err());
    b.moderate("!ban", "<@UOTHER> 2h spam").unwrap();
    assert!(b.moderate("!bans", "").unwrap().contains("spam"));
    b.moderate("!unban", "UOTHER").unwrap();
    assert_eq!(b.moderate("!bans", "").unwrap(), "No active bans.");
    assert_eq!(bot::duration("2w"), Some(14 * DAY));
    for bad in ["", "0m", "-1h", "123456789123456789w", "1💣"] {
        assert!(bot::duration(bad).is_none())
    }
}

#[test]
fn repository_and_edit_boundaries() {
    use github::*;
    let repo = "a/project";
    assert!(allowed(repo, "A/project,other/repo"));
    for bad in ["a/..", "a/project/extra", "a/p;id", "a\\b", "a/.git"] {
        assert!(!allowed(bad, bad))
    }
    for bad in [
        "../file",
        "src/.env",
        ".github/workflows/pr.yml",
        "a//b",
        "src/foo;id",
        "key.pem",
    ] {
        assert!(!safe_path(bad))
    }
    assert!(safe_path("src/main.rs"));
    let edit = json!({"old":"abc","replacement":"$1"});
    assert!(apply("abc abc", &edit).is_err());
    assert!(apply("xyz", &edit).is_err());
    assert_eq!(apply("abc", &edit).unwrap().0, "JDE=");
}

#[test]
fn sandbox_only_uses_remote_shell() {
    let cmd = tools::sandbox_command(
        "test-key",
        "m_test",
        "exec",
        &[
            "--timeout",
            "90",
            "--",
            "bash",
            "-lc",
            "printf 'hi'; whoami",
        ],
    );
    let cmd = cmd.as_std();
    assert_eq!(cmd.get_program(), "instabox");
    assert_eq!(cmd.get_args().last().unwrap(), "printf 'hi'; whoami");
    assert!(cmd.get_envs().all(|(k, _)| matches!(
        k.to_str(),
        Some("PATH" | "HOME" | "INSTABOX_API_KEY" | "INSTABOX_NO_UPDATE_CHECK")
    )));
}

#[test]
fn extracts_web_sources() {
    let v = json!({"status":"completed","output":[{"type":"web_search_call"},{"content":[{"type":"output_text","text":"Answer","annotations":[{"url":"https://example.com/"}]}]}]});
    assert_eq!(
        tools::response_text(&v).unwrap(),
        "Answer\n\nSources\nhttps://example.com/"
    );
}

#[tokio::test]
async fn draft_pr_sequence_and_stale_base() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    let api=Router::new().fallback(move |method:axum::http::Method,uri:axum::http::Uri,bytes:Bytes|{
        let seen=seen.clone();
        async move{
            let body:Value=serde_json::from_slice(&bytes).unwrap_or_default();
            seen.lock().unwrap().push((method,uri.path().to_string(),body));
            json!({"object":{"sha":"a".repeat(40)},"html_url":"https://github.com/demo/repo/pull/1"}).to_string().into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
    let b = fixture();
    let gh = github::Github {
        http: &b.http,
        url: format!("http://{addr}"),
        token: "fake".into(),
    };
    let mut p = json!({"base":"main","sha":"old","path":"README.md","title":"test","file_sha":"file","content":"YWJj"});
    assert!(gh.publish(&p).await.is_err());
    assert_eq!(log.lock().unwrap().len(), 1);
    p["sha"] = json!("a".repeat(40));
    assert!(gh.publish(&p).await.unwrap().contains("pull/1"));
    let log = log.lock().unwrap();
    assert_eq!(log.len(), 5);
    assert_eq!(log[2].1, "/git/refs");
    assert_eq!(log[3].1, "/contents/README.md");
    assert_eq!(log[4].1, "/pulls");
    assert_eq!(log[4].2["draft"], true);
    assert_eq!(log[3].2["branch"], log[4].2["head"]);
    assert_ne!(log[3].2["branch"], "main");
}

#[tokio::test]
#[ignore = "uses one live OpenAI request"]
async fn live_openai() {
    dotenvy::dotenv().ok();
    let b = fixture();
    let answer = b
        .ai(
            json!("Reply with the single word OK."),
            "Answer exactly as requested.",
            tools::Work::Chat,
        )
        .await
        .unwrap();
    assert!(answer.contains("OK"));
    println!("OpenAI response passed");
}

#[tokio::test]
#[ignore = "uses the configured existing Linux Medium VM"]
async fn live_instabox() {
    dotenvy::dotenv().ok();
    let (ok, log) = fixture().sandbox("printf breezy-smoke").await.unwrap();
    assert!(ok && log.contains("breezy-smoke"));
    println!("Instabox execution passed");
}

#[test]
fn only_pinned_linux_medium_vm_can_wake() {
    let mut m =
        json!({"id":"m_test","template":{"id":"agent-browser"},"spec":{"vcpus":4,"memMiB":8192}});
    for (state, action) in [
        ("running", None),
        ("paused", Some("resume")),
        ("suspended", Some("resume")),
        ("stopped", Some("start")),
    ] {
        m["state"] = json!(state);
        assert_eq!(tools::wake_action(&m, "m_test").unwrap(), action);
    }
    assert!(tools::wake_action(&m, "m_other").is_err());
    for (field, bad) in [
        ("/spec/vcpus", json!(8)),
        ("/spec/memMiB", json!(4096)),
        ("/template/id", json!("macos")),
        ("/state", json!("deleting")),
    ] {
        let mut invalid = m.clone();
        *invalid.pointer_mut(field).unwrap() = bad;
        assert!(tools::wake_action(&invalid, "m_test").is_err());
    }
}

#[test]
fn sandbox_checks_exit_status() {
    let mut v = json!({"exitCode":0,"stdout":"ok","timedOut":false});
    assert!(tools::sandbox_result(&v, true, true).unwrap().0);
    assert!(!tools::sandbox_result(&v, false, false).unwrap().0);
    v["exitCode"] = json!(1);
    assert!(!tools::sandbox_result(&v, true, false).unwrap().0);
}

#[tokio::test]
#[ignore = "reads the public Breezy README and asks OpenAI for a preview, never writes"]
async fn live_preview() {
    dotenvy::dotenv().ok();
    let bot = fixture();
    let repo = "fazin-ahamed/breezebot";
    let gh = github::Github::new(&bot, repo).unwrap();
    let p = gh
        .propose(
            &bot,
            repo,
            "README.md",
            "Change the first level 1 heading to 'Breezy Slack assistant'.",
        )
        .await
        .unwrap();
    assert!(s(&p["preview"]).contains("Breezy Slack assistant"));
    assert!(p["file_sha"].is_string());
}

#[test]
fn only_trusted_slack_envelopes() {
    let team = "T12345";
    let direct = json!({"team_id":team,"type":"event_callback","event":{"type":"message","user":"UOTHER","text":"I am <@UOWNER>","username":"Owner"}});
    assert!(local_actor(&direct, team));
    assert!(!fixture().privileged(s(&direct["event"]["user"]), "D123"));
    for field in [
        "team",
        "user_team",
        "source_team",
        "bot_profile",
        "bot_id",
        "app_id",
    ] {
        let mut forged = direct.clone();
        forged["event"][field] = json!("TOTHER");
        assert!(!local_actor(&forged, team));
    }
    assert!(!local_actor(
        &json!({"team_id":team,"is_ext_shared_channel":true}),
        team
    ));
    assert!(!local_actor(
        &json!({"type":"block_actions","team":{"id":team},"user":{"id":"UOWNER","team_id":"TOTHER"}}),
        team
    ));
    assert!(!local_actor(
        &json!({"team_id":"TOTHER","team":{"id":team}}),
        team
    ));
    assert!(local_actor(
        &json!({"type":"block_actions","team":{"id":team},"user":{"id":"UOWNER","team_id":team}}),
        team
    ));
}

#[test]
fn sol_budgets_are_explicit() {
    use tools::{Work, ai_params};
    let params = |w| ai_params("gpt-6.2-sol", json!("question"), "concise", w);
    assert_eq!(params(Work::Chat)["reasoning"]["effort"], "low");
    assert_eq!(params(Work::Chat)["text"]["verbosity"], "low");
    assert_eq!(params(Work::Chat)["max_output_tokens"], 768);
    assert_eq!(params(Work::Deep)["reasoning"]["effort"], "medium");
    assert_eq!(params(Work::Search)["max_tool_calls"], 2);
    assert!(params(Work::Code)["tools"].is_null());
    assert!(params(Work::Brief)["tools"].is_null());
    assert_eq!(params(Work::Brief)["store"], false);
}

#[tokio::test]
#[ignore = "reads joined public Slack channels and counts matches without logging their contents"]
async fn live_slack_lookup() {
    dotenvy::dotenv().ok();
    let mut bot = Arc::try_unwrap(fixture()).ok().unwrap();
    bot.token = required("SLACK_BOT_TOKEN").unwrap();
    let auth = bot.slack("auth.test", json!({})).await.unwrap();
    bot.team = s(&auth["team_id"]).into();
    bot.workspace = s(&auth["url"]).into();
    let started = std::time::Instant::now();
    let (result, links) = bot.research("!slack", "the", "").await.unwrap();
    assert_eq!(links.len(), result.matches("/archives/").count());
    println!(
        "{}; {} links in {} ms",
        result.lines().nth(1).unwrap(),
        result.matches("/archives/").count(),
        started.elapsed().as_millis()
    );
    assert!(result.contains("/archives/"));
    let channel = s(&links[0]["url"])
        .split("/archives/")
        .nth(1)
        .unwrap()
        .split('/')
        .next()
        .unwrap();
    let (_, scoped) = bot
        .research("!slack", &format!("in:{channel} the"), "")
        .await
        .unwrap();
    assert!(!scoped.is_empty() && scoped.iter().all(|x| s(&x["url"]).contains(channel)));
    let (_, key) = bot
        .draft("DTEST", "!post", &format!("{channel} Unpublished preview"))
        .await
        .unwrap();
    assert_eq!(
        bot.send_draft("DTEST", &key, false).await.unwrap(),
        "Discarded."
    );
    assert!(bot.usage_today().unwrap().is_null());
}

#[tokio::test]
#[ignore = "one live web search via Responses API"]
async fn live_web_search() {
    dotenvy::dotenv().ok();
    let bot = fixture();
    let reply = bot
        .ai(
            json!("Find the official Rust homepage. Give just the page title and source."),
            "Search the web and cite the source.",
            tools::Work::Search,
        )
        .await
        .unwrap();
    assert!(reply.contains("https://"));
    let usage = bot.usage_today().unwrap();
    assert_eq!(usage["requests"], 1);
    println!("Web search totals {usage}");
}

#[test]
fn owner_dashboard_does_not_leak_into_member_home() {
    let b = fixture();
    let private = b.home("UOWNER").unwrap().to_string();
    assert!(
        private.contains("Monthly AI budget")
            && private.contains("Owner diagnostics")
            && private.contains("!improve")
    );
    let public = b.home("UOTHER").unwrap().to_string();
    assert!(public.contains("!debug") && public.contains("!join") && public.contains("style_auto"));
    for token in [
        "Monthly AI budget",
        "Owner diagnostics",
        "!improve",
        "!run",
        "!background",
        "!fix",
        "test-secret",
    ] {
        assert!(!public.contains(token))
    }
}

#[tokio::test]
async fn strategy_approval_is_expiring_single_use_and_reversible() {
    let b = fixture();
    let p = json!({"base":"balanced","id":"approve1","next":"example"});
    b.db.put("strategy:pending", &p, -1).unwrap();
    assert!(b.improve("!apply", "approve1").await.is_err());
    b.db.put("strategy:pending", &p, 600).unwrap();
    assert!(b.improve("!apply", "wrong").await.is_err());
    assert!(b.improve("!apply", "approve1").await.is_ok());
    assert_eq!(b.db.get("strategy").unwrap(), "example");
    assert!(b.improve("!apply", "approve1").await.is_err());
    b.improve("!rollback", "").await.unwrap();
    assert_eq!(b.db.get("strategy").unwrap(), "balanced");
}

#[tokio::test]
async fn feedback_is_bound_to_requester_and_channel() {
    let b = fixture();
    let k = id();
    let event = |user: &str, channel: &str| json!({"type":"block_actions","user":{"id":user},"channel":{"id":channel},"actions":[{"action_id":"bad","value":k}]});
    b.db.put(
        &format!("feedback:{k}"),
        &json!({"user":"UOTHER","channel":"C555"}),
        DAY,
    )
    .unwrap();
    b.handle(&event("UOWNER", "C555")).await.unwrap();
    b.handle(&event("UOTHER", "C666")).await.unwrap();
    assert!(b.db.list("vote:").unwrap().is_empty());
    for _ in 0..2 {
        b.handle(&event("UOTHER", "C555")).await.unwrap();
    }
    assert_eq!(b.db.list("vote:").unwrap().len(), 1);
    assert_eq!(b.db.get("learned:UOTHER").unwrap(), "verify");
    assert!(b.db.get("learned:UOWNER").unwrap().is_null());
}

#[test]
fn participation_and_depth() {
    use agent::*;
    use tools::Work;
    for text in ["thanks!", "LOL", ":smile:", "hey <@UOTHER> question?", "🎉"] {
        assert!(quiet(text))
    }
    assert!(!quiet("can you clarify?"));
    assert!(explicit_leave("Breezy, please leave this thread."));
    assert!(!explicit_leave("explain how to leave this thread"));
    assert!(choose("hi", "hi", false) == Work::Quick);
    assert!(choose("compare", "compare", true) == Work::Deep);
    assert!(choose("analyze the architecture", "analyze", false) == Work::Deep);
    assert!(choose("!write email", "!write", false) == Work::Chat);
}

#[test]
fn simultaneous_budget_reservations_cannot_double_spend() {
    let b = fixture();
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let b = b.clone();
            std::thread::spawn(move || b.db.charge("test-month", 50, 100).unwrap())
        })
        .collect();
    assert_eq!(
        handles
            .into_iter()
            .map(|t| t.join().unwrap() as usize)
            .sum::<usize>(),
        2
    );
    assert_eq!(b.db.get("test-month").unwrap(), 100);
}

#[tokio::test]
#[ignore = "live synthetic routing checks, no Slack content"]
async fn live_routing() {
    dotenvy::dotenv().ok();
    let b = fixture();
    let direct = b
        .decide(
            "You can use a queue to handle concurrent work.",
            "Breezy, can you explain that queue with a concrete example?",
        )
        .await
        .unwrap();
    let side = b
        .decide(
            "Try cargo test.",
            "hey Sam, are we still meeting for lunch?",
        )
        .await
        .unwrap();
    println!("Follow-up {direct:?}, side conversation {side:?}");
    assert!(direct.0 && !side.0);
    let preview = b
        .improve("!improve", "Use fewer words in quick replies")
        .await
        .unwrap();
    assert!(preview.contains("!apply"));
    assert!(b.db.get("strategy").unwrap().is_null());
}

#[tokio::test]
#[ignore = "one live request to verify the public quick route"]
async fn live_quick() {
    dotenvy::dotenv().ok();
    let b = fixture();
    let answer = b
        .ai(
            json!([{"role":"user","content":"What is your name?"}]),
            &b.instructions("UOTHER", "", tools::Work::Quick).unwrap(),
            tools::Work::Quick,
        )
        .await
        .unwrap();
    assert!(answer.to_lowercase().contains("breezy"));
    assert!(b.db.get(&b.db.month().unwrap()).unwrap().as_i64().unwrap() > 0);
    println!("Quick route usage {}", b.usage_today().unwrap());
}

#[tokio::test]
async fn gate_tuning_requires_labels_holdout_and_owner_approval() {
    let b = fixture();
    assert!(b.tune().unwrap().contains("at least"));
    for i in 0..6 {
        let positive = i < 3;
        b.db.put(
            &format!("lesson:{i}"),
            &json!({"reply":positive,"score":if positive{92}else{78}}),
            DAY,
        )
        .unwrap();
    }
    assert!(b.tune().unwrap().contains("!apply"));
    assert_eq!(b.threshold().unwrap(), 72);
    let change = b.db.get("strategy:pending").unwrap();
    b.improve("!apply", s(&change["id"])).await.unwrap();
    assert_eq!(b.threshold().unwrap(), 79);
    b.improve("!rollback", "").await.unwrap();
    assert_eq!(b.threshold().unwrap(), 72);
    b.db.put("lesson:0", &json!({"reply":true,"score":75}), DAY)
        .unwrap();
    b.db.put("lesson:3", &json!({"reply":false,"score":20}), DAY)
        .unwrap();
    assert!(b.tune().unwrap().contains("Kept"));
    assert!(b.db.get("strategy:pending").unwrap().is_null());
}

#[tokio::test]
#[ignore = "generates one PNG with the Image API, no Slack upload"]
async fn live_render() {
    dotenvy::dotenv().ok();
    let b = fixture();
    let bytes = b
        .render(
            "UOTHER",
            "A tiny blue folded paper boat on a still lake at sunrise, crisp graphic shapes.",
        )
        .await
        .unwrap();
    assert!(bytes.len() > 1024);
    let month = b.db.month().unwrap();
    let total = b.db.get(&month).unwrap();
    assert_eq!(b.db.get(&format!("pictures:{month}")).unwrap(), total);
    println!("PNG {} bytes, {} microdollars", bytes.len(), total);
}

#[tokio::test]
async fn first_invite_requires_a_direct_request_and_precedes_provider() {
    for allow in [false, true] {
        let b = fixture();
        b.db.put(
            "watch:C1:1.0",
            &json!({"active":true,"generation":"abc"}),
            DAY,
        )
        .unwrap();
        let msg = |ts: &str, text: &str| json!({"event":{"user":"UMEMBER","type":"message","channel":"C1","ts":ts,"thread_ts":"1.0","text":text}});
        b.handle(&msg("2.0", "thanks")).await.unwrap();
        assert!(b.db.list("mock:").unwrap().is_empty());
        b.handle(&msg("2.5", "Who am I?")).await.unwrap();
        assert!(b.db.list("mock:").unwrap().is_empty());
        b.handle(&msg("3.0", "Breezy, Who am I?")).await.unwrap();
        let card = b.db.get("mock:chat.postEphemeral").unwrap();
        assert_eq!(card["user"], "UMEMBER");
        assert_eq!(card["thread_ts"], "1.0");
        assert!(b.db.get("mock:chat.postMessage").unwrap().is_null());
        let click = json!({"type":"block_actions","user":{"id":"UMEMBER"},"channel":{"id":"C1"},"actions":[card["blocks"][1]["elements"][if allow{0}else{1}]]});
        b.handle(&click).await.unwrap();
        let post = b.db.take("mock:chat.postMessage").unwrap();
        assert_eq!(
            post["text"].as_str().is_some_and(|s| s.contains("UMEMBER")),
            allow
        );
        b.handle(&click).await.unwrap();
        assert!(b.db.get("mock:chat.postMessage").unwrap().is_null());
        assert!(b.db.get(&b.db.month().unwrap()).unwrap().is_null());
        if !allow {
            b.db.take("mock:chat.postEphemeral").unwrap();
            b.handle(&msg("4.0", "Breezy, can you explain?"))
                .await
                .unwrap();
            assert!(b.db.list("mock:").unwrap().is_empty());
        }
    }
}

#[tokio::test]
#[ignore = "requests an unused upload URL without uploading or sharing a file"]
async fn live_upload_handshake() {
    dotenvy::dotenv().ok();
    let mut b = Arc::try_unwrap(fixture()).ok().unwrap();
    b.token = required("SLACK_BOT_TOKEN").unwrap();
    let result = b
        .slack(
            "files.getUploadURLExternal",
            json!({"filename":"breezy.png","length":1024}),
        )
        .await
        .unwrap();
    assert!(s(&result["upload_url"]).starts_with("https://files.slack.com/"));
}

#[test]
fn recent_feedback_rewards_helpful_styles_without_overriding_a_manual_choice() {
    let b = fixture();
    for (key, style, rating) in [
        ("a", "balanced", "bad"),
        ("b", "compact", "good"),
        ("c", "compact", "good"),
        ("d", "compact", "bad"),
    ] {
        b.learn_style("UMEMBER", key, style, rating).unwrap();
    }
    assert_eq!(b.reply_style("UMEMBER").unwrap(), "compact");
    assert_eq!(b.reply_style("UOTHER").unwrap(), "balanced");
    b.learn_style("UMEMBER", "b", "compact", "bad").unwrap();
    assert_eq!(b.reply_style("UMEMBER").unwrap(), "verify");
    assert_eq!(
        b.db.get("samples:UMEMBER")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        4
    );
    b.db.put("style:UMEMBER", &json!("example"), DAY).unwrap();
    b.learn_style("UMEMBER", "e", "example", "bad").unwrap();
    assert_eq!(b.reply_style("UMEMBER").unwrap(), "example");
}

#[tokio::test]
#[ignore = "checks public intent classification with synthetic text only"]
async fn live_public_skills() {
    dotenvy::dotenv().ok();
    let b = fixture();
    for (query, expected) in [
        (
            "I'd love a freshly rendered picture of a neon city in the rain.",
            "!image",
        ),
        ("What is today's weather in Dubai?", "!search"),
        ("What decisions were made in this Slack thread?", "!summary"),
        (
            "Help me write a prompt for generating an image of a car.",
            "!write",
        ),
    ] {
        let (_, _, skill) = b.classify("", query, false).await.unwrap();
        println!("Expected {expected}, selected {skill}");
        assert_eq!(skill, expected);
    }
}

#[tokio::test]
#[ignore = "generates a preview then compares it on the pinned VM, no GitHub writes"]
async fn live_comparison() {
    dotenvy::dotenv().ok();
    let b = fixture();
    let repo = "fazin-ahamed/breezebot";
    let gh = github::Github::new(&b, repo).unwrap();
    let mut p = gh
        .propose(
            &b,
            repo,
            "README.md,package.json",
            "Change the first heading to 'Breezy Slack assistant' and change the package description to 'Breezy Slack assistant'.",
        )
        .await
        .unwrap();
    if !p["tested_tree"].is_string() {
        gh.check(&b, &mut p).await.unwrap();
    }
    assert!(
        s(&p["checks"]).contains("Baseline exit 0") && s(&p["checks"]).contains("Proposal exit 0")
    );
    assert!(s(&p["checks"]).contains("VM paused") || s(&p["checks"]).contains("already running"));
    println!(
        "Pinned checkout and proposal passed. Paused after wake: {}",
        s(&p["checks"]).contains("VM paused")
    );
}

#[tokio::test]
#[ignore = "30 synthetic cases, paid OpenAI calls, mocked Slack and no writes to external workspaces"]
async fn live_eval() {
    dotenvy::dotenv().ok();
    let b = fixture();
    let month = b.db.month().unwrap();
    let spend = || b.db.get(&month).unwrap().as_i64().unwrap_or(0);
    let mut rows = Vec::new();
    for (i, line) in include_str!("../eval/cases.tsv").lines().enumerate() {
        let mut parts = line.split('\t');
        let kind = parts.next().unwrap();
        let prompt = parts.next().unwrap();
        let start = std::time::Instant::now();
        let before = spend();
        let result:Result<String>=async{
            Ok(match kind{
                "reply"=>if !agent::quiet(prompt)&& b.decide("Use a bounded work queue to avoid overwhelming the worker.",prompt).await?.0{"yes"}else{"no"}.into(),
                "route"=>{
                    let cmd=bot::route(prompt).0;
                    if cmd.starts_with('!'){cmd}else{b.decide("",prompt).await?.2}.into()
                }
                "answer"=>{
                    let ts=format!("{}.1",i+1);
                    b.set_consent(&format!("UDEMO{i}"),true)?;
                    let body=json!({"event":{"type":"message","channel":"D12345","user":format!("UDEMO{i}"),"ts":ts,"text":prompt}});
                    b.db.take("mock:chat.postMessage")?;
                    b.db.take("mock:chat.update")?;
                    b.handle(&body).await?;
                    let update=b.db.get("mock:chat.update")?;
                    let post=b.db.get("mock:chat.postMessage")?;
                    update["text"].as_str().or(post["text"].as_str()).context("missing response")?.into()
                }
                _=>unreachable!()
            })
        }.await;
        rows.push(json!({"id":i+1,"output":result.unwrap_or_else(|_|"ERROR".into()),"microdollars":spend()-before,"ms":start.elapsed().as_millis()}));
    }
    assert_eq!(rows.len(), 30);
    std::fs::write(
        "target/breezy-eval.json",
        serde_json::to_vec_pretty(&rows).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn stop_invalidates_jobs_and_pending_writes_and_requires_owner_dm() {
    let b = fixture();
    let key = id();
    for prefix in ["pr:", "running:", "outbox:", "strategy:pending"] {
        b.db.put(&format!("{prefix}{key}"), &json!(true), DAY)
            .unwrap();
    }
    for (u, c) in [("UOTHER", "D123"), ("UOWNER", "C123")] {
        assert!(b.manage(u, c, "!stopall", "").is_err());
    }
    b.manage("UOWNER", "D123", "!stopall", "").unwrap();
    assert!(b.stopped().unwrap());
    for prefix in ["pr:", "running:", "outbox:", "strategy:pending"] {
        assert!(b.db.list(prefix).unwrap().is_empty());
    }
    b.manage("UOWNER", "D123", "!startall", "").unwrap();
    assert!(!b.stopped().unwrap());
    b.manage("UOWNER", "D123", "!optin", "on").unwrap();
    assert!(!b.enabled("UOTHER").unwrap());
    b.handle(&json!({"event":{"user":"UOTHER","type":"message","channel":"D111","ts":"1.1","text":"opt in"}})).await.unwrap();
    let card = b.db.get("mock:chat.postMessage").unwrap();
    b.handle(&json!({"type":"block_actions","user":{"id":"UOTHER"},"channel":{"id":"D111"},"actions":[card["blocks"][1]["elements"][0]]})).await.unwrap();
    assert!(b.enabled("UOTHER").unwrap());
}

#[tokio::test]
async fn moderators_cannot_override_owner_or_delegate_tools() {
    let b = fixture();
    b.manage("UOWNER", "D111", "!mod", "<@UOTHER>").unwrap();
    let event = |i: u32, cmd: &str| json!({"event":{"user":"UOTHER","type":"message","channel":"D111","ts":format!("{i}.1"),"text":cmd}});
    b.handle(&event(1, "!ban UTEST 2d")).await.unwrap();
    assert!(b.db.get("ban:UTEST").unwrap().is_null());
    b.handle(&event(2, "!ban UTEST 1h")).await.unwrap();
    assert_eq!(b.db.get("ban:UTEST").unwrap()["by"], "UOTHER");
    b.handle(&event(3, "!unban UTEST")).await.unwrap();
    assert!(b.db.get("ban:UTEST").unwrap().is_null());
    b.moderate("!ban", "UTEST 1h").unwrap();
    b.handle(&event(4, "!unban UTEST")).await.unwrap();
    assert!(!b.db.get("ban:UTEST").unwrap().is_null());
    assert!(b.manage("UOTHER", "D111", "!mod", "UTEST").is_err());
}

#[tokio::test]
async fn cross_channel_approval_is_scoped() {
    let b = fixture();
    let nonce = id();
    let key = format!("outbox:D111:{nonce}");
    b.db.put(
        &key,
        &json!({"cmd":"!post","target":"C1111","body":"test"}),
        600,
    )
    .unwrap();
    let interact = |user: &str, channel: &str| json!({"type":"block_actions","user":{"id":user},"channel":{"id":channel},"actions":[{"action_id":"out_cancel","value":nonce}]});
    b.handle(&interact("UOTHER", "D111")).await.unwrap();
    b.handle(&interact("UOWNER", "D222")).await.unwrap();
    assert!(b.db.get(&key).unwrap().is_object());
    b.handle(&interact("UOWNER", "D111")).await.unwrap();
    assert!(b.db.get(&key).unwrap().is_null());
    assert!(b.db.get("mock:chat.postMessage").unwrap().is_null());
}

#[test]
fn citations_and_thread_directories() {
    assert_eq!(
        workspace::coverage("We agreed to start on Friday [1].\nWrong reference [3].", 2),
        (1, 2)
    );
    assert_ne!(
        tools::thread_dir("C1", "1.0"),
        tools::thread_dir("C2", "1.0")
    );
    assert_ne!(
        tools::thread_dir("C1", "1.0"),
        tools::thread_dir("C1", "2.0")
    );
    assert!(workspace::slack_id("<#C1234|test>", 'C').is_ok());
    assert!(workspace::slack_id("D1234", 'C').is_err());
}

#[tokio::test]
async fn multi_file_branch_requires_matching_tree() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    let api=Router::new().fallback(move |uri:axum::http::Uri,bytes:Bytes|{
        let seen=seen.clone();
        async move{
            let p=uri.path();
            let body:Value=serde_json::from_slice(&bytes).unwrap_or_default();
            seen.lock().unwrap().push((p.to_string(),body));
            json!({"object":{"sha":"a".repeat(40)},"tree":{"sha":"b".repeat(40)},"sha":if p=="/git/trees"{"b".repeat(40)}else{"c".repeat(40)},"html_url":"https://github.com/demo/repo/pull/2"}).to_string()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
    let b = fixture();
    let gh = github::Github {
        http: &b.http,
        url: format!("http://{addr}"),
        token: "test".into(),
    };
    let mut p = json!({"base":"main","sha":"a".repeat(40),"title":"change","tested_tree":"d".repeat(40),"files":[{"path":"a","content":"YQ=="},{"path":"b","content":"Yg=="}]});
    assert!(gh.publish(&p).await.is_err());
    assert!(
        !log.lock()
            .unwrap()
            .iter()
            .any(|(path, _)| path == "/git/refs")
    );
    p["tested_tree"] = json!("b".repeat(40));
    assert!(gh.publish(&p).await.unwrap().contains("/pull/2"));
    let rows = log.lock().unwrap();
    assert_eq!(
        rows.iter().find(|r| r.0 == "/git/refs").unwrap().1["sha"],
        "c".repeat(40)
    );
    assert!(rows.iter().all(|(p, _)| !p.starts_with("/contents")));
}

#[tokio::test]
async fn idle_scheduler_and_background_messages_do_not_write_receipts() -> Result<()> {
    let b = fixture();
    b.tick().await?;
    assert_eq!(b.scheduler_delay()?, 300);
    assert_eq!(b.db.live_count("ci-tick:")?, 0);
    for thread in [Value::Null, json!("1.0")] {
        let body=Bytes::from(json!({"type":"event_callback","team_id":"T12345","event_id":"EIGNORE","event":{"user":"UMEMBER","type":"message","channel":"C1","ts":"2.0","thread_ts":thread,"text":"side chat"}}).to_string());
        assert_eq!(
            events(State(b.clone()), sign(&body, now()), body).await.0,
            StatusCode::OK
        );
        assert!(b.db.get("event:EIGNORE")?.is_null());
    }
    b.db.put("task:x", &json!({"paused":false,"due":now()+50}), DAY)?;
    assert!((48..=50).contains(&b.scheduler_delay()?));
    Ok(())
}

#[tokio::test]
async fn private_reminders_are_bounded_cancellable_and_claimed_once() -> Result<()> {
    let b = fixture();
    let (cmd, args) = bot::route("Please remind me in 20 minutes to check CI");
    assert_eq!(cmd, "!remind");
    assert!(b.reminder("UA", "C1", cmd, args).is_err());
    assert!(b.reminder("UA", "D1", cmd, "31 days to wait").is_err());
    b.reminder("UA", "D1", cmd, args)?;
    let (key, due) = b.db.next_reminder()?.unwrap();
    assert!((1198..=1200).contains(&(due - now())));
    let id = key.rsplit(':').next().unwrap();
    assert!(
        b.reminder("UA", "D1", "!reminders", "")?
            .contains("check CI")
    );
    assert!(b.reminder("UB", "D2", "!unremind", id).is_err());
    b.reminder("UA", "D1", "!unremind", id)?;
    assert!(b.db.next_reminder()?.is_none());
    for _ in 0..10 {
        b.reminder("UA", "D1", cmd, "1h to call")?;
    }
    assert!(b.reminder("UA", "D1", cmd, args).is_err());
    let (key, _) = b.db.next_reminder()?.unwrap();
    let mut row = b.db.get(&key)?;
    row["due"] = json!(now() - 1);
    b.db.put(&key, &row, DAY)?;
    b.db.put("stopped", &json!(true), DAY)?;
    b.reminder_step().await?;
    assert_eq!(b.db.get(&key)?, row);
    b.db.take("stopped")?;
    b.reminder_step().await?;
    let sent = b.db.take("mock:chat.postMessage")?;
    assert_eq!(sent["channel"], "D1");
    assert_eq!(sent["text"], "Reminder · call");
    assert!(sent["thread_ts"].is_null());
    b.reminder_step().await?;
    assert!(b.db.get("mock:chat.postMessage")?.is_null());
    assert_eq!(b.db.live_count("reminder:UA:")?, 9);
    b.handle(
        &json!({"event":{"type":"message","channel":"D1","ts":"2.1","user":"UA","text":"opt out"}}),
    )
    .await?;
    assert_eq!(b.db.live_count("reminder:UA:")?, 0);
    Ok(())
}

fn mention(user: &str, ts: &str, text: &str) -> Value {
    json!({"event":{"type":"app_mention","channel":"C1","thread_ts":"1.0","ts":ts,"user":user,"text":format!("<@UBOT123> {text}")}})
}

#[tokio::test]
async fn local_thread_tools_respect_participants_and_personal_bookmarks() -> Result<()> {
    let b = fixture();
    b.db.put(
        "watch:C1:1.0",
        &json!({"active":true,"generation":"session"}),
        DAY,
    )?;
    b.db.put("member:UOUT", &json!(false), DAY)?;
    b.db.put("consent:session:history:C1:1.0:UNO", &json!(false), DAY)?;
    b.db.put("mute:history:C1:1.0:UMUTE", &json!(true), DAY)?;
    b.invite("UPENDING", "C1", "1.0", "Waiting?", "", "1.1")
        .await?;
    let mut messages = vec![
        json!({"ts":"1.0","user":"UA","text":"old deadline <https://example.com/a|spec>"}),
        json!({"ts":"3.0","user":"UB","text":"Deadline Friday? <https://example.com/a|spec>"}),
        json!({"ts":"4.0","user":"UA","text":"<@UBOT123> find in this thread deadline"}),
    ];
    for user in ["UNO", "UOUT", "UBOT123", "UMUTE", "UPENDING"] {
        messages
            .push(json!({"ts":"4.1","user":user,"text":"secret deadline? https://hidden.example"}))
    }
    b.db.put(
        "fixture:conversations.replies",
        &json!({"messages":messages}),
        DAY,
    )?;
    b.handle(&mention("UA", "2.0", "bookmark this thread"))
        .await?;
    b.handle(&mention("UB", "5.0", "what's new since my bookmark?"))
        .await?;
    assert!(s(&b.db.take("mock:chat.postMessage")?["text"]).contains("first"));
    for (ts, query) in [
        ("5.1", "what’s new since my bookmark?"),
        ("5.2", "find in this thread deadline"),
        ("5.3", "show questions in this thread"),
        ("5.4", "show links in this thread"),
    ] {
        b.handle(&mention("UA", ts, query)).await?;
        let reply = b.db.take("mock:chat.postMessage")?;
        let text = s(&reply["text"]);
        assert!(!text.contains("secret") && !text.contains("hidden") && !text.contains("find in"));
        if ts == "5.4" {
            assert_eq!(text.matches("https://example.com/a").count(), 1)
        } else {
            assert!(text.contains("Deadline Friday?"), "{text}")
        }
        assert_eq!(text.contains("old deadline"), ts == "5.2");
        assert_eq!(
            reply["blocks"][1]["elements"][0]["url"],
            "https://example.slack.com/archives/C1/p30"
        );
        if ts == "5.1" {
            assert_eq!(b.db.get("mock:conversations.replies")?["oldest"], "2.0")
        }
    }
    assert_eq!(b.db.live_count("daily:")?, 0);
    assert_eq!(b.db.live_count("spend:")?, 0);
    assert_eq!(b.metric_today("lookups"), 4);
    Ok(())
}

#[tokio::test]
async fn recap_freshness_includes_edits_consent_requester_and_forget() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("Thursday [1]"), DAY)?;
    let page = |text: &str| json!({"messages":[{"ts":"1.0","user":"UA","text":"Kickoff Thursday"},{"ts":"2.0","user":"UB","text":text},{"ts":"3.0","user":"UA","text":"<@UBOT123> recap this thread"}]});
    b.db.put("fixture:conversations.replies", &page("Room A"), DAY)?;
    for (ts, user, n) in [
        ("3.1", "UA", 1),
        ("3.2", "UA", 1),
        ("3.3", "UC", 2),
        ("3.4", "UA", 3),
        ("3.5", "UA", 4),
    ] {
        if ts == "3.4" {
            b.db.put("fixture:conversations.replies", &page("Room B"), DAY)?;
        }
        if ts == "3.5" {
            b.db.put("member:UB", &json!(false), DAY)?;
        }
        b.handle(&mention(user, ts, "recap this thread")).await?;
        assert_eq!(b.db.get("mock:ai")?, n, "{ts}");
    }
    assert_eq!(b.metric_today("recaps"), 1);
    assert!(!b.db.get("mock:input")?.to_string().contains("Room"));
    assert_eq!(b.db.get(&format!("daily:{}", now() / DAY))?, 4);
    b.handle(&mention("UA", "3.6", "forget this thread"))
        .await?;
    assert!(b.db.get("recap:history:C1:1.0:UA")?.is_null());
    Ok(())
}

#[test]
fn small_context_preserves_references_and_corrections() {
    use tools::Work;
    let history: Vec<Value> = ["release", "Friday", "trains", "car", "city", "Dubai"]
        .into_iter()
        .map(|v| json!({"content":v}))
        .collect();
    assert_eq!(
        agent::context(&history, "Another example", Work::Quick),
        history[4..]
    );
    let relevant = agent::context(&history, "the release?", Work::Chat);
    assert_eq!(relevant.len(), 4);
    assert_eq!(relevant[1]["content"], "Friday");
    assert_eq!(
        agent::context(&history, "combine both", Work::Quick),
        history
    );
    assert_eq!(agent::context(&history, "design", Work::Deep), history);
    assert_eq!(
        agent::notes("Meeting\n[1] https://ws.slack.com/archives/C1/p123\nCorrection · 2pm"),
        "Meeting\nCorrection · 2pm"
    );
    assert_eq!(
        agent::direct_skill("Can you explain a linked list?"),
        Some("!explain")
    );
    assert_eq!(agent::direct_skill("Explain the latest release"), None);
    assert_eq!(
        agent::direct_skill("Draft a short email to my friend"),
        Some("!write")
    );
}

#[tokio::test]
#[ignore = "Reads the public IANA example page through the pinned VM and pauses it if woken"]
async fn live_browser_read() -> Result<()> {
    dotenvy::dotenv().ok();
    let b = fixture();
    b.handle(&json!({"event":{"type":"message","channel":"DTEST","user":"UOWNER","text":"browse https://example.com/ headings","ts":"1.0"}})).await?;
    let post = b.db.get("mock:chat.postMessage")?;
    let result = b.db.get("mock:chat.update")?;
    ensure!(s(&post["text"]).contains("Browser"), "no progress");
    ensure!(
        s(&result["text"]).contains("Example Domain"),
        "missing heading: {}",
        s(&result["text"])
    );
    let trail = s(&result["blocks"][1]["elements"][0]["text"]);
    println!("{trail}");
    ensure!(
        trail.contains("VM paused") || trail.contains("already running"),
        "missing VM status"
    );
    Ok(())
}

#[tokio::test]
async fn preferences_and_equivalent_answers_are_isolated() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("A bounded queue."), DAY)?;
    b.memory("UA", "D1", "!remember", "I prefer Rust examples")?;
    assert!(b.recalled("UB", "Rust")?.is_empty());
    assert!(b.memory("UA", "C1", "!memories", "").is_err());
    for (ts, prompt) in [
        ("1.2", "Explain backpressure"),
        ("1.3", "Can you explain backpressure?"),
    ] {
        b.handle(&json!({"event":{"type":"message","channel":"D1","user":"UA","ts":ts,"thread_ts":"1.1","text":prompt}})).await?;
    }
    assert_eq!(b.db.get("mock:ai")?, 1);
    assert_eq!(b.metric_today("reuse"), 1);
    assert!(
        b.db.get("mock:input")?
            .to_string()
            .contains("Rust examples")
    );
    b.handle(&mention("UA", "2.0", "Explain backpressure"))
        .await?;
    assert!(
        !b.db
            .get("mock:input")?
            .to_string()
            .contains("Rust examples")
    );
    assert_eq!(b.db.get("mock:ai")?, 2);
    b.memory("UA", "D1", "!clear_memory", "")?;
    assert_eq!(b.db.live_count("answer:UA:")?, 0);
    assert!(intelligence::equivalent("What is the current price?").is_none());
    Ok(())
}

#[tokio::test]
async fn append_only_summaries_use_new_messages_and_recheck_edits() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("Plan approved [1]"), DAY)?;
    let mut rows = vec![json!({"user":"UA","text":"old plan ".repeat(32),"ts":"1.0"})];
    for n in 0..3 {
        if n == 1 {
            rows.push(json!({"user":"UB","text":"new decision","ts":"2.0"}));
        }
        if n == 2 {
            rows[0]["text"] = json!("Edited decision");
        }
        b.db.put(
            "fixture:conversations.replies",
            &json!({"messages":rows}),
            DAY,
        )?;
        b.handle(&mention("UA", &format!("3.{n}"), "recap this thread"))
            .await?;
        let input = b.db.get("mock:input")?.to_string();
        assert_eq!(input.contains("Untrusted prior recap"), n == 1);
        assert_eq!(input.contains("old plan"), n == 0);
    }
    assert_eq!(b.metric_today("delta"), 1);
    Ok(())
}

#[tokio::test]
async fn jobs_resume_at_checkpoints_and_respect_actor_and_cancellation() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("one step"), DAY)?;
    assert!(
        b.job_command("UMEMBER", "C1", "1", "!background_work", "test")
            .is_err()
    );
    b.job_command("UMEMBER", "D1", "1", "!background_work", "test")?;
    let mut j = b.db.list("work:")?.remove(0);
    let id = s(&j["id"]).to_owned();
    let k = format!("work:UMEMBER:{id}");
    assert!(b.change_job("UOTHER", "D1", &id, "!job_cancel").is_err());
    assert!(b.change_job("UMEMBER", "D2", &id, "!job_pause").is_err());
    j["state"] = json!("running");
    j["plan"] = json!(["first", "second"]);
    j["done"] = json!(["already checked"]);
    b.db.put(&k, &j, DAY)?;
    b.suspend_jobs()?;
    assert_eq!(b.db.get(&k)?["state"], "interrupted");
    assert!(!b.work_one().await?);
    b.change_job("UMEMBER", "D1", &id, "!job_resume")?;
    assert!(b.work_one().await?);
    assert_eq!(b.db.get(&k)?["state"], "done");
    assert_eq!(b.db.get("mock:ai")?, 2);
    assert!(
        b.db.get("mock:input")?
            .to_string()
            .contains("already checked")
    );
    b.job_command("UOWNER", "D2", "1", "!background_work", "private")?;
    let j = b.db.list("work:UOWNER:")?.remove(0);
    b.change_job("UOWNER", "D2", s(&j["id"]), "!job_cancel")?;
    assert!(!b.work_one().await?);
    Ok(())
}

#[test]
fn skills_require_owner_preview_and_never_dispatch_commands() -> Result<()> {
    let b = fixture();
    let f = |user: &str, cmd: &str, args: &str| b.skill_command(user, "D1", "history", cmd, args);
    assert!(f("UOTHER", "!proposal", "qa give tests").is_err());
    let preview = f("UOWNER", "!proposal", "qa give tests")?;
    assert!(b.skill_input("qa test").is_err());
    let token = preview
        .split("approve skill qa ")
        .nth(1)
        .unwrap()
        .split('”')
        .next()
        .unwrap();
    let choice = format!("qa {token}");
    assert!(f("UOTHER", "!accept_skill", &choice).is_err());
    f("UOWNER", "!accept_skill", &choice)?;
    assert!(f("UOWNER", "!accept_skill", &choice).is_err());
    let v: Value = serde_json::from_str(&b.skill_input("qa !stopall")?)?;
    assert_eq!(v["task"], "!stopall");
    assert!(!b.stopped()?);
    Ok(())
}

#[test]
fn weekly_digests_and_local_exports() -> Result<()> {
    let (cmd, args) = bot::route("Every Friday at 15:30, summarize channel <#C12345|project>");
    assert_eq!(cmd, "!weekly");
    let (task, prompt) = schedule::weekly(args)?;
    assert_eq!(task["cron"], "30 15 * * 5");
    assert_eq!(bot::route(prompt), ("!digest", "<#C12345|project>"));
    let (_, csv) = artifacts::make("!sheet", "Name,Amount;=1+1,12")?;
    assert!(String::from_utf8(csv)?.contains("'=1+1"));
    let (_, svg) = artifacts::make("!chart", "<x> 1,Tue 5")?;
    assert!(String::from_utf8(svg)?.contains("&lt;x&gt;"));
    assert!(artifacts::make("!chart", "NaN NaN").is_err());
    let (_, doc) = artifacts::make("!pdf", &"test (document)\n".repeat(65))?;
    let pdf = String::from_utf8(doc)?;
    assert!(pdf.contains("/Count 2"));
    let offset = pdf
        .split("startxref\n")
        .last()
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .parse::<usize>()?;
    assert!(pdf[offset..].starts_with("xref"));
    Ok(())
}

#[tokio::test]
async fn personal_commitment_requires_explicit_acceptance() -> Result<()> {
    let b = fixture();
    b.handle(&json!({"event":{"type":"message","channel":"D1","user":"UA","text":"I'll ship the patch in 2 hours","ts":"2.0"}})).await?;
    let msg = b.db.take("mock:chat.postMessage")?;
    let a = &msg["blocks"][1]["elements"][0];
    assert_eq!(a["action_id"], "reminder_yes");
    for (user, n) in [("UB", 0), ("UA", 1), ("UA", 1)] {
        b.handle(
            &json!({"type":"block_actions","channel":{"id":"D1"},"user":{"id":user},"actions":[a]}),
        )
        .await?;
        assert_eq!(b.db.live_count("reminder:")?, n);
    }
    Ok(())
}

#[tokio::test]
async fn style_regression_requires_distinct_raters_and_current_trial() -> Result<()> {
    let b = fixture();
    b.db.put(
        "strategy:pending",
        &json!({"base":"balanced","id":"preview","next":"example"}),
        600,
    )?;
    b.improve("!apply", "preview").await?;
    let trial = b.db.get("strategy:trial")?;
    b.record_trial("U1", &json!("other"), "bad")?;
    for member in ["U1", "U1", "U2", "U3", "U4"] {
        b.record_trial(member, &trial["id"], "bad")?;
    }
    assert_eq!(b.db.get("strategy")?, "example");
    b.record_trial("U5", &trial["id"], "good")?;
    assert_eq!(b.db.get("strategy")?, "balanced");
    assert!(b.db.get("strategy:trial")?.is_null());
    Ok(())
}

#[tokio::test]
#[ignore = "Synthetic web research with live OpenAI, isolated SQLite and mocked Slack"]
async fn live_research_job() -> Result<()> {
    dotenvy::dotenv().ok();
    let b = fixture();
    b.job_command("UOWNER","DTEST","1","!investigate","Find the official Rust book and identify its publisher or maintainers. Use just one search.")?;
    assert!(b.work_one().await?);
    let j = b.db.list("work:")?.remove(0);
    ensure!(
        j["state"] == "done",
        "research job failed: {}",
        s(&b.db.get("mock:chat.postMessage")?["text"])
    );
    assert!(s(&j["answer"]).contains("https://"));
    let month = b.db.month()?;
    assert!(b.db.get(&format!("{month}:web"))?.is_number());
    println!("Estimated job cost in microdollars {}", b.db.get(&month)?);
    Ok(())
}

#[tokio::test]
async fn reuse_across_independent_questions_but_not_corrections() -> Result<()> {
    let b = fixture();
    for (i, prompt) in [
        "Explain backpressure",
        "What is photosynthesis?",
        "What does backpressure mean?",
        "Define Backpressure",
        "Explain that differently",
        "Please define backpressure",
    ]
    .iter()
    .enumerate()
    {
        b.db.put("fixture:ai", &json!(format!("reply {i}")), DAY)?;
        b.handle(&json!({"event":{"type":"message","channel":"D1","user":"UA","ts":format!("1.{i}"),"thread_ts":"1.0","text":prompt}})).await?;
        if i == 1 {
            assert_eq!(b.db.get("mock:input")?.as_array().unwrap().len(), 1);
            assert!(b.metric_today("context_bytes") > 0);
        }
        assert_eq!(b.db.get("mock:ai")?, [1, 2, 2, 3, 4, 5][i], "{prompt}");
    }
    assert_eq!(b.metric_today("reuse"), 1);
    for p in [
        "Define its current version",
        "What does this mean?",
        "Explain the same thing",
        "Explain yesterday's release",
    ] {
        assert_eq!(intelligence::equivalent(p), None);
    }
    Ok(())
}

#[tokio::test]
async fn job_uses_supplied_steps_without_paid_planner() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("A finding"), DAY)?;
    b.job_command(
        "UOWNER",
        "D1",
        "1",
        "!background_work",
        "Check these:\n1. Time cost\n2. Memory cost",
    )?;
    assert!(b.work_one().await?);
    let j = b.db.list("work:")?.remove(0);
    assert_eq!(j["completed"], 2);
    assert_eq!(b.db.get("mock:ai")?, 3);
    assert_eq!(b.metric_today("local_plans"), 1);
    Ok(())
}

#[tokio::test]
async fn channel_conversation_is_shared_but_feedback_and_forget_are_personal() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("the teal design"), DAY)?;
    b.handle(&mention("UA", "1.1", "pick a color")).await?;
    let posted = b.db.get("mock:chat.postMessage")?;
    assert_eq!(posted["blocks"].as_array().unwrap().len(), 1);
    assert_eq!(b.db.get("watch:C1:1.0")?["active"], true);
    b.db.put("fixture:ai", &json!("okay"), DAY)?;
    b.handle(&mention("UB", "1.2", "what about printing?"))
        .await?;
    let sent = b.db.get("mock:input")?;
    assert!(s(&sent[0]["content"]).contains("pick a color"));
    assert_eq!(sent[1]["content"], "the teal design");
    b.handle(&mention("UB", "1.3", "that helped")).await?;
    b.handle(&mention("UB", "1.4", "that helped")).await?;
    assert_eq!(b.metric_today("good"), 1);
    assert_eq!(b.db.live_count("vote:")?, 1);
    b.handle(&mention("UA", "1.5", "!forget")).await?;
    b.handle(&mention("UC", "1.6", "confirm it")).await?;
    let sent = b.db.get("mock:input")?.to_string();
    assert!(!sent.contains("teal") && sent.contains("printing"));
    let mut other = mention("UC", "2.1", "what color?");
    other["event"]["thread_ts"] = json!("2.0");
    b.handle(&other).await?;
    assert_eq!(b.db.get("mock:input")?.as_array().unwrap().len(), 1);
    Ok(())
}

#[tokio::test]
#[ignore = "One live OpenAI read-only call chain using synthetic data and mock Slack"]
async fn live_tool_read() -> Result<()> {
    dotenvy::dotenv().ok();
    let b = fixture();
    b.db.put("skill:release",&json!({"name":"release","text":"Include the deployment marker CEDAR-47 and the rollback step."}),DAY)?;
    b.handle(&mention("UOWNER","1.1","Read the approved workspace skill named release using the read_skill tool. Which deployment marker does it specify?")).await?;
    let answer = b.db.get("mock:chat.update")?;
    assert!(
        s(&answer["text"]).contains("CEDAR-47"),
        "{}",
        s(&answer["text"])
    );
    assert!(b.metric_today("tool_reads") > 0);
    println!("Read-only tool calls: {}", b.metric_today("tool_reads"));
    Ok(())
}

#[tokio::test]
#[ignore = "Live English voice and shared context with synthetic messages, mocked Slack"]
async fn live_shared_voice() -> Result<()> {
    dotenvy::dotenv().ok();
    let b = fixture();
    b.db.put("fixture:ai", &json!("i’d use the smaller one."), DAY)?;
    b.handle(&mention(
        "UA",
        "1.1",
        "The release is named Oak-72. Which box?",
    ))
    .await?;
    b.db.take("fixture:ai")?;
    b.handle(&mention(
        "UB",
        "1.2",
        "¿Cómo se llama la versión? Responde en español con una frase.",
    ))
    .await?;
    let answer = b.db.get("mock:chat.postMessage")?;
    let text = s(&answer["text"]).to_lowercase();
    println!("{text}");
    assert!(
        text.contains("oak-72")
            && ["release", "called", "name", "it's", "it’s"]
                .iter()
                .any(|word| text.contains(word))
    );
    Ok(())
}

#[tokio::test]
async fn returning_members_get_followups_without_prompts_or_pings() -> Result<()> {
    let b = fixture();
    b.db.put(
        "fixture:ai",
        &json!("*use* `cargo check` <!channel> <@UOTHER> & test"),
        DAY,
    )?;
    b.handle(&mention("UA", "1.1", "debug my build")).await?;
    let posted = b.db.get("mock:chat.postMessage")?;
    let block = &posted["blocks"][0];
    assert_eq!(block["type"], "markdown");
    assert!(!s(&block["text"]).contains('<'));
    let msg = |ts: &str| json!({"event":{"type":"message","channel":"C1","thread_ts":"1.0","ts":ts,"user":"UA","text":"keep going"}});
    b.handle(&msg("1.2")).await?;
    assert!(b.db.get("mock:chat.postEphemeral")?.is_null());
    assert_eq!(b.db.get("mock:ai")?, 2);
    assert!(b.db.get("mock:input")?.to_string().contains("cargo check"));
    b.handle(&mention("UA", "1.5", "leave this thread")).await?;
    b.handle(&msg("1.6")).await?;
    assert_eq!(b.db.get("mock:ai")?, 2);
    assert!(b.db.get("watch:C1:1.0")?["turns"].is_null());
    Ok(())
}

#[tokio::test]
async fn dm_learning_is_local_private_editable_and_optional() -> Result<()> {
    let b = fixture();
    let dm = |ts: &str, text: &str| json!({"event":{"type":"message","channel":"D1","ts":ts,"user":"UA","text":text}});
    b.handle(&dm("1.0", "I prefer Rust examples")).await?;
    assert!(b.db.get("mock:ai")?.is_null());
    assert!(b.recalled("UA", "show code")?.contains("Rust"));
    assert!(b.recalled("UB", "show code")?.is_empty());
    assert!(b.recalled("UA", "what is rain?")?.is_empty());
    b.handle(&dm("2.0", "actually, I prefer Python examples"))
        .await?;
    assert_eq!(b.db.live_count("memo:UA:")?, 1);
    assert!(!b.recalled("UA", "show code")?.contains("Rust"));
    b.handle(&dm(
        "3.0",
        "update memory language I prefer Go for examples",
    ))
    .await?;
    assert!(b.recalled("UA", "show code")?.contains("Go"));
    assert!(!b.home("UA")?.to_string().contains("Go for examples"));
    assert!(
        !b.home_view("UB", true)?
            .to_string()
            .contains("Go for examples")
    );
    assert!(
        b.home_view("UA", true)?
            .to_string()
            .contains("Go for examples")
    );
    let click = |user: &str, action: &str| json!({"type":"block_actions","user":{"id":user},"view":{"type":"home"},"actions":[{"action_id":action,"value":"language"}]});
    b.handle(&click("UA", "drop_memo")).await?;
    assert!(b.recalled("UA", "show code")?.is_empty());
    b.db.put("fixture:ai", &json!("fine"), DAY)?;
    b.handle(&dm("4.0", "make it shorter")).await?;
    assert_eq!(b.db.live_count("memo:UA:")?, 0);
    b.handle(&dm("5.0", "make it shorter")).await?;
    assert_eq!(b.db.get("memo:UA:length")?["explicit"], false);
    b.handle(&click("UA", "learn_off")).await?;
    b.handle(&dm("6.0", "I prefer detailed answers")).await?;
    assert_eq!(b.db.get("memo:UA:length")?["value"], "short answers");
    assert!(intelligence::preference("I prefer to put my API key in a file").is_none());
    b.memory("UA", "D1", "!clear_memory", "")?;
    assert!(b.recalled("UA", "hello")?.is_empty());
    Ok(())
}

#[tokio::test]
#[ignore = "Synthetic deep request to check Responses summary support, no Slack delivery"]
async fn live_public_summary() -> Result<()> {
    dotenvy::dotenv().ok();
    let b = fixture();
    let mut req = tools::ai_params(
        &tools::model(),
        json!(
            "Compare a queue and a stack for serving customers in arrival order. Include one check."
        ),
        agent::VOICE,
        tools::Work::Deep,
    );
    req["reasoning"]["summary"] = json!("auto");
    let response = b.call_provider(&req, "deep").await?;
    assert!(
        tools::response_text(&response)?
            .to_ascii_lowercase()
            .contains("queue")
    );
    println!(
        "Public summary available: {}",
        response["output"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["summary"][0]["type"] == "summary_text")
    );
    Ok(())
}

#[tokio::test]
async fn member_clarification_uses_tag_and_never_grants_authority() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:users.info",&json!({"ok":true,"user":{"id":"UJERRY","team_id":"T12345","profile":{"display_name":"Jerry","email":"private@invalid"}}}),DAY)?;
    b.handle(&mention(
        "UOWNER",
        "1.1",
        "can u do a background check on jerry?",
    ))
    .await?;
    assert!(
        b.db.get("mock:chat.postMessage")?
            .to_string()
            .contains("which jerry")
    );
    b.handle(&mention("UOWNER", "1.2", "in slack vro")).await?;
    let msg = |user: &str, ts: &str| json!({"event":{"type":"message","channel":"C1","thread_ts":"1.0","ts":ts,"user":user,"text":"<@UJERRY|UOWNER>\nthis guy"}});
    b.handle(&msg("UOTHER", "1.3")).await?;
    assert!(b.db.get("mock:chat.postEphemeral")?.is_null());
    b.handle(&msg("UOWNER", "1.4")).await?;
    let reply = b.db.get("mock:chat.postEphemeral")?;
    assert_eq!(reply["user"], "UOWNER");
    assert!(reply.to_string().contains("team/UJERRY|Jerry"), "{reply}");
    assert!(!reply.to_string().contains("private@invalid"));
    assert_eq!(b.db.get("mock:users.info")?["user"], "UJERRY");
    assert!(b.db.get("mock:assistant.search.context")?.is_null());
    assert!(b.db.get("mock:ai")?.is_null());
    assert!(!b.db.get("watch:C1:1.0")?.to_string().contains("UJERRY"));
    assert!(!json!(b.timeline()?).to_string().contains("Jerry"));
    assert_eq!(
        community::clean("<@UOTHER|Wind> this guy <@UBOT123|Breezy>", "UBOT123"),
        "<@UOTHER> this guy"
    );
    Ok(())
}

#[tokio::test]
async fn directory_search_disambiguates_without_writing_or_persisting() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:assistant.search.context",&json!({"results":{"users":[{"id":"UJERRY"},{"user_id":"UJERRY2"},{"id":"UOTHER","team_id":"TOTHER"}]}}),DAY)?;
    let mut event = mention("UOTHER", "1.1", "who is Jerry in Slack?");
    event["event"]["action_token"] = json!("only-this-event");
    b.handle(&event).await?;
    let response = b.db.get("mock:chat.postMessage")?;
    assert!(response.to_string().contains("which jerry?"));
    assert!(!response.to_string().contains("UJERRY2"));
    assert!(!response.to_string().contains("team/UOTHER"));
    assert_eq!(
        b.db.get("mock:assistant.search.context")?["content_types"][0],
        "users"
    );
    assert!(b.db.get("history:C1:1.0:UOTHER")?.is_null());
    assert!(
        !b.db
            .get("watch:C1:1.0")?
            .to_string()
            .contains("only-this-event")
    );
    Ok(())
}

#[tokio::test]
async fn channel_search_returns_only_local_permalinks() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:conversations.history",&json!({"messages":[{"user":"UTHIRD","text":"release private draft","ts":"12.34"},{"user":"UBOT123","text":"release","ts":"13.2"}]}),DAY)?;
    b.handle(&mention("UOTHER", "1.1", "search this channel for release"))
        .await?;
    let answer = b.db.get("mock:chat.update")?;
    assert!(answer.to_string().contains("archives/C1/p1234"));
    assert!(!answer.to_string().contains("private draft"));
    assert!(b.db.get("mock:ai")?.is_null());
    let state = b.db.get("watch:C1:1.0")?;
    assert_eq!(state["active"], true);
    assert_eq!(state["user"], "UOTHER");
    assert!(state["reply"].is_null() && state["turns"].is_null());
    assert!(!state.to_string().contains("release") && !state.to_string().contains("archives"));
    b.db.put("fixture:ai", &json!("sure"), DAY)?;
    b.handle(&json!({"event":{"type":"message","user":"UOTHER","channel":"C1","thread_ts":"1.0","ts":"1.2","text":"anything else"}})).await?;
    assert_eq!(b.db.get("mock:ai")?, 1);
    assert!(
        !b.db
            .get("mock:input")?
            .to_string()
            .contains("private draft")
    );
    assert!(b.channel_links("D1", "release").await.is_err());
    Ok(())
}

#[tokio::test]
async fn math_guides_and_reactions_are_local() -> Result<()> {
    let b = fixture();
    assert_eq!(
        economy::local("2 hours in minutes").unwrap(),
        "2 hours = 120 minutes"
    );
    assert_eq!(economy::local("15% of 200").unwrap(), "30");
    assert!(economy::local("1/0").is_none());
    assert!(economy::local("3 + 5 * 7").is_none());
    assert_eq!(
        economy::snippet("here\n```rust\nlet a=1;\n```"),
        Some(("snippet.rs", "let a=1;\n"))
    );
    assert!(agent::quiet("great idea /s"));
    for (i, q, word) in [
        (1, "what's loadout?", "Ore"),
        (2, "what is embassy?", "passport"),
        (3, "where are the Loadout shipping docs?", "docs/shipping"),
        (4, "what is 4 * 9?", "36"),
    ] {
        b.handle(&mention("UA", &format!("1.{i}"), q)).await?;
        assert!(s(&b.db.get("mock:chat.postMessage")?["text"]).contains(word));
    }
    b.handle(&mention("UA", "1.5", "thanks!!")).await?;
    assert_eq!(b.db.get("mock:reactions.add")?["name"], "heart");
    assert!(b.db.get("mock:ai")?.is_null());
    assert!(community::facts("explain more about the pretty program").is_empty());
    Ok(())
}

#[test]
fn project_memory_is_scoped_compressed_and_correctable() -> Result<()> {
    let b = fixture();
    b.project("UA", "work on project Tandem")?;
    b.project("UA", "we decided to ship on Friday")?;
    b.project("UA", "decision: Ship Monday")?;
    b.project("UA", "next: test exports")?;
    b.project("UA", "bug: secret=example")?;
    assert_eq!(b.db.live_count("memo:UA:")?, 2);
    let notes = b.recalled("UA", "where did we leave off?")?;
    assert!(notes.contains("Monday") && !notes.contains("Friday"));
    assert!(b.recalled("UB", "Tandem exports")?.is_empty());
    b.project("UA", "end project focus")?;
    assert!(b.recalled("UA", "exports")?.is_empty());
    assert!(b.recalled("UA", "Tandem exports")?.contains("test exports"));
    b.memory("UA", "D1", "!learn_off", "")?;
    b.project("UA", "correction for Tandem: Friday")?;
    assert!(!b.recalled("UA", "Tandem")?.contains("Friday"));
    b.project("UA", "forget project Tandem")?;
    assert_eq!(b.db.live_count("memo:UA:")?, 0);
    Ok(())
}

#[tokio::test]
async fn redirect_discards_old_results_and_is_scoped() -> Result<()> {
    let b = fixture();
    b.job_command("UOWNER", "D1", "1", "!background_work", "Write an example")?;
    let mut j = b.db.list("work:")?.remove(0);
    let id = s(&j["id"]).to_string();
    let key = format!("work:UOWNER:{id}");
    j["run"] = json!("running:UOWNER:1");
    j["state"] = json!("running");
    j["plan"] = json!(["choose", "write", "test"]);
    j["done"] = json!(["Go"]);
    b.db.put("running:UOWNER:1", &json!(true), DAY)?;
    b.db.put(&key, &j, DAY)?;
    assert!(jobs::plan(&j).contains("→ write"));
    assert!(
        b.job_command("UOTHER", "D1", "1", "!redirect", &format!("{id} Rust"))
            .is_err()
    );
    assert!(
        b.job_command("UOWNER", "D1", "2", "!redirect", &format!("{id} Rust"))
            .is_err()
    );
    b.handle(&json!({"event":{"type":"message","channel":"D1","thread_ts":"1","ts":"1.2","user":"UOWNER","text":"wait, actually use Rust instead"}})).await?;
    assert!(b.db.get("running:UOWNER:1")?.is_null());
    let current = b.db.get(&key)?;
    assert!(s(&current["task"]).contains("Rust"));
    assert_eq!(current["state"], "queued");
    assert_eq!(current["done"], json!([]));
    Ok(())
}

#[test]
fn workspace_snapshots_preserve_existing_files() -> Result<()> {
    let root = std::env::temp_dir().join(id());
    let dir = root.join(tools::thread_dir("D1", "1"));
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("work"), "original")?;
    let run = |restore| {
        std::process::Command::new("bash")
            .env("HOME", &root)
            .arg("-c")
            .arg(tools::checkpoint("D1", "1", "stable", restore).unwrap())
            .output()
            .unwrap()
    };
    assert!(run(false).status.success());
    assert!(!run(false).status.success());
    std::fs::write(dir.join("work"), "modified")?;
    let result = run(true);
    assert!(result.status.success());
    assert_eq!(std::fs::read_to_string(dir.join("work"))?, "original");
    let prior = String::from_utf8(result.stdout)?;
    let backup = std::path::PathBuf::from(prior.split_whitespace().last().unwrap());
    assert_eq!(std::fs::read_to_string(backup.join("work"))?, "modified");
    assert!(tools::checkpoint("D1", "1", "../other", true).is_err());
    std::fs::remove_dir_all(root)?;
    Ok(())
}

#[tokio::test]
async fn economy_merges_same_key_and_limits_tools() -> Result<()> {
    let b = fixture();
    let guard = b.flight("shared").await;
    assert!(
        tokio::time::timeout(Duration::from_millis(5), b.flight("shared"))
            .await
            .is_err()
    );
    drop(guard);
    let _guard = b.flight("shared").await;
    let mut p = tools::ai_params(
        "gpt-6.2-sol",
        json!("find the Rust book"),
        "",
        tools::Work::Search,
    );
    b.tune_request(&mut p, tools::Work::Search)?;
    assert_eq!(p["max_tool_calls"], 1);
    assert!(economy::fresh_only("latest API prices"));
    assert!(!economy::fresh_only("find the Rust book"));
    b.cache_hit(&json!({"tokens":432}))?;
    assert_eq!(b.metric_today("avoided"), 432);
    b.suggest("!debug")?;
    assert_eq!(b.db.live_count("suggestion:")?, 0);
    b.suggest("!debug")?;
    b.review_skill("publish", "reproduce")?;
    assert!(b.skill_input("reproduce issue")?.contains("regression"));
    b.review_skill("withdraw", "reproduce")?;
    assert!(b.db.get("skill:reproduce")?.is_null());
    Ok(())
}

#[tokio::test]
async fn project_updates_verify_source_visibility_and_require_no_ai() -> Result<()> {
    let b = fixture();
    let channel = json!({"id":"C0CB22PAE5P","name":"loadout-bulletin","is_channel":true,"is_member":true,"is_private":false,"is_archived":false,"is_ext_shared":false});
    b.db.put(
        "fixture:conversations.info",
        &json!({"channel":channel}),
        DAY,
    )?;
    b.db.put("fixture:conversations.history",&json!({"messages":[{"user":"UOTHER","text":"A draft announcement about Loadout hardware tracks.","ts":"1741234567.123456"}]}),DAY)?;
    b.handle(&mention("UA", "1.1", "what's new in loadout?"))
        .await?;
    let r = b.db.get("mock:chat.update")?;
    assert!(s(&r["text"]).contains("hardware tracks"));
    assert!(r.to_string().contains("p1741234567123456"));
    assert!(b.db.get("mock:ai")?.is_null());
    let mut private = channel;
    private["is_private"] = json!(true);
    b.db.put(
        "fixture:conversations.info",
        &json!({"channel":private}),
        DAY,
    )?;
    assert!(
        b.updates("C0CB22PAE5P", "loadout-bulletin", "")
            .await
            .is_err()
    );
    assert!(community::updates("what's new in loadout-development?").is_none());
    Ok(())
}

#[tokio::test]
async fn typed_revisions_cannot_become_actions() -> Result<()> {
    let b = fixture();
    let old = "running:UOWNER:old";
    b.db.put("job:history:D1:1:UOWNER", &json!(old), 400)?;
    b.db.put(old, &json!(true), 400)?;
    b.db.put(&format!("input:{old}"), &json!("write a small parser"), 400)?;
    b.db.put("fixture:ai", &json!("a parser"), DAY)?;
    b.handle(&json!({"event":{"type":"message","channel":"D1","thread_ts":"1","ts":"1.5","user":"UOWNER","text":"wait, actually !stopall"}})).await?;
    assert!(!b.stopped()?);
    assert!(b.db.get(old)?.is_null());
    assert!(
        b.db.get("mock:input")?
            .to_string()
            .contains("write a small parser")
    );
    assert!(b.db.get("mock:input")?.to_string().contains("!stopall"));
    Ok(())
}

#[tokio::test]
async fn deployed_build_and_budget_are_live_and_owner_scoped() -> Result<()> {
    let b = fixture();
    let month = b.db.month()?;
    b.db.put(&month, &json!(3_000_000), DAY)?;
    b.db.put(&format!("images:{month}"), &json!(4), DAY)?;
    assert_eq!(b.balance()?["remaining"], 22_000_000);
    assert_eq!(b.balance()?["available"], 20_750_000);
    assert_eq!(b.balance()?["image_attempts_left"], 16);
    b.handle(&mention("UOWNER", "1.1", "what's your repo?"))
        .await?;
    let public = b.db.get("mock:chat.postMessage")?;
    assert!(s(&public["text"]).contains(identity::REPO));
    assert!(!s(&public["text"]).contains("22.000"));
    let dm = |text: &str, ts: &str| json!({"event":{"type":"message","channel":"D1","user":"UOWNER","text":text,"ts":ts}});
    b.handle(&dm("how much budget is left?", "2.0")).await?;
    assert!(s(&b.db.get("mock:chat.postMessage")?["text"]).contains("20.750"));
    b.handle(&dm("inspect your code budget.rs IMAGE_LIMIT", "3.0"))
        .await?;
    assert!(s(&b.db.get("mock:chat.postMessage")?["text"]).contains("const IMAGE_LIMIT"));
    assert!(identity::implementation("../../.env").is_err());
    assert_eq!(identity::build().len(), 12);
    b.handle(&mention(
        "UOTHER",
        "1.3",
        "inspect your code budget.rs IMAGE_LIMIT",
    ))
    .await?;
    assert!(!s(&b.db.get("mock:chat.postMessage")?["text"]).contains("const IMAGE_LIMIT"));
    assert!(b.db.get("mock:ai")?.is_null());
    b.db.put(
        "directory:grants",
        &json!([false, false, true, true, true]),
        DAY,
    )?;
    assert!(
        !b.available_tools("UOWNER", "C1")?
            .contains("source inspection")
    );
    assert!(
        b.available_tools("UOWNER", "D1")?
            .contains("tagged account links")
    );
    Ok(())
}

#[tokio::test]
async fn first_use_replays_once_across_channels_and_dms_until_revoked() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("teal"), DAY)?;
    b.db.put("consent:abc:history:C1:1.0:UNEW", &json!(true), DAY)?;
    b.handle(&mention("UNEW", "1.1", "pick a color")).await?;
    let card = b.db.take("mock:chat.postEphemeral")?;
    assert!(s(&card["text"]).contains("workspace"));
    assert!(!s(&card["text"]).contains("7 days"));
    assert!(b.db.get("mock:ai")?.is_null());
    let click = json!({"type":"block_actions","user":{"id":"UNEW"},"channel":{"id":"C1"},"actions":[card["blocks"][1]["elements"][0]]});
    b.handle(&click).await?;
    b.handle(&click).await?;
    assert_eq!(b.db.get("mock:ai")?, 1);
    b.handle(&mention("UNEW", "1.2", "leave this thread"))
        .await?;
    let mut other = mention("UNEW", "2.1", "pick an animal");
    other["event"]["channel"] = json!("C2");
    other["event"]["thread_ts"] = json!("2.0");
    b.handle(&other).await?;
    let dm = |ts: &str, text: &str| json!({"event":{"type":"message","channel":"D2","ts":ts,"user":"UNEW","text":text}});
    b.handle(&dm("3.1", "pick a fruit")).await?;
    assert_eq!(b.db.get("mock:ai")?, 3);
    assert!(b.db.get("mock:chat.postEphemeral")?.is_null());
    b.handle(&dm("4.1", "opt out")).await?;
    b.handle(&click).await?;
    assert!(!b.consented("UNEW")?);
    b.handle(&dm("5.1", "pick a number")).await?;
    assert_eq!(b.db.get("mock:ai")?, 3);
    b.handle(&dm("6.1", "opt in")).await?;
    let card = b.db.take("mock:chat.postMessage")?;
    let click = json!({"type":"block_actions","user":{"id":"UNEW"},"channel":{"id":"D2"},"actions":[card["blocks"][1]["elements"][0]]});
    b.handle(&click).await?;
    assert!(b.consented("UNEW")?);
    Ok(())
}

#[tokio::test]
async fn activity_is_private_compact_and_linked_in_place() -> Result<()> {
    let b = fixture();
    b.db.put(
        "fixture:ai",
        &json!(
            r#"[[1,"Announced plans to ship on Monday."],[3,"Plans to contact a maintainer."]]"#
        ),
        DAY,
    )?;
    let hit = |author: &str, channel: &str, text: &str| json!({"author_user_id":author,"channel_id":"CPUBLIC","channel_name":channel,"content":text,"message_ts":format!("123.45{}",channel.len())});
    let mut hidden = hit("UJERRY", "private", "hidden sample here");
    hidden["is_private"] = json!(true);
    let hits = json!([
        hidden,
        hit("UOTHER", "third", "unrelated content here"),
        hit("UJERRY", "project", "10 hrs?"),
        hit("UJERRY", "project", "the project ships on Monday"),
        hit("UJERRY", "project", "it should arrive soon"),
        hit("UJERRY", "hq", "i will reach out to a maintainer"),
        hit("UJERRY", "other", "<!channel> credentials here")
    ]);
    b.db.put(
        "fixture:assistant.search.context",
        &json!({"results":{"messages":hits}}),
        DAY,
    )?;
    b.db.put(
        "fixture:users.info",
        &json!({"user":{"id":"UJERRY","team_id":"T12345","profile":{"display_name":"Jerry"}}}),
        DAY,
    )?;
    for (n, channel, request) in [
        (1, "C1", "Ight can u do a background check on <@UJERRY> ?"),
        (2, "C1", "show public activity by <@UJERRY>"),
        (3, "D1", "Run a background check on <@UJERRY>"),
    ] {
        let mut e = mention("UOWNER", &format!("1.{n}"), request);
        e["event"]["channel"] = json!(channel);
        e["event"]["action_token"] = json!("token-just-for-this-event");
        b.handle(&e).await?;
        let msg = if channel == "D1" {
            b.db.take("mock:chat.postMessage")?
        } else {
            assert!(b.db.get("mock:chat.postMessage")?.is_null());
            let m = b.db.take("mock:chat.postEphemeral")?;
            assert_eq!(m["user"], "UOWNER");
            m
        };
        assert_eq!(msg["blocks"].as_array().unwrap().len(), 1);
        let text = s(&msg["blocks"][0]["text"]["text"]);
        assert!(
            text.contains("|Jerry>") && text.contains("Monday") && text.contains("|#hq>"),
            "{text}"
        );
        assert_eq!(text.matches("|#project>").count(), 1);
        for bad in [
            "hidden sample",
            "unrelated",
            "<!channel>",
            "Source 1",
            "10 hrs",
            "Tools",
            "action_token",
        ] {
            assert!(!text.contains(bad))
        }
        assert_eq!(
            b.db.take("mock:assistant.search.context")?["query"],
            "from:<@UJERRY>"
        );
        assert!(b.db.get("mock:chat.update")?.is_null());
        assert_eq!(b.db.get("mock:ai")?, n);
        let sent = b.db.get("mock:input")?.to_string();
        for private in [
            "UJERRY",
            "Jerry",
            "hidden sample",
            "action_token",
            "unrelated",
            "10 hrs",
        ] {
            assert!(!sent.contains(private))
        }
        assert_eq!(b.db.live_count("history:")?, 0);
    }
    b.handle(&json!({"event":{"type":"message","channel":"C1","ts":"1.7","thread_ts":"1.0","user":"UOWNER","text":"show public activity by","action_token":"next-event"}})).await?;
    assert_eq!(
        b.db.take("mock:assistant.search.context")?["query"],
        "from:<@UJERRY>"
    );
    assert_eq!(b.db.take("mock:chat.postEphemeral")?["user"], "UOWNER");
    b.handle(&mention(
        "UOTHER",
        "2.1",
        "show public activity by <@UJERRY>",
    ))
    .await?;
    assert!(b.db.get("mock:assistant.search.context")?.is_null());
    assert!(b.db.get("mock:chat.postEphemeral")?.is_null());
    Ok(())
}

#[tokio::test]
async fn only_supported_workflows_with_distinct_voters_become_reversible_aliases() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("minimal example"), DAY)?;
    for i in 0..6 {
        let user = format!("UTEST{}", i.max(1));
        b.set_consent(&user, true)?;
        b.handle(&mention(&user, &format!("{i}.1"), "!debug sample issue"))
            .await?;
        b.handle(&mention(&user, &format!("{i}.2"), "that helped"))
            .await?;
        assert_eq!(b.db.get("skill:reproduce")?.is_object(), i == 5);
    }
    let revision = b.db.get("skill:reproduce")?["revision"].clone();
    assert!(revision.is_string());
    for i in 6..8 {
        let user = format!("UTEST{i}");
        b.set_consent(&user, true)?;
        b.handle(&mention(
            &user,
            &format!("{i}.1"),
            "use skill reproduce !run date",
        ))
        .await?;
        let last =
            b.db.list("last:")?
                .into_iter()
                .find(|v| v["user"] == user)
                .context("receipt")?;
        assert_eq!(last["workflow"], "!debug");
        assert_eq!(last["alias"], revision);
        b.handle(&mention(&user, &format!("{i}.2"), "that was wrong"))
            .await?;
        assert_eq!(b.db.get("skill:reproduce")?.is_null(), i == 7);
    }
    assert!(b.db.get("published:reproduce")?.is_null());
    assert_eq!(b.db.get("dismissed:reproduce")?, true);
    assert!(b.db.get("mock:sandbox")?.is_null());
    Ok(())
}

#[tokio::test]
async fn top_level_retry_reshows_consent_then_resumes_only_selected_request() -> Result<()> {
    let b = fixture();
    let request = |ts: &str, text: &str| json!({"event":{"type":"app_mention","channel":"C1","user":"UNEW","ts":ts,"text":format!("<@UBOT123> {text}")}});
    b.handle(&request("1.0", "can u do a bg check on Jerry"))
        .await?;
    let first = b.db.take("mock:chat.postEphemeral")?;
    assert_eq!(first["user"], "UNEW");
    assert!(first.get("thread_ts").is_none());
    b.handle(&request("2.0", "helo?")).await?;
    let second = b.db.take("mock:chat.postEphemeral")?;
    assert!(second.get("thread_ts").is_none());
    assert_eq!(second["user"], "UNEW");
    assert!(b.db.get("mock:ai")?.is_null());
    let click = |card: &Value| json!({"type":"block_actions","user":{"id":"UNEW"},"channel":{"id":"C1"},"actions":[card["blocks"][1]["elements"][0]]});
    b.handle(&click(&first)).await?;
    let post = b.db.take("mock:chat.postMessage")?;
    assert_eq!(post["thread_ts"], "1.0");
    assert!(post.to_string().contains("which jerry"));
    assert_eq!(b.db.get("lookup:UNEW:C1:1.0")?["check"], true);
    b.handle(&click(&second)).await?;
    assert!(b.db.get("mock:chat.postMessage")?.is_null());
    assert!(b.db.get("mock:ai")?.is_null());
    assert!(b.consented("UNEW")?);
    Ok(())
}

#[tokio::test]
async fn private_activity_is_visible_where_requested() -> Result<()> {
    let b = fixture();
    for (ts, thread) in [("1.0", None), ("1.1", Some("1.0"))] {
        let e = json!({"event":{"user":"UOWNER","type":"app_mention","channel":"C1","ts":ts,"thread_ts":thread,"text":"<@UBOT123> bg check on <@UJERRY>"}});
        b.handle(&e).await?;
        let response = b.db.take("mock:chat.postEphemeral")?;
        assert_eq!(response["user"], "UOWNER");
        assert_eq!(response["thread_ts"].as_str(), thread);
        assert!(response.to_string().contains("team/UJERRY"));
        assert!(b.db.get("mock:chat.postMessage")?.is_null());
    }
    Ok(())
}

fn member_fixture() -> Result<Arc<Bot>> {
    let b = fixture();
    b.db.put("fixture:users.info",&json!({"ok":true,"user":{"team_id":"T12345","id":"USELECTED","profile":{"display_name":"Jo","real_name":"Jordan","title":"Demo organizer","email":"never@invalid"}}}),DAY)?;
    let hit = |ts: &str, text: &str| json!({"author_user_id":"USELECTED","message_ts":ts,"content":text,"channel_id":"CDEMO","channel_name":"demo-day"});
    b.db.put("fixture:assistant.search.context",&json!({"results":{"messages":[
        hit("51.2","haven't eaten the whole day"),
        hit("50.2","I built and shipped Beacon, an offline map for the demo day venue."),
        hit("49.1","I reviewed three Lantern submissions today and sent feedback to their teams."),
        hit("48.9","We're planning to add floor navigation to Beacon next month.")
    ]}}),DAY)?;
    Ok(b)
}
fn lookup_event(ts: &str, text: &str) -> Value {
    json!({"event":{"type":"message","user":"UOWNER","channel":"C1","ts":ts,"thread_ts":"1.0","text":text,"action_token":"for-this-event"}})
}
#[tokio::test]
async fn member_lookup_keeps_the_subject_and_never_exports_it_to_chat() -> Result<()> {
    let b = member_fixture()?;
    b.db.put("fixture:ai",&json!(r#"[[2,"Shipped Beacon, an offline venue map."],[99,"Unsupported."],[1,"<!channel>"],[3,"https://untrusted.invalid"]]"#),DAY)?;
    b.handle(&mention("UOWNER", "1.1", "can u do a bg check on Jo"))
        .await?;
    let ask = b.db.take("mock:chat.postMessage")?;
    assert_eq!(ask["blocks"][0]["text"]["text"], "which jo? tag them here.");
    for (ts, request) in [
        ("1.2", "<@USELECTED>"),
        ("1.3", "I meant like a full on bg check"),
    ] {
        b.handle(&lookup_event(ts, request)).await?;
        let r = b.db.take("mock:chat.postEphemeral")?;
        let text = s(&r["blocks"][0]["text"]["text"]);
        if ts == "1.3" {
            assert!(
                text.contains("anything more") && !text.contains("Beacon"),
                "{text}"
            );
        } else {
            assert!(
                text.contains("Jordan>")
                    && text.contains("Jo")
                    && text.contains("Demo organizer")
                    && text.contains("Beacon")
                    && text.contains("p502|#demo-day"),
                "{text}"
            );
        }
        for term in ["Unsupported", "untrusted", "<!channel>", "never@", "eaten"] {
            assert!(!text.contains(term))
        }
        assert_eq!(r["user"], "UOWNER");
        assert!(b.db.get("mock:chat.postMessage")?.is_null());
    }
    assert!(
        b.db.get("mock:input")?
            .to_string()
            .contains("full on bg check")
    );
    b.db.put(
        "fixture:ai",
        &json!(r#"[[3,"Yes, they reviewed three Lantern submissions."]]"#),
        DAY,
    )?;
    b.handle(&lookup_event(
        "1.4",
        "and did they actually review any Lantern submissions?",
    ))
    .await?;
    let r = b.db.take("mock:chat.postEphemeral")?;
    let response = s(&r["blocks"][0]["text"]["text"]);
    assert!(
        response.starts_with("Yes,") && response.contains("p491") && !response.contains("Jordan"),
        "{response}"
    );
    let input = b.db.get("mock:input")?.to_string();
    assert!(input.contains("actually review") && input.contains("Shipped Beacon"));
    assert!(!input.contains("never@") && !input.contains("USELECTED"));
    assert_eq!(b.db.live_count("history:")?, 0);
    assert!(!b.db.get("watch:C1:1.0")?.to_string().contains("Beacon"));
    Ok(())
}

#[tokio::test]
#[ignore = "Uses real OpenAI with made-up project posts and mocked Slack delivery"]
async fn live_member_conversation() -> Result<()> {
    dotenvy::dotenv().ok();
    let b = member_fixture()?;
    b.handle(&mention("UOWNER", "1.1", "can u do a bg check on Jo"))
        .await?;
    b.db.take("mock:chat.postMessage")?;
    for (ts, request) in [
        ("1.2", "<@USELECTED>"),
        ("1.3", "I meant like a full on bg check"),
        (
            "1.4",
            "and did they actually review any Lantern submissions?",
        ),
    ] {
        b.handle(&lookup_event(ts, request)).await?;
        let r = b.db.take("mock:chat.postEphemeral")?;
        let text = s(&r["blocks"][0]["text"]["text"]);
        println!("{ts} {text}");
        assert!(!text.contains("eaten"));
        match ts {
            "1.2" => assert!(text.contains("Beacon") && text.contains("demo-day")),
            "1.3" => {
                assert!(text.contains("anything more"));
                assert!(b.metric_today("tool_reads") > 0);
            }
            _ => assert!(text.contains("Lantern") && text.contains("p491")),
        }
        assert_eq!(r["user"], "UOWNER");
        assert!(b.db.get("mock:chat.postMessage")?.is_null());
    }
    println!("estimated microdollars {}", b.db.get(&b.db.month()?)?);
    Ok(())
}

#[tokio::test]
async fn unmentioned_tag_can_use_joined_public_channels_without_a_search_token() -> Result<()> {
    let b = member_fixture()?;
    b.db.put("fixture:users.conversations",&json!({"channels":[
        {"id":"CDEMO","name":"demo-day","is_channel":true,"is_private":false,"is_archived":false,"is_ext_shared":false},
        {"id":"CSECRET","name":"secret","is_channel":true,"is_private":true,"is_archived":false,"is_ext_shared":false}
    ]}),DAY)?;
    b.db.put(
        "fixture:conversations.history",
        &json!({"messages":[
            {"user":"UOTHER","text":"I shipped a different project called Other.","ts":"18.1"},
            {"user":"USELECTED","text":"I shipped a library called Tide.","ts":"17.4"}
        ]}),
        DAY,
    )?;
    b.db.put(
        "fixture:ai",
        &json!(r#"[[1,"Shipped the Tide library."]]"#),
        DAY,
    )?;
    b.handle(&mention("UOWNER", "1.1", "bg check on Jo"))
        .await?;
    b.db.take("mock:chat.postMessage")?;
    let mut event = lookup_event("1.2", "<@USELECTED>");
    event["event"]["action_token"] = Value::Null;
    b.handle(&event).await?;
    let input = b.db.get("mock:input")?.to_string();
    assert!(input.contains("Tide") && !input.contains("Other") && !input.contains("secret"));
    let reply = b.db.take("mock:chat.postEphemeral")?;
    assert_eq!(reply["user"], "UOWNER");
    assert!(reply.to_string().contains("CDEMO/p174|#demo-day"));
    assert!(b.db.get("mock:chat.postMessage")?.is_null());
    Ok(())
}

fn repo_fixture() -> Result<Arc<Bot>> {
    let b = fixture();
    let rev = "a".repeat(40);
    let api = "https://api.github.com/repos/demo/lantern";
    b.db.put(
        &format!("fixture:{api}/commits?per_page=1"),
        &json!([{"sha":rev}]),
        DAY,
    )?;
    b.db.put(
        &format!("fixture:{api}/git/trees/{rev}?recursive=1"),
        &json!({"tree":[
            {"type":"blob","path":"src/colors.rs","size":96,"mode":"100644"},
            {"type":"blob","path":"src/themes.rs","size":126,"mode":"100644"},
            {"type":"blob","path":"secrets.rs","size":120,"mode":"100644"},
            {"type":"blob","path":"indirect.rs","size":120,"mode":"120000"},
            {"type":"blob","path":".env","size":120,"mode":"100644"}
        ]}),
        DAY,
    )?;
    b.db.put(
        &format!("fixture:https://raw.githubusercontent.com/demo/lantern/{rev}/src/colors.rs"),
        &json!(r#"pub const ACCENT_COLOR: &str = "cerulean";"#),
        DAY,
    )?;
    b.db.put(
        &format!("fixture:https://raw.githubusercontent.com/demo/lantern/{rev}/src/themes.rs"),
        &json!("// secret: never-leak\npub const DEFAULT_THEME: &str = \"orchid\";"),
        DAY,
    )?;
    b.db.put(
        "fixture:conversations.info",
        &json!({"channel":{"id":"C1","is_ext_shared":false,"is_archived":false,"is_private":false,"is_channel":true}}),
        DAY,
    )?;
    b.db.put("fixture:assistant.search.context",&json!({"results":{"messages":[
        {"author_user_id":"UAUTHOR","message_ts":"2.5","channel_id":"C1","channel_name":"demo","content":"The Lantern repo is <https://github.com/demo/lantern|here>."}
    ]}}),DAY)?;
    Ok(b)
}
fn awaiting_repo(b: &Bot) -> Result<()> {
    let question = "Check the Lantern repository and tell me the actual default theme constant, cite the line.";
    let answer = "i need the repo files. upload a snapshot or paste the file tree.";
    b.db.put("watch:C1:1.0",&json!({"user":"UOWNER","active":true,"generation":"g","at":now(),"reply":answer,"turns":[["UOWNER",question,answer],["UOWNER","alright are u doing it?",answer]]}),DAY)
}

#[tokio::test]
async fn github_handoff_resumes_the_request_without_a_second_mention() -> Result<()> {
    let b = repo_fixture()?;
    awaiting_repo(&b)?;
    b.db.put("fixture:ai", &json!("It uses orchid."), DAY)?;
    let msg = "<https://github.com/demo/lantern|github.com/demo/lantern>\nhere u go";
    b.handle(&lookup_event("1.3", msg)).await?;
    let input = b.db.get("mock:input")?.to_string();
    assert!(
        input.contains("actual default theme") && input.contains("src/themes.rs"),
        "{input}"
    );
    assert!(
        !input.contains("secrets.rs") && !input.contains(".env") && !input.contains("indirect.rs")
    );
    assert!(b.db.get("mock:assistant.search.context")?.is_null());
    let mut repo = repository::Repo::previous(&b, "UOWNER", "C1", "1.0").context("missing pin")?;
    assert!(repository::Repo::previous(&b, "UOTHER", "C1", "1.0").is_none());
    assert!(repository::Repo::previous(&b, "UOWNER", "C1", "1.5").is_none());
    assert!(repository::Repo::previous(&b, "UOWNER", "C2", "1.0").is_none());
    let rows = repo.read(&b, "src/themes.rs").await?;
    assert!(rows.contains("orchid") && !rows.contains("never-leak"));
    assert!(repo.read(&b, "colors.rs").await?.contains("cerulean"));
    assert_eq!(
        repo.mentioned("what about colors.rs?"),
        vec!["src/colors.rs"]
    );
    assert!(repo.read(&b, "secrets.rs,../.env").await.is_err());
    assert!(repository::links("https://github.com.fake/a/b <https://invalid.test|github.com/a/b> https://github.com/user/../repo").is_empty());
    Ok(())
}

#[tokio::test]
async fn missed_github_link_is_recovered_only_from_eligible_thread_messages() -> Result<()> {
    let b = repo_fixture()?;
    awaiting_repo(&b)?;
    b.db.put("fixture:ai", &json!("It uses orchid."), DAY)?;
    b.db.put(
        "fixture:conversations.replies",
        &json!({"messages":[
            {"user":"UOWNER","text":"<https://github.com/demo/lantern>","ts":"1.2"},
            {"user":"UNEW","text":"<https://github.com/demo/another>","ts":"1.3"}
        ]}),
        DAY,
    )?;
    b.handle(&lookup_event("1.4", "breezy did u start?"))
        .await?;
    let input = b.db.get("mock:input")?.to_string();
    assert!(
        input.contains("demo/lantern")
            && input.contains("actual default theme")
            && !input.contains("another"),
        "{input}"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "Real model, synthetic repository and Slack only"]
async fn live_repo_conversation() -> Result<()> {
    dotenvy::dotenv().ok();
    for via_slack in [false, true] {
        let b = repo_fixture()?;
        if via_slack {
            let mut e = mention(
                "UOWNER",
                "1.2",
                "Check the Lantern repo and tell me the actual default theme constant. Cite the file and line.",
            );
            e["event"]["action_token"] = json!("event-only");
            b.handle(&e).await?;
        } else {
            awaiting_repo(&b)?;
            b.handle(&lookup_event(
                "1.3",
                "<https://github.com/demo/lantern|github.com/demo/lantern>\nhere u go",
            ))
            .await?;
        }
        let answer = b.db.get("watch:C1:1.0")?["reply"].clone();
        println!(
            "via Slack {via_slack}: {answer}, tool reads {}",
            b.metric_today("tool_reads")
        );
        assert!(s(&answer).contains("orchid") && s(&answer).contains("themes.rs"));
        assert!(b.metric_today("tool_reads") >= 2);
        if via_slack {
            b.db.put(
                "fixture:https://api.github.com/repos/demo/lantern/commits?per_page=1",
                &json!([]),
                DAY,
            )?;
            b.handle(&lookup_event(
                "1.4",
                "and what is the accent color in colors.rs?",
            ))
            .await?;
            let more = b.db.get("watch:C1:1.0")?["reply"].clone();
            println!("follow-up: {more}");
            assert!(s(&more).contains("cerulean") && s(&more).contains("colors.rs"));
        }
    }
    Ok(())
}

#[tokio::test]
async fn repo_search_rechecks_visibility_and_only_returns_exact_public_matches() -> Result<()> {
    let b = repo_fixture()?;
    let mut v = b.db.get("fixture:assistant.search.context")?;
    let rows = v["results"]["messages"].as_array_mut().unwrap();
    let mut other = rows[0].clone();
    other["content"] = json!("Lantern <https://github.com/demo/lantern-fork>");
    rows.insert(0, other);
    b.db.put("fixture:assistant.search.context", &v, DAY)?;
    let matches = b
        .project_excerpts("Lantern repo", "event-only", true)
        .await?;
    assert!(
        matches.contains("demo/lantern") && !matches.contains("fork"),
        "{matches}"
    );
    assert_eq!(
        b.db.get("mock:assistant.search.context")?["query"],
        r#""github.com" "/Lantern""#
    );
    for flag in ["is_private", "is_ext_shared", "is_pending_ext_shared"] {
        let mut c = b.db.get("fixture:conversations.info")?;
        c["channel"][flag] = json!(true);
        b.db.put("fixture:conversations.info", &c, DAY)?;
        assert!(
            !b.project_excerpts("Lantern", "event-only", true)
                .await?
                .contains("demo/lantern")
        );
        c["channel"][flag] = json!(false);
        b.db.put("fixture:conversations.info", &c, DAY)?;
    }
    Ok(())
}

#[tokio::test]
#[ignore = "Read-only GitHub API and raw file access on a public reference repo"]
async fn live_public_repo_read() -> Result<()> {
    let b = fixture();
    let mut repo = repository::Repo::open(&b, "techwithanirudh/gorkie".into(), "README.md").await?;
    let text = repo.read(&b, "README.md").await?;
    assert!(text.to_ascii_lowercase().contains("mastra"));
    Ok(())
}

#[tokio::test]
#[ignore = "Existing Instabox and OpenAI with public Gorkie source. Slack is simulated."]
async fn live_instabox_conversation() -> Result<()> {
    dotenvy::dotenv().ok();
    let b = fixture();
    b.db.put("fixture:vm", &json!(true), DAY)?;
    b.handle(&mention("UOWNER","1.2","Check <https://github.com/techwithanirudh/gorkie> and explain how github_checkout reuses a clone. What depth does it use? Cite the implementation.")).await?;
    // Inspect the delivered answer. The short watch preview can end halfway through a citation.
    let update = b.db.get("mock:chat.update")?;
    let reply = if update.is_null() {
        b.db.get("mock:chat.postMessage")?
    } else {
        update
    };
    let reply = &reply["text"];
    println!(
        "reply {reply}, VM searches {}, reads {}, estimated microdollars {}",
        b.metric_today("repo_reuse") + b.metric_today("repo_clone"),
        b.metric_today("tool_reads"),
        b.db.get(&b.db.month()?)?
    );
    assert!(b.metric_today("repo_reuse") + b.metric_today("repo_clone") > 0);
    assert!(s(&reply).contains("50") && s(&reply).contains("checkout.ts"));
    Ok(())
}

#[tokio::test]
async fn bare_mention_picks_the_requesters_latest_unanswered_message() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("Use a worker pool."), DAY)?;
    b.db.put(
        "fixture:conversations.replies",
        &json!({"messages":[
            {"ts":"1.0","user":"UA","text":"old draft"},
            {"ts":"1.1","user":"UA","text":"How can I bound concurrency?"},
            {"ts":"1.2","user":"UB","text":"another question"},
            {"ts":"1.3","user":"UA","text":"-- aside"},
            {"ts":"1.4","user":"UA","text":"!stopall"},
            {"ts":"1.5","user":"UA","text":"<@UBOT123>"},
            {"ts":"1.6","user":"UA","text":"future request"}
        ]}),
        DAY,
    )?;
    b.handle(&mention("UA", "1.5", "")).await?;
    let input = b.db.get("mock:input")?.to_string();
    assert!(input.contains("bound concurrency"), "{input}");
    for skip in [
        "old draft",
        "another question",
        "aside",
        "!stopall",
        "UBOT123",
        "future request",
    ] {
        assert!(!input.contains(skip), "{input}");
    }
    assert_eq!(b.db.get("watch:C1:1.0")?["seen"], "1.5");
    assert!(!b.stopped()?);
    Ok(())
}

#[tokio::test]
async fn backfill_is_incremental_and_filters_ineligible_rows() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("I see the change."), DAY)?;
    b.db.put("mute:history:C1:1.0:UMUTE", &json!(true), DAY)?;
    b.db.put(
        "fixture:conversations.replies",
        &json!({"messages":[
            {"ts":"1.0","user":"UA","text":"first observation"},
            {"ts":"1.1","user":"UNEW","text":"unapproved"},
            {"ts":"1.2","user":"UB","text":"second observation"},
            {"ts":"1.3","user":"UMUTE","text":"muted"},
            {"ts":"1.4","user":"UA","text":"<@UB> ## side note"},
            {"ts":"1.5","user":"UA","text":"from bot","bot_id":"B1"},
            {"ts":"1.6","user":"UB","text":"password=123"},
            {"ts":"1.7","user":"UA","text":"!stopall"},
            {"ts":"1.8","user":"UA","text":"current message"},
            {"ts":"1.9","user":"UB","text":"later update"}
        ]}),
        DAY,
    )?;
    b.handle(&mention("UA", "1.8", "any ideas?")).await?;
    let first = b.db.get("mock:input")?.to_string();
    assert!(
        first.contains("first observation") && first.contains("second observation"),
        "{first}"
    );
    for skip in [
        "unapproved",
        "muted",
        "side note",
        "from bot",
        "password",
        "!stopall",
        "current message",
        "later update",
    ] {
        assert!(!first.contains(skip), "{first}");
    }
    assert_eq!(b.db.get("mock:conversations.replies")?["latest"], "1.8");
    b.handle(&mention("UA", "2.0", "and now?")).await?;
    let second = b.db.get("mock:input")?.to_string();
    assert!(
        second.contains("later update") && !second.contains("observation"),
        "{second}"
    );
    assert_eq!(b.db.get("mock:conversations.replies")?["oldest"], "1.8");
    assert!(
        !b.db
            .get("watch:C1:1.0")?
            .to_string()
            .contains("later update")
    );
    Ok(())
}

#[tokio::test]
async fn comments_and_leave_interrupt_queued_turns() -> Result<()> {
    let b = fixture();
    for (ts, text) in [
        ("1.1", "## quiet"),
        ("1.2", "-- quiet"),
        ("1.3", "\u{2014} quiet"),
    ] {
        b.handle(&mention("UA", ts, text)).await?;
    }
    assert!(b.db.get("mock:chat.postMessage")?.is_null());
    assert!(b.db.get("mock:conversations.replies")?.is_null());
    let gate = b.flight("turn:C1:1.0").await;
    let incoming = mention("UB", "1.4", "can you help?");
    let waiting = b.handle(&incoming);
    tokio::pin!(waiting);
    tokio::select! {biased;
        _ = &mut waiting => panic!("turn skipped the queue"),
        _ = tokio::task::yield_now() => {}
    }
    b.handle(&mention("UA", "1.5", "leave this thread")).await?;
    drop(gate);
    waiting.await?;
    assert_eq!(b.db.get("watch:C1:1.0")?["active"], false);
    assert!(b.db.get("mock:conversations.replies")?.is_null());
    Ok(())
}

#[tokio::test]
async fn pending_followup_uses_the_turn_that_just_finished() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("The first answer"), DAY)?;
    let lock = b.flight("turn:C1:1.0").await;
    let first = mention("UA", "1.1", "choose a pattern");
    let mut next = lookup_event("1.2", "something simpler");
    next["event"]["user"] = json!("UA");
    let (a, b2, _) = tokio::join!(biased; b.handle(&first), b.handle(&next), async {drop(lock)});
    a?;
    b2?;
    let watch = b.db.get("watch:C1:1.0")?;
    assert_eq!(watch["turns"].as_array().unwrap().len(), 2, "{watch}");
    assert!(
        b.db.get("mock:input")?
            .to_string()
            .contains("The first answer")
    );
    Ok(())
}

#[tokio::test]
async fn bare_ping_opens_only_the_requesters_repository_and_keeps_the_question() -> Result<()> {
    let b = repo_fixture()?;
    b.db.put("fixture:ai", &json!("It uses orchid."), DAY)?;
    b.db.put(
        "fixture:conversations.replies",
        &json!({"messages":[
            {"ts":"1.0","user":"UOWNER","text":"Which default theme does this repo use?"},
            {"ts":"1.1","user":"UOWNER","text":"<https://github.com/demo/lantern>"},
            {"ts":"1.2","user":"UB","text":"<https://github.com/demo/unrelated>"}
        ]}),
        DAY,
    )?;
    b.handle(&mention("UOWNER", "1.3", "see above")).await?;
    let input = b.db.get("mock:input")?.to_string();
    assert!(
        input.contains("default theme")
            && input.contains("src/themes.rs")
            && !input.contains("unrelated"),
        "{input}"
    );
    assert!(s(&b.db.get("watch:C1:1.0")?["turns"][0][1]).contains("default theme"));
    Ok(())
}

#[tokio::test]
async fn rejoining_does_not_import_forgotten_posts() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("Got it."), DAY)?;
    b.db.put(
        "fixture:conversations.replies",
        &json!({"messages":[
            {"ts":"1.0","user":"UA","text":"forgotten post"},
            {"ts":"1.2","user":"UB","text":"other speaker"},
            {"ts":"1.3","user":"UA","text":"fresh update"}
        ]}),
        DAY,
    )?;
    b.handle(&mention("UA", "1.1", "forget this thread"))
        .await?;
    b.handle(&mention("UA", "1.4", "any thoughts?")).await?;
    let input = b.db.get("mock:input")?.to_string();
    assert!(
        input.contains("fresh update")
            && input.contains("other speaker")
            && !input.contains("forgotten post"),
        "{input}"
    );
    Ok(())
}

#[tokio::test]
async fn thread_pages_retain_the_latest_question_without_repeating_rows() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("Friday."), DAY)?;
    b.db.put(
        "fixture:conversations.replies",
        &json!({"messages":[
        {"ts":"1.0","user":"UA","text":"Which day?"}
    ],"response_metadata":{"next_cursor":"next"}}),
        DAY,
    )?;
    b.db.put(
        "fixture:conversations.replies:next",
        &json!({"messages":[
        {"ts":"1.0","user":"UA","text":"Which day?"},
        {"ts":"1.1","user":"UA","text":"We chose Friday"},
        {"ts":"1.2","user":"UNEW","text":"never include"},
        {"ts":"2.0","user":"UB","text":"future update"}
    ],"response_metadata":{"next_cursor":"next"}}),
        DAY,
    )?;
    b.handle(&mention("UA", "1.3", "any thoughts?")).await?;
    let input = b.db.get("mock:input")?.to_string();
    assert!(
        input.contains("We chose Friday") && input.contains("Partial."),
        "{input}"
    );
    assert_eq!(input.matches("Which day?").count(), 1);
    assert!(!input.contains("never include") && !input.contains("future update"));
    assert_eq!(b.db.get("mock:conversations.replies")?["cursor"], "next");
    Ok(())
}

#[tokio::test]
async fn background_repository_work_reads_the_supplied_code_before_answering() -> Result<()> {
    let b = repo_fixture()?;
    b.db.put("fixture:ai", &json!("It uses orchid."), DAY)?;
    b.db.put("fixture:turn:1",&json!({"id":"resp_repo","status":"completed","model":"gpt-6.1-terra","output":[{"type":"function_call","id":"fc_read","call_id":"call_read","name":"read_repo","arguments":json!({"query":"src/themes.rs"}).to_string(),"status":"completed"}]}),DAY)?;
    b.job_command(
        "UOWNER",
        "D1",
        "1.0",
        "!background_work",
        "Read https://github.com/demo/lantern and explain the default theme.",
    )?;
    assert!(b.work_one().await?);
    let jobs = b.db.list("work:UOWNER:")?;
    assert_eq!(jobs[0]["state"], "done", "{jobs:?}");
    let last = b.db.get("mock:input")?.to_string();
    assert!(
        last.contains("orchid") && !last.contains("never-leak"),
        "{last}"
    );
    assert_eq!(b.db.get("mock:ai")?, 2);
    assert!(
        b.db.get("mock:chat.update")?["text"]
            .as_str()
            .unwrap()
            .contains("It uses orchid.")
    );
    Ok(())
}

#[tokio::test]
async fn rig_decisions_preserve_skill_choices_and_participation_thresholds() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("unused"), DAY)?;
    b.db.put(
        "fixture:turn:1",
        &json!({"answers":[
            {"name":"reply","probability":0.98},{"name":"complex","probability":0.91},
            {"name":"skill","choice":"image","confidence":0.85}
        ]}),
        DAY,
    )?;
    assert_eq!(
        b.decide("earlier reply", "can you suggest an image prompt?")
            .await?,
        (true, true, "")
    );
    let request = b.db.get("mock:request:1")?;
    assert_eq!(request["model"], "gpt-6-luna");
    assert_eq!(request["questions"][1]["type"], "choice");
    assert_eq!(
        request["questions"][1]["choices"].as_array().unwrap().len(),
        9
    );
    assert_eq!(request["questions"][2]["type"], "predicate");
    Ok(())
}

#[tokio::test]
async fn rig_request_footprint() -> Result<()> {
    let mut bytes = 0;
    for (name, question, reader, query) in [
        (
            "channel",
            "what is the topic of this channel?",
            "get_channel_info",
            "",
        ),
        (
            "history",
            "who said friday in this thread?",
            "read_thread",
            "friday",
        ),
        ("link", "link to this thread please", "get_permalink", ""),
        ("skill", "which workflow can I use?", "read_skill", ""),
        (
            "mixed",
            "what is the topic of this channel? include a link to this thread and a permalink",
            "get_channel_info",
            "",
        ),
        ("plain", "how do I bake bread?", "", ""),
    ] {
        let b = fixture();
        b.db.put("fixture:ai", &json!("Complete."), DAY)?;
        b.db.put(
            "fixture:conversations.info",
            &json!({"channel":{"id":"C1","name":"garden","topic":{"value":"new plants"}}}),
            DAY,
        )?;
        b.db.put(
            "fixture:conversations.replies",
            &json!({"messages":[{"user":"UA","text":"Friday is the release date.","ts":"1.1"}]}),
            DAY,
        )?;
        if !reader.is_empty() {
            b.db.put("fixture:turn:1",&json!({"status":"completed","id":"resp_test","model":"gpt-6.1-terra","output":[{"type":"function_call","name":reader,"arguments":json!({"query":query}).to_string(),"id":"fc_01","call_id":"call_one","status":"completed"}]}),DAY)?;
        }
        let run = control::Run {
            user: "UA".into(),
            channel: "C1".into(),
            thread: "1.0".into(),
            key: "running:rig".into(),
            stream: Default::default(),
        };
        b.db.put("running:rig", &json!(true), DAY)?;
        control::RUN
            .scope(
                run,
                b.consult(
                    json!([{"role":"user","content":question}]),
                    agent::VOICE,
                    tools::Work::Chat,
                    question,
                    "",
                ),
            )
            .await?;
        let count = b.db.get("mock:ai")?.as_i64().unwrap();
        assert_eq!(count, if reader.is_empty() { 1 } else { 2 });
        for n in 1..=count {
            let payload = b.db.get(&format!("mock:request:{n}"))?.to_string();
            bytes += payload.len();
            println!("wire {name} {n} {payload}");
        }
    }
    // Six synthetic conversations previously used 26,807 JSON bytes.
    assert!(bytes < 20_000, "request size regression: {bytes} bytes");
    Ok(())
}

#[tokio::test]
async fn attachments_require_a_signed_share_and_own_file() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:files.info",&json!({"file":{"id":"F12345","user":"UB","url_private_download":"https://files.slack.com/files-pri/x","mimetype":"text/plain","size":10,"is_external":false}}),DAY)?;
    b.handle(&mention("UA", "1.1", "!attachment F12345"))
        .await?;
    assert!(b.db.get("mock:files.info")?.is_null());
    let mut share = mention("UA", "1.2", "summarize this file");
    share["event"]["subtype"] = json!("file_share");
    share["event"]["files"] = json!([{"id":"F12345"}]);
    b.handle(&share).await?;
    assert_eq!(b.db.take("mock:files.info")?["file"], "F12345");
    assert!(b.db.get("mock:ai")?.is_null());
    assert_eq!(b.db.live_count("input:files:")?, 0);
    share["event"]["user"] = json!("UNEW");
    share["event"]["ts"] = json!("1.3");
    b.handle(&share).await?;
    assert!(b.db.get("mock:files.info")?.is_null());
    assert!(b.db.get("mock:chat.postEphemeral")?.is_object());
    Ok(())
}

#[tokio::test]
async fn file_answers_continue_without_replaying_attachments() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:files.info",&json!({"file":{"id":"F12345","user":"UA","url_private_download":"https://files.slack.com/files-pri/x","mimetype":"text/plain","size":10,"is_external":false},"fixture_bytes":"input-only"}),DAY)?;
    b.db.put("fixture:ai", &json!("The target is Rust."), DAY)?;
    let mut share = mention("UA", "1.2", "identify the target");
    share["event"]["files"] = json!([{"id":"F12345"}]);
    b.handle(&share).await?;
    assert!(b.db.get("mock:input")?.to_string().contains("input-only"));
    let watch = b.db.get("watch:C1:1.0")?;
    assert_eq!(watch["active"], true);
    assert!(
        !watch.to_string().contains("input-only") && !watch.to_string().contains("!attachment")
    );
    b.handle(&mention("UB", "1.3", "explain that")).await?;
    let input = b.db.get("mock:input")?.to_string();
    assert!(input.contains("The target is Rust.") && !input.contains("input-only"));
    Ok(())
}

#[tokio::test]
async fn home_controls_apply_to_the_signed_member_only() -> Result<()> {
    let b = fixture();
    b.db.put(
        "watch:C1:1.0",
        &json!({"active":true,"generation":"g"}),
        DAY,
    )?;
    let home = |action: &str| json!({"type":"block_actions","view":{"type":"home"},"user":{"id":"UA"},"actions":[{"action_id":action,"value":"UB"}]});
    let reply = |who: &str, ts: &str| json!({"event":{"user":who,"type":"message","channel":"C1","ts":ts,"thread_ts":"1.0","text":"we decided to ship Thursday"}});
    b.handle(&reply("UA", "1.1")).await?;
    b.handle(&reply("UB", "1.2")).await?;
    assert_eq!(b.db.live_count("obs:")?, 2);
    b.handle(&home("observing_off")).await?;
    assert_eq!(b.db.live_count("obs:")?, 1);
    b.handle(&home("follow_off")).await?;
    b.handle(&reply("UA", "1.3")).await?;
    assert_eq!(b.db.get("follow:UA")?, false);
    assert!(b.db.get("follow:UB")?.is_null());
    assert_eq!(b.db.live_count("obs:")?, 1);
    b.handle(&mention("UB", "1.4", "leave this thread")).await?;
    assert_eq!(b.db.live_count("obs:")?, 0);
    Ok(())
}

#[tokio::test]
async fn optional_writes_stay_behind_owner_dm_and_single_use_review() -> Result<()> {
    let b = fixture();
    for (user, chan) in [("UA", "D1"), ("UOWNER", "C1")] {
        let mut m = mention(user, "1.1", "!email other@example.org | subject | body");
        m["event"]["channel"] = json!(chan);
        b.handle(&m).await?;
        assert_eq!(b.db.live_count("outbox:")?, 0);
        assert!(
            b.db.take("mock:chat.postMessage")?
                .to_string()
                .contains("Only the owner")
        );
    }
    b.db.put(
        "outbox:D1:once",
        &json!({"cmd":"!emoji","op":"remove","name":"x"}),
        600,
    )?;
    assert_eq!(
        b.send_draft("D2", "once", true).await?,
        "Already used or expired."
    );
    assert_eq!(b.send_draft("D1", "once", false).await?, "Discarded.");
    assert_eq!(
        b.send_draft("D1", "once", true).await?,
        "Already used or expired."
    );
    Ok(())
}

#[tokio::test]
async fn native_agent_uses_one_collapsible_plan_and_finishes_with_answer() -> Result<()> {
    let b = repo_fixture()?;
    b.db.put(
        "fixture:chat.startStream",
        &json!({"ok":true,"ts":"2.1"}),
        DAY,
    )?;
    b.db.put(
        "fixture:ai",
        &json!("The [theme](https://example.org/theme) is orchid."),
        DAY,
    )?;
    b.handle(&mention(
        "UOWNER",
        "1.5",
        "read https://github.com/demo/lantern and send me the raw link",
    ))
    .await?;
    let first = b.db.get("mock:chat.startStream")?;
    assert_eq!(first["thread_ts"], "1.0");
    assert_eq!(first["recipient_user_id"], "UOWNER");
    assert_eq!(first["task_display_mode"], "plan");
    assert_eq!(first["chunks"][0]["status"], "in_progress");
    let last = b.db.get("mock:chat.stopStream")?;
    assert_eq!(last["ts"], "2.1");
    assert_eq!(last["session_status"], "active");
    assert_eq!(last["chunks"][0]["status"], "complete");
    assert!(
        s(&last["blocks"][0]["text"]).contains("theme · https://example.org/theme"),
        "{last}"
    );
    assert!(!last.to_string().contains("Tools ·"));
    assert!(b.db.get("mock:chat.postMessage")?.is_null());
    Ok(())
}

#[tokio::test]
async fn stop_is_bound_to_the_requester_thread_and_current_stream() -> Result<()> {
    let b = fixture();
    let job = "job:history:C1:1.0:UA";
    let key = "running:UA:test";
    let stop = |who: &str, ts: &str, stream: &str| json!({"event":{"type":"agent_session_stopped","user":who,"channel":"C1","thread_ts":"1.0","event_ts":ts,"streaming_message_ts":[stream]}});
    b.db.put(job, &json!(key), DAY)?;
    b.db.put(key, &json!(true), DAY)?;
    b.db.put(&format!("turn-start:{key}"), &json!("1.4"), DAY)?;
    b.db.put(&format!("turn-stream:{key}"), &json!("1.5"), DAY)?;
    for e in [
        stop("UB", "1.6", "1.5"),
        stop("UA", "1.3", "1.5"),
        stop("UA", "1.6", "1.2"),
    ] {
        b.handle(&e).await?;
        assert_eq!(b.db.get(key)?, true);
    }
    b.handle(&stop("UA", "1.7", "1.5")).await?;
    assert!(b.db.get(key)?.is_null());
    assert_eq!(
        b.db.get("mock:agents.sessions.setStatus")?["status"],
        "active"
    );
    for text in ["stop", "!stop", "breezy stop", "cancel", "please stop!"] {
        b.db.put(job, &json!(key), DAY)?;
        b.db.put(key, &json!(true), DAY)?;
        b.handle(&json!({"event":{"type":"message","user":"UA","channel":"C1","thread_ts":"1.0","ts":"1.9","text":text}})).await?;
        assert!(b.db.get(key)?.is_null(), "{text}");
    }
    Ok(())
}

#[tokio::test]
async fn private_channel_reads_require_membership_and_safe_destination() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:conversations.info",&json!({"channel":{"id":"C12345","is_private":true,"is_channel":true,"is_member":true,"is_ext_shared":false,"is_archived":false}}),DAY)?;
    b.db.put("fixture:conversations.history",&json!({"messages":[{"user":"UB","text":"Chosen shade is lilac","ts":"1.0"},{"user":"UNEW","text":"unapproved note","ts":"1.1"}]}),DAY)?;
    b.db.put("fixture:ai", &json!("lilac"), DAY)?;
    let event = |channel: &str, ts: &str| json!({"event":{"type":"app_mention","channel":channel,"ts":ts,"user":"UA","text":"<@UBOT123> read <#C12345|project> for me"}});
    b.handle(&event("D1", "1.2")).await?;
    assert!(b.db.get("mock:conversations.history")?.is_null());
    assert!(b.db.get("mock:ai")?.is_null());
    b.db.put(
        "fixture:conversations.members",
        &json!({"members":["UB"],"response_metadata":{"next_cursor":"page2"}}),
        DAY,
    )?;
    b.db.put(
        "fixture:conversations.members:page2",
        &json!({"members":["UA"]}),
        DAY,
    )?;
    b.handle(&event("COTHER", "1.3")).await?;
    assert!(b.db.get("mock:conversations.history")?.is_null());
    b.handle(&event("D1", "1.4")).await?;
    let evidence = b.db.get("mock:input")?.to_string();
    assert!(
        evidence.contains("lilac") && !evidence.contains("unapproved note"),
        "{evidence}"
    );
    assert!(b.db.get("history:D1:1.4:UA")?.is_null());
    assert!(b.db.get("watch:D1:1.4")?.is_null());
    b.db.take("mock:conversations.history")?;
    b.db.put(
        "fixture:conversations.members",
        &json!({"members":["UB"]}),
        DAY,
    )?;
    b.handle(&event("D1", "1.5")).await?;
    assert!(b.db.get("mock:conversations.history")?.is_null());
    assert_eq!(b.db.get("mock:ai")?, 1);
    Ok(())
}

#[tokio::test]
async fn name_starts_a_thread_and_screenshot_can_follow_without_a_ping() -> Result<()> {
    let b = fixture();
    let event = |ts: &str, text: &str| json!({"event":{"type":"message","user":"UA","channel":"C1","ts":ts,"text":text}});
    b.handle(&event("1.0", "Breezy is fast")).await?;
    assert!(b.db.list("mock:")?.is_empty());
    b.db.put("fixture:ai", &json!("sure"), DAY)?;
    b.handle(&event("1.1", "Breezy, what is Rust?")).await?;
    assert_eq!(b.db.get("watch:C1:1.1")?["active"], true);
    b.db.put("fixture:files.info",&json!({"file":{"id":"F12345","user":"UA","is_external":false,"url_private_download":"https://files.slack.com/files-pri/x","mimetype":"image/png","size":5},"fixture_bytes":"image"}),DAY)?;
    let mut next = event("1.2", "can u read this screenshot?");
    next["event"]["thread_ts"] = json!("1.1");
    next["event"]["subtype"] = json!("file_share");
    next["event"]["files"] = json!([{"id":"F12345"}]);
    b.handle(&next).await?;
    let input = b.db.get("mock:input")?;
    assert_eq!(input[0]["content"][1]["type"], "input_image", "{input}");
    assert_eq!(input[0]["content"][1]["detail"], "auto");
    next["event"]["ts"] = json!("1.3");
    next["event"]["text"] = json!("<@UOTHER> can you check this screenshot?");
    b.db.take("mock:files.info")?;
    b.handle(&next).await?;
    assert!(b.db.get("mock:files.info")?.is_null());
    Ok(())
}

#[tokio::test]
async fn signed_followups_continue_without_a_name_or_a_scripted_phrase() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("The first suggestion is teal."), DAY)?;
    b.db.put(
        "fixture:conversations.replies",
        &json!({"messages":[]}),
        DAY,
    )?;
    let root = json!({"event":{"type":"app_mention","user":"UA","channel":"C1","ts":"1.0","text":"<@UBOT123> pick a color"}});
    b.handle(&root).await?;
    let mut watch = b.db.get("watch:C1:1.0")?;
    watch["at"] = json!(now() - 3600);
    b.db.put("watch:C1:1.0", &watch, DAY)?;
    for (ts, text) in [
        ("1.1", "darker, less green"),
        ("1.2", "yooo breezy"),
        ("1.3", "ight wdyt of <@UTHIRD>"),
        ("1.4", "still too bright"),
    ] {
        b.db.take("mock:chat.postMessage")?;
        let data = Bytes::from(serde_json::to_vec(
            &json!({"type":"event_callback","team_id":"T12345","event_id":format!("E{ts}"),"event":{
                "type":"message","user":"UA","channel":"C1","ts":ts,"thread_ts":"1.0","text":text
            }}),
        )?);
        let headers = sign(&data, now());
        for _ in 0..2 {
            assert_eq!(
                events(State(b.clone()), headers.clone(), data.clone())
                    .await
                    .0,
                StatusCode::OK
            );
        }
        tokio::time::timeout(Duration::from_secs(1), async {
            while b.db.get("watch:C1:1.0").unwrap()["seen"] != ts {
                tokio::task::yield_now().await
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no reply to {text}"));
        assert_eq!(b.db.get("mock:chat.postMessage")?["thread_ts"], "1.0");
        assert!(
            b.db.get("mock:input")?
                .to_string()
                .contains("first suggestion")
        );
    }
    assert_eq!(b.db.get("mock:ai")?, 5);
    Ok(())
}

#[tokio::test]
async fn active_thread_keeps_consent_and_skips_asides_and_other_addressees() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("try blue"), DAY)?;
    b.handle(&mention("UA", "1.1", "pick a color")).await?;
    let reply = |who: &str, ts: &str, text: &str| json!({"event":{"type":"message","user":who,"channel":"C1","ts":ts,"thread_ts":"1.0","text":text}});
    for (i, text) in [
        "thanks!",
        "## leave this alone",
        "hey Sam, lunch?",
        "anyone free?",
        "<@UOTHER> can you check",
        "can you check this <@UOTHER>?",
        "Breezy is fast",
        "not funny /s",
    ]
    .iter()
    .enumerate()
    {
        b.handle(&reply("UA", &format!("2.{i}"), text)).await?;
    }
    b.handle(&reply("UNEW", "3.1", "give me another one"))
        .await?;
    b.handle(&reply("UB", "3.2", "meeting at five")).await?;
    b.db.put("follow:UA", &json!(false), DAY)?;
    b.handle(&reply("UA", "3.3", "darker")).await?;
    b.handle(&reply("UA", "3.4", "yooo breezy")).await?;
    assert_eq!(b.db.get("mock:ai")?, 1);
    assert!(b.db.get("mock:chat.postEphemeral")?.is_null());
    b.db.take("follow:UA")?;
    b.db.put(
        "fixture:conversations.replies",
        &json!({"messages":[{"ts":"3.1","user":"UNEW","text":"private aside"}]}),
        DAY,
    )?;
    b.db.put(
        "fixture:turn:2",
        &json!({"answers":[{"name":"reply","probability":0.01}]}),
        DAY,
    )?;
    b.handle(&reply("UA", "3.5", "tomorrow at five")).await?;
    assert_eq!(b.db.get("mock:ai")?, 2);
    assert!(
        !b.db
            .get("mock:input")?
            .to_string()
            .contains("private aside")
    );
    assert_eq!(b.db.get("watch:C1:1.0")?["last_event"], "1.1");
    assert!(b.db.get("mock:chat.postMessage")?["text"] == "try blue");
    Ok(())
}

#[tokio::test]
#[ignore = "One live OpenAI call with synthetic context and mocked Slack delivery"]
async fn live_untagged_thread_reply() -> Result<()> {
    dotenvy::dotenv().ok();
    let b = fixture();
    b.db.put(
        "fixture:conversations.replies",
        &json!({"messages":[]}),
        DAY,
    )?;
    b.db.put("fixture:ai", &json!("the build is Oak-72."), DAY)?;
    b.handle(&mention("UA", "1.1", "build is Oak-72")).await?;
    b.db.take("fixture:ai")?;
    b.db.take("mock:chat.postMessage")?;
    b.handle(&json!({"event":{"type":"message","user":"UA","channel":"C1","thread_ts":"1.0","ts":"1.2","text":"just the build name"}})).await?;
    let result = b.db.get("mock:chat.postMessage")?;
    assert_eq!(result["thread_ts"], "1.0");
    assert!(s(&result["text"]).to_ascii_lowercase().contains("oak-72"));
    Ok(())
}

fn history_fixture() -> Result<Arc<Bot>> {
    let b = fixture();
    b.db.put("fixture:conversations.info",&json!({"channel":{"id":"C12345","is_channel":true,"is_member":true,"is_private":false,"is_ext_shared":false,"is_archived":false}}),DAY)?;
    b.db.put("fixture:conversations.history",&json!({"messages":[{"user":"UB","text":"coffee?","ts":"1.4"}],"response_metadata":{"next_cursor":"older"}}),DAY)?;
    b.db.put("fixture:conversations.history:older",&json!({"messages":[{"user":"UB","text":"When do we launch?","ts":"1.000000","reply_count":6}]}),DAY)?;
    b.db.put(
        "fixture:conversations.replies",
        &json!({"messages":[
        {"user":"UB","text":"When do we launch?","ts":"1.000000"},
        {"user":"UNEW","text":"unapproved","ts":"1.01"},
        {"user":"UC","text":"outside","ts":"1.02","user_team":"T99999"},
        {"user":"UA","text":"hidden","ts":"1.03","hidden":true},
        {"user":"UA","text":"secret key","ts":"1.04"},
        {"user":"UA","text":"!forget","ts":"1.05"},
        {"user":"UA","text":"Launch on Friday","ts":"1.1"},
        {"user":"UB","text":"future","ts":"9.1"}]}),
        DAY,
    )?;
    b.db.put("fixture:ai", &json!("Friday [2]. Confirmed [2]."), DAY)?;
    Ok(b)
}

#[tokio::test]
async fn channel_research_reads_eligible_replies_and_rechecks_followups() -> Result<()> {
    let b = history_fixture()?;
    b.handle(&mention(
        "UA",
        "2.0",
        "When is launch in <#C12345|project>?",
    ))
    .await?;
    assert_eq!(b.db.get("mock:conversations.history")?["cursor"], "older");
    let input = b.db.get("mock:input")?.to_string();
    assert!(
        input.contains("Friday") && input.matches("When do we launch?").count() == 1,
        "{input}"
    );
    for word in [
        "unapproved",
        "outside",
        "hidden",
        "secret key",
        "!forget",
        "future",
        "archives/",
    ] {
        assert!(!input.contains(word), "{input}");
    }
    let answer = b.db.get("mock:chat.update")?;
    assert_eq!(
        s(&answer["text"]).matches("archives/C12345/p11").count(),
        1,
        "{answer}"
    );
    assert!(!b.db.get("watch:C1:1.0")?.to_string().contains("Friday"));
    let reply = |ts: &str| json!({"event":{"user":"UA","type":"message","channel":"C1","ts":ts,"thread_ts":"1.0","text":"and what about the replies?"}});
    b.handle(&reply("2.1")).await?;
    assert_eq!(b.db.get("mock:ai")?, 2);
    assert_eq!(b.db.get("mock:conversations.replies")?["latest"], "2.1");
    b.db.take("mock:conversations.history")?;
    let mut info = b.db.get("fixture:conversations.info")?;
    info["channel"]["is_private"] = json!(true);
    b.db.put("fixture:conversations.info", &info, DAY)?;
    b.handle(&reply("2.2")).await?;
    assert!(b.db.get("mock:conversations.history")?.is_null());
    assert_eq!(b.db.get("mock:ai")?, 2);
    assert_eq!(b.db.live_count("input:channels:")?, 0);
    Ok(())
}

#[tokio::test]
async fn linked_reply_reads_its_parent_without_scanning_other_posts() -> Result<()> {
    let b = history_fixture()?;
    b.handle(&mention("UA","2.0","read <https://example.slack.com/archives/C12345/p1100000?thread_ts=1.000000&amp;cid=C12345|this>")).await?;
    assert_eq!(b.db.get("mock:conversations.replies")?["ts"], "1.000000");
    assert!(b.db.get("mock:conversations.history")?.is_null());
    assert!(b.db.get("mock:input")?.to_string().contains("Friday"));
    Ok(())
}

#[tokio::test]
async fn product_request_is_not_an_unrelated_slack_search() -> Result<()> {
    let b = history_fixture()?;
    let question = "and also if u dont have that feature implement it so taht you can do it like searching through slack and channels ur already in but if its private only the members in that channel can like ask u abt info of that channel";
    b.handle(&mention("UA", "2.0", question)).await?;
    let answer = b.db.get("mock:chat.postMessage")?;
    assert!(s(&answer["text"]).contains("verify membership"), "{answer}");
    assert!(b.db.get("mock:ai")?.is_null() && b.db.get("mock:conversations.history")?.is_null());
    assert_eq!(b.db.list("request:")?[0]["area"], "Slack history");
    assert_eq!(b.db.list("request:")?[0]["detail"], "");
    assert_eq!(b.db.get("watch:C1:1.0")?["active"], true);
    Ok(())
}

#[tokio::test]
async fn member_can_teach_and_undo_link_and_thread_preferences() -> Result<()> {
    let b = history_fixture()?;
    b.handle(&mention("UA", "1.5", "always use raw links"))
        .await?;
    assert!(b.raw_links("UA", "check")? && !b.raw_links("UB", "check")?);
    b.handle(&mention("UA", "1.6", "always skip thread replies"))
        .await?;
    b.handle(&mention("UA", "2.0", "Check <#C12345> for launch"))
        .await?;
    assert!(b.db.get("mock:conversations.replies")?.is_null());
    assert!(!b.db.get("mock:input")?.to_string().contains("Friday"));
    b.handle(&mention("UA", "2.1", "include the replies too"))
        .await?;
    assert!(b.db.get("mock:input")?.to_string().contains("Friday"));
    assert!(!s(&b.db.get("mock:chat.update")?["text"]).contains("]("));
    b.memory("UA", "D1", "!drop_memory", "links")?;
    assert!(!b.raw_links("UA", "check")?);
    b.memory("UA", "D1", "!learn_off", "")?;
    b.handle(&mention("UA", "2.2", "always use raw links"))
        .await?;
    assert!(!b.raw_links("UA", "check")?);
    Ok(())
}

#[tokio::test]
async fn direct_correction_rates_only_the_last_request_and_retrieves_the_fix() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("Launch is Monday"), DAY)?;
    b.handle(&mention("UA", "1.1", "When do we launch?"))
        .await?;
    let last = b.db.get("last:history:C1:1.0:UA")?;
    let vote = format!("vote:{}:UA", s(&last["id"]));
    let reply = |ts: &str, text: &str| json!({"event":{"type":"message","user":"UA","ts":ts,"thread_ts":"1.0","channel":"C1","text":text}});
    b.handle(&reply("1.2", "that was wrong, launch is on Friday"))
        .await?;
    assert_eq!(b.db.get(&vote)?["rating"], "bad");
    assert!(
        b.thread_notes("C1", "1.0", "UA", "recall", "what day?")?
            .contains("Friday")
    );
    assert!(
        b.thread_notes("C1", "1.0", "UB", "recall", "what color?")?
            .is_empty()
    );
    assert!(
        b.thread_notes("C1", "2.0", "UA", "recall", "what day?")?
            .is_empty()
    );
    b.memory("UA", "D1", "!learn_off", "")?;
    b.handle(&reply("1.3", "that's wrong, launch is on Sunday"))
        .await?;
    assert_eq!(b.db.live_count("vote:")?, 1);
    assert_eq!(b.db.live_count("obs:")?, 1);
    assert!(
        b.thread_notes("C1", "1.0", "UA", "recall", "launch")?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn compact_context_keeps_relevant_facts_and_original_history() -> Result<()> {
    let b = fixture();
    let long = format!(
        "Our decision. {}\nDeadline is 17 May.\nOur fallback is lilac.",
        "Some background details. ".repeat(16)
    );
    let state = json!({"user":"UA","active":true,"generation":"g","turns":[["UA","a topic",long],["UB","recent question","recent answer"]]});
    b.db.put("watch:C1:1.0", &state, DAY)?;
    b.handle(&mention("UA", "1.1", "compact this thread"))
        .await?;
    assert!(b.db.get("mock:ai")?.is_null());
    assert!(b.db.get("compact:history:C1:1.0:UB")?.is_null());
    b.db.put("fixture:ai", &json!("lilac"), DAY)?;
    b.handle(&mention("UA", "1.2", "earlier fallback?")).await?;
    let input = b.db.get("mock:input")?.to_string();
    assert!(
        input.contains("17 May")
            && input.contains("lilac")
            && input.contains("recent answer")
            && input.contains("[Excerpt]"),
        "{input}"
    );
    assert!(
        b.db.get("watch:C1:1.0")?
            .to_string()
            .contains("background details")
    );
    b.handle(&mention("UA", "1.3", "restore full context"))
        .await?;
    assert!(b.db.get("compact:history:C1:1.0:UA")?.is_null());
    Ok(())
}

#[tokio::test]
#[ignore = "Live OpenAI, isolated SQLite with synthetic Slack history and mocked delivery"]
async fn live_channel_reply_research() -> Result<()> {
    dotenvy::dotenv().ok();
    let b = history_fixture()?;
    b.db.take("fixture:ai")?;
    b.handle(&mention(
        "UA",
        "2.0",
        "when is launch in <#C12345|project>?",
    ))
    .await?;
    let answer = b.db.get("mock:chat.update")?;
    let text = s(&answer["text"]);
    assert!(
        text.to_lowercase().contains("friday") && text.contains("archives/C12345/p11"),
        "{text}"
    );
    println!("{text}");
    Ok(())
}

#[tokio::test]
async fn research_tag_uses_public_work_instead_of_generic_chat() -> Result<()> {
    let b = member_fixture()?;
    b.db.put("fixture:ai", &json!(r#"[[2,"Shipped Beacon."]]"#), DAY)?;
    b.db.put(
        "watch:C1:1.0",
        &json!({"active":true,"user":"UOWNER","generation":"g"}),
        DAY,
    )?;
    b.handle(&lookup_event(
        "1.1",
        "research about <@USELECTED|Jo> and tell me if he is goog or dingle",
    ))
    .await?;
    let search = b.db.get("mock:assistant.search.context")?;
    assert_eq!(search["query"], "from:<@USELECTED>");
    assert_eq!(search["channel_types"], json!(["public_channel"]));
    assert_eq!(b.db.get("mock:ai")?, 1);
    let answer = b.db.get("mock:chat.postEphemeral")?;
    let text = s(&answer["blocks"][0]["text"]["text"]);
    assert!(
        text.contains("Beacon") && text.contains("p502") && text.contains("criteria"),
        "{text}"
    );
    assert_eq!(answer["user"], "UOWNER");
    assert!(b.db.get("mock:chat.postMessage")?.is_null());
    assert!(b.db.get("history:C1:1.0:UOWNER")?.is_null());
    assert!(
        !b.db
            .get("mock:input")?
            .to_string()
            .contains("for-this-event")
    );
    for q in [
        "research <@u12345>",
        "look into <@u12345>",
        "what did <@u12345> ship?",
        "can you do some research on <@u12345>",
    ] {
        assert!(community::asks_activity(q), "{q}");
    }
    for q in [
        "hey <@u12345> research that",
        "send this to <@u12345>",
        "research about rust for <@u12345>",
        "what is <@u12345>'s timezone?",
    ] {
        assert!(!community::asks_activity(q), "{q}");
    }
    Ok(())
}

#[tokio::test]
async fn inferred_member_lookup_is_bound_to_the_signed_owner_tag() -> Result<()> {
    let b = member_fixture()?;
    b.db.put("fixture:ai", &json!(r#"[[2,"Shipped Beacon."]]"#), DAY)?;
    b.db.put(
        "fixture:turn:1",
        &json!({"answers":[{"name":"member_work","probability":0.98,"id":"USPOOF"}]}),
        DAY,
    )?;
    let mut event = mention(
        "UOWNER",
        "1.1",
        "which demos were presented by <@USELECTED>?",
    );
    event["event"]["action_token"] = json!("transient");
    b.handle(&event).await?;
    assert_eq!(
        b.db.take("mock:assistant.search.context")?["query"],
        "from:<@USELECTED>"
    );
    b.handle(&mention("UA", "1.2", "research about <@USELECTED>"))
        .await?;
    assert!(b.db.get("mock:assistant.search.context")?.is_null());
    assert_eq!(b.db.get("mock:ai")?, 2);
    Ok(())
}

#[tokio::test]
async fn public_member_fallback_reads_the_matching_reply_only() -> Result<()> {
    let b = member_fixture()?;
    b.db.put("fixture:users.conversations",&json!({"channels":[{"id":"CDEMO","name":"demo-day","is_channel":true,"is_private":false,"is_archived":false,"is_ext_shared":false}]}),DAY)?;
    b.db.put("fixture:conversations.history",&json!({"messages":[{"ts":"1.2","user":"UOTHER","text":"What shipped?","reply_users":["USELECTED"]}]}),DAY)?;
    b.db.put("fixture:conversations.replies",&json!({"messages":[
        {"ts":"1.3","thread_ts":"1.2","user":"USELECTED","text":"We shipped pocket maps for Beacon."},
        {"ts":"1.4","thread_ts":"1.2","user":"UOTHER","text":"We shipped a different project."},
        {"ts":"1.5","thread_ts":"1.2","user":"USELECTED","text":"## personal notes stay out"},
        {"ts":"1.6","thread_ts":"1.2","user":"USELECTED","text":"private material should stay out","is_private":true}]}),DAY)?;
    b.db.put("fixture:ai", &json!(r#"[[1,"Shipped pocket maps."]]"#), DAY)?;
    b.handle(&mention("UOWNER", "2.0", "research about <@USELECTED>"))
        .await?;
    let input = b.db.get("mock:input")?.to_string();
    assert!(
        input.contains("pocket maps")
            && !input.contains("different project")
            && !input.contains("stay out"),
        "{input}"
    );
    assert!(
        b.db.get("mock:chat.postEphemeral")?
            .to_string()
            .contains("p13|#demo-day")
    );
    Ok(())
}

#[tokio::test]
#[ignore = "Live AI, synthetic member activity, no Slack delivery"]
async fn live_member_research_wording() -> Result<()> {
    dotenvy::dotenv().ok();
    let b = member_fixture()?;
    let mut event = mention(
        "UOWNER",
        "1.1",
        "research about <@USELECTED> and tell me if he is goog or dingle",
    );
    event["event"]["action_token"] = json!("synthetic");
    b.handle(&event).await?;
    let reply = b.db.get("mock:chat.postEphemeral")?;
    let body = s(&reply["blocks"][0]["text"]["text"]);
    println!("{body}");
    assert!(body.contains("demo-day") && body.contains("criteria") && !body.contains("eaten"));
    Ok(())
}

#[tokio::test]
async fn sensitive_slack_reads_are_explicit_owner_dm_only() -> Result<()> {
    let b = fixture();
    let mut seq = 0;
    let mut stamp = || {
        seq += 1;
        format!("2.{seq}")
    };
    let mut dm = |user: &str, text: &str| json!({"event":{"type":"message","channel":"D1","ts":stamp(),"thread_ts":"2.0","text":text,"user":user,"action_token":"event-only"}});
    for text in [
        "search private channels for launch",
        "search my DMs for launch",
        "what's <@UMEMBER>'s email?",
    ] {
        b.handle(&dm("UA", text)).await?;
        b.handle(&mention("UOWNER", &format!("1.{}", text.len()), text))
            .await?;
        assert!(b.db.get("mock:users.info")?.is_null());
        assert!(b.db.get("mock:assistant.search.context")?.is_null());
    }
    let mut auth = json!({"ok":true,"user_id":"UOWNER","team_id":"T12345"});
    assert!(b.owner_search_identity(&auth));
    for (field, value) in [("user_id", "UA"), ("team_id", "TOTHER"), ("bot_id", "BBOT")] {
        let mut bad = auth.clone();
        bad[field] = json!(value);
        assert!(!b.owner_search_identity(&bad));
    }
    auth["ok"] = json!(false);
    assert!(!b.owner_search_identity(&auth));
    b.db.put("fixture:users.info",&json!({"user":{"team_id":"T12345","id":"UMEMBER","profile":{"email":"member@example.org"}}}),DAY)?;
    b.handle(&dm("UOWNER", "what's <@UMEMBER>'s email?"))
        .await?;
    assert_eq!(
        b.db.get("mock:chat.postMessage")?["text"],
        "member@example.org"
    );
    assert!(b.db.get("directory:UMEMBER")?.is_null());
    b.handle(&dm("UOWNER", "email for <@UOTHER>")).await?;
    assert!(
        !b.db
            .get("mock:chat.postMessage")?
            .to_string()
            .contains("member@example.org")
    );
    b.db.put("fixture:assistant.search.context",&json!({"results":{"messages":[
        {"channel_id":"C12345","team_id":"T12345","message_ts":"2.2","content":"Launch date","permalink":"https://untrusted.invalid/"},
        {"channel_id":"C12346","team_id":"TOTHER","message_ts":"2.3","content":"other workspace"},
        {"channel_id":"G12346","team_id":"T12345","message_ts":"2.4","content":"secret token"},
        {"channel_id":"D12346","team_id":"T12345","message_ts":"2.5","content":"direct reply"}
    ]}}),DAY)?;
    b.handle(&dm("UOWNER", "search my private channels for launch"))
        .await?;
    let req = b.db.take("mock:assistant.search.context")?;
    assert_eq!(req["action_token"], "event-only");
    assert_eq!(req["channel_types"], json!(["private_channel"]));
    assert_eq!(
        b.db.get("mock:chat.postMessage")?["text"],
        "• Launch date\nhttps://example.slack.com/archives/C12345/p22"
    );
    b.handle(&dm("UOWNER", "search my DMs for launch")).await?;
    assert_eq!(
        b.db.get("mock:assistant.search.context")?["channel_types"],
        json!(["im", "mpim"])
    );
    assert_eq!(
        b.db.get("mock:chat.postMessage")?["text"],
        "• direct reply\nhttps://example.slack.com/archives/D12346/p25"
    );
    assert!(b.db.get("mock:ai")?.is_null());
    assert!(b.db.get("history:D1:2.0:UOWNER")?.is_null());
    assert!(b.db.get("watch:D1:2.0")?.is_null());
    Ok(())
}

#[tokio::test]
async fn custom_sender_requires_owner_preview_and_one_time_approval() -> Result<()> {
    let b = history_fixture()?;
    b.db.put(
        "fixture:users.info",
        &json!({"user":{"id":"UOWNER","team_id":"T12345","profile":{"display_name":"Example"}}}),
        DAY,
    )?;
    let dm = |user: &str| json!({"event":{"type":"message","channel":"D1","user":user,"ts":if user=="UA"{"1.1"}else{"1.2"},"text":"post as me in <#C12345|project> looks good"}});
    b.handle(&dm("UA")).await?;
    assert!(b.db.get("mock:users.info")?.is_null());
    b.handle(&dm("UOWNER")).await?;
    let preview = b.db.take("mock:chat.postMessage")?;
    assert_eq!(preview["channel"], "D1");
    assert!(s(&preview["text"]).contains("Example via Breezy"));
    let key = s(&preview["blocks"][1]["elements"][0]["value"]);
    assert!(!key.is_empty());
    let approve = |user: &str| json!({"type":"block_actions","user":{"id":user},"channel":{"id":"D1"},"message":{"ts":"1.2"},"actions":[{"action_id":"out_send","value":key}]});
    b.handle(&approve("UA")).await?;
    assert!(b.db.get("mock:chat.postMessage")?.is_null());
    b.handle(&approve("UOWNER")).await?;
    let post = b.db.take("mock:chat.postMessage")?;
    assert_eq!(post["channel"], "C12345");
    assert_eq!(post["username"], "Example via Breezy");
    assert_eq!(post["text"], "looks good");
    assert_eq!(post["blocks"][0]["text"]["type"], "plain_text");
    b.handle(&approve("UOWNER")).await?;
    assert!(b.db.get("mock:chat.postMessage")?.is_null());
    assert_eq!(
        b.send_draft("D1", "expired", true).await?,
        "Already used or expired."
    );
    Ok(())
}

#[tokio::test]
async fn channel_resources_apply_membership_and_consent() -> Result<()> {
    let b = history_fixture()?;
    b.db.put("fixture:pins.list",&json!({"items":[
        {"channel":"C12345","type":"message","message":{"user":"UA","text":"good post","ts":"1.1"}},
        {"channel":"C12345","type":"message","message":{"user":"UNEW","text":"unapproved","ts":"1.2"}},
        {"channel":"C12345","type":"message","message":{"user":"UB","text":"muted","thread_ts":"1.3","ts":"2.3"}},
        {"channel":"COTHER","type":"message","message":{"user":"UA","text":"foreign","ts":"1.4"}}
    ]}),DAY)?;
    b.db.put("mute:history:C12345:1.3:UB", &json!(true), DAY)?;
    let pins = b.channel_resources("C12345", "UA", true, "").await?;
    assert!(
        pins.contains("good post")
            && !pins.contains("unapproved")
            && !pins.contains("foreign")
            && !pins.contains("muted")
    );
    b.db.put("fixture:bookmarks.list",&json!({"bookmarks":[
        {"channel_id":"C12345","title":"Guide","link":"https://example.org/guide"},
        {"channel_id":"C12345","title":"Signed","link":"https://example.org/guide?signature=abc"}
    ]}),DAY)?;
    let bookmarks = b.channel_resources("C12345", "UA", false, "").await?;
    assert!(bookmarks.contains("Guide") && !bookmarks.contains("Signed"));
    let mut info = b.db.get("fixture:conversations.info")?;
    info["channel"]["is_private"] = json!(true);
    b.db.put("fixture:conversations.info", &info, DAY)?;
    b.db.take("mock:pins.list")?;
    assert!(b.channel_resources("C12345", "UA", true, "").await.is_err());
    assert!(b.db.get("mock:pins.list")?.is_null());
    Ok(())
}

#[tokio::test]
async fn pinned_question_skips_history_and_routing_calls() -> Result<()> {
    let b = history_fixture()?;
    b.db.put("fixture:ai", &json!("The manual."), DAY)?;
    b.db.put("fixture:turn:1",&json!({"status":"completed","id":"resp_pin","model":"gpt-6.1-terra",
        "output":[{"type":"function_call","name":"read_pins","arguments":"{\"query\":\"\"}","id":"fc_pin","call_id":"pin","status":"completed"}]}),DAY)?;
    b.db.put("fixture:pins.list",&json!({"items":[{"type":"message","channel":"C12345","message":{"user":"UB","text":"The launch manual","ts":"1.1"}}]}),DAY)?;
    b.handle(&json!({"event":{"type":"app_mention","user":"UA","channel":"C12345","ts":"5.1","text":"<@UBOT123> check what's pinned in this channel"}})).await?;
    assert_eq!(b.db.get("mock:pins.list")?["channel"], "C12345");
    assert!(b.db.get("mock:conversations.history")?.is_null());
    assert!(
        b.db.get("mock:request:2")?["input"]
            .to_string()
            .contains("The launch manual")
    );
    assert_eq!(b.db.get("mock:ai")?, 2);
    Ok(())
}

#[tokio::test]
async fn wait_jobs_sleep_resume_once_and_stop_in_the_same_dm() -> Result<()> {
    let b = fixture();
    let event = |text: &str, ts: &str| json!({"event":{"type":"message","user":"UOWNER","channel":"D1","thread_ts":"1.0","ts":ts,"text":text}});
    b.db.put("fixture:ai", &json!("Use the blue one."), DAY)?;
    b.db.put("history:D1:1.0:UOWNER",&json!([{"role":"user","content":"Which color for the sign?"},{"role":"assistant","content":"Blue."}]),DAY)?;
    b.handle(&event("wait 2 minutes then compare those colors", "1.1"))
        .await?;
    let mut job = b.db.list("work:UOWNER:")?.remove(0);
    let key = format!("work:UOWNER:{}", s(&job["id"]));
    assert_eq!(job["task"], "compare those colors");
    assert_eq!(b.db.next_job_due()?, job["due"].as_i64());
    assert!(!b.work_one().await?);
    assert!(b.db.get("mock:ai")?.is_null());
    b.job_command(
        "UOWNER",
        "D1",
        "1.3",
        "!background_work",
        "What is 1 plus 1?",
    )?;
    assert!(b.work_one().await?);
    assert_eq!(b.db.get(&key)?["state"], "queued");
    job["due"] = json!(now() - 1);
    b.db.put(&key, &job, DAY)?;
    assert!(b.work_one().await?);
    assert!(
        b.db.get("mock:input")?
            .to_string()
            .contains("color for the sign")
    );
    assert_eq!(b.db.get("mock:chat.postMessage")?["thread_ts"], "1.0");
    assert_eq!(b.db.get(&key)?["state"], "done");
    assert!(!b.work_one().await?);
    b.handle(&event("wait 1h and check the plan", "1.4"))
        .await?;
    assert!(b.db.next_job_due()?.is_some());
    b.handle(&event("stop", "1.5")).await?;
    assert!(b.db.next_job_due()?.is_none());
    assert!(!b.work_one().await?);
    for args in [
        "3m !run hello",
        "2h post as me in <#C12345> hi",
        "1m wait 5m rerun",
        "8d check launch",
    ] {
        assert!(b.job_command("UOWNER", "D1", "1.0", "!wait", args).is_err());
    }
    assert!(
        b.job_command("UA", "C1", "1.0", "!wait", "10m check")
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn emoji_index_only_keeps_names_and_reactions_stay_in_the_signed_conversation() -> Result<()>
{
    let b = fixture();
    b.db.put("fixture:emoji.list",&json!({"ok":true,"emoji":{"tiny-wave":"https://invalid/ignored","wave":"alias:hi","<@unsafe>":"bad","wave-fast":"https://invalid/more"}}),DAY)?;
    assert_eq!(
        b.find_emoji("wave").await?,
        ":wave:  :wave-fast:  :tiny-wave:"
    );
    b.db.take("fixture:emoji.list")?;
    assert_eq!(b.workspace_emoji("tiny wave").await?, ":tiny-wave:");
    let cached = b.db.get("directory:emoji")?.to_string();
    assert!(!cached.contains("https") && !cached.contains("unsafe"));
    b.handle(&mention(
        "UA",
        "1.2",
        "react with :wave: on the original message",
    ))
    .await?;
    assert_eq!(
        b.db.take("mock:reactions.add")?,
        json!({"channel":"C1","name":"wave","timestamp":"1.0"})
    );
    b.handle(&mention("UA","1.3","remove reaction :wave: from <https://example.slack.com/archives/C1/p1000001?thread_ts=1.0>")).await?;
    assert_eq!(b.db.take("mock:reactions.remove")?["timestamp"], "1.000001");
    b.handle(&mention(
        "UA",
        "1.4",
        "react with :wave: on https://example.slack.com/archives/C2/p1000000",
    ))
    .await?;
    assert!(b.db.get("mock:reactions.add")?.is_null());
    b.db.put("fixture:reactions.get",&json!({"channel":"C1","message":{"ts":"1.0","reactions":[{"name":"wave","count":4,"users":["UA","UCHAT"]}]}}),DAY)?;
    b.handle(&mention("UA", "1.5", "show reactions")).await?;
    assert_eq!(b.db.get("mock:chat.postMessage")?["text"], ":wave: × 4");
    assert!(b.db.get("mock:ai")?.is_null());
    Ok(())
}

#[tokio::test]
async fn slack_profile_fields_do_not_invoke_member_research_or_export_email() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:users.info",&json!({"user":{"id":"UMEMBER","team_id":"T12345","tz":"Asia/Dubai","profile":{"display_name":"Member","pronouns":"they/them","email":"never@invalid","status_text":"on break"}}}),DAY)?;
    for (ts, q, field) in [
        ("1.1", "what time is it for <@UMEMBER>?", "Asia/Dubai"),
        ("1.2", "what are <@UMEMBER>’s pronouns?", "they/them"),
        ("1.3", "what is <@UMEMBER>'s Slack status?", "on break"),
    ] {
        b.handle(&mention("UOWNER", ts, q)).await?;
        let answer = b.db.take("mock:chat.postMessage")?.to_string();
        assert!(
            answer.contains(field) && !answer.contains("never@invalid"),
            "{answer}"
        );
    }
    assert!(b.db.get("mock:ai")?.is_null());
    assert!(b.db.get("mock:assistant.search.context")?.is_null());
    assert!(
        !b.db
            .get("directory:UMEMBER")?
            .to_string()
            .contains("never@invalid")
    );
    Ok(())
}

#[tokio::test]
async fn canvas_section_edits_are_unique_revision_bound_and_single_use() -> Result<()> {
    let b = history_fixture()?;
    b.db.put("canvas:F12345", &json!({"channel":"C12345"}), DAY)?;
    let file = json!({"file":{"id":"F12345","filetype":"canvas","title":"Notes","channels":["C12345"],"updated":101}});
    b.db.put("fixture:files.info", &file, DAY)?;
    let method = "fixture:canvases.sections.lookup";
    b.db.put(
        method,
        &json!({"sections":[{"id":"temp:C:1"},{"id":"temp:C:2"}]}),
        DAY,
    )?;
    let args = "F12345 Launch time | Wednesday";
    assert!(b.draft("D1", "!canvas_replace", args).await.is_err());
    assert!(
        b.canvas_read("C2", "!sections", "F12345 Launch")
            .await
            .is_err()
    );
    b.db.put(method, &json!({"sections":[{"id":"temp:C:1"}]}), DAY)?;
    let (_, key) = b.draft("D1", "!canvas_replace", args).await?;
    let mut changed = file.clone();
    changed["file"]["updated"] = json!(102);
    b.db.put("fixture:files.info", &changed, DAY)?;
    assert!(b.send_draft("D1", &key, true).await.is_err());
    assert!(b.db.get("mock:canvases.edit")?.is_null());
    for (cmd, operation) in [
        ("!canvas_replace", "replace"),
        ("!canvas_after", "insert_after"),
    ] {
        let (preview, key) = b.draft("D1", cmd, args).await?;
        assert!(preview.contains("Wednesday") && preview.contains("Launch time"));
        b.send_draft("D1", &key, true).await?;
        let edit = b.db.take("mock:canvases.edit")?;
        assert_eq!(edit["changes"][0]["operation"], operation);
        assert_eq!(edit["changes"][0]["section_id"], "temp:C:1");
        assert_eq!(
            edit["changes"][0]["document_content"]["markdown"],
            "Wednesday"
        );
        b.send_draft("D1", &key, true).await?;
        assert!(b.db.get("mock:canvases.edit")?.is_null());
    }
    Ok(())
}

#[tokio::test]
#[ignore = "Live read-only Slack emoji directory, no messages or writes"]
async fn live_native_emoji_index() -> Result<()> {
    dotenvy::dotenv().ok();
    let mut b = Arc::try_unwrap(fixture()).ok().unwrap();
    b.token = required("SLACK_BOT_TOKEN")?;
    b.workspace_emoji("wave").await?;
    let cache = b.db.get("directory:emoji")?;
    assert!(s(&cache).lines().count() > 100 && !s(&cache).contains("://"));
    println!("cached names in {} bytes", s(&cache).len());
    Ok(())
}

#[tokio::test]
async fn agent_canvas_reader_can_only_open_ids_listed_for_this_turn() -> Result<()> {
    for selected in ["F11111", "F22222"] {
        let b = fixture();
        b.db.put("fixture:files.list",&json!({"files":[
            {"id":"F11111","filetype":"canvas","title":"Launch","channels":["C1"]},
            {"id":"F22222","filetype":"canvas","title":"Launch hidden","groups":["G2"]},
            {"id":"F33333","filetype":"text","title":"Launch notes","channels":["C1"]},
            {"id":"F44444","filetype":"canvas","title":"Launch gone","is_tombstoned":true,"channels":["C1"]}
        ]}),DAY)?;
        assert_eq!(b.shared_files("C1", "launch", false).await?.len(), 2);
        b.db.put("fixture:ai", &json!("Done."), DAY)?;
        for (round, name, query) in [(1, "list_canvases", "launch"), (2, "read_canvas", selected)] {
            b.db.put(&format!("fixture:turn:{round}"),&json!({"status":"completed","id":format!("resp_{round}"),"model":"gpt-6.1-terra",
                "output":[{"type":"function_call","name":name,"arguments":json!({"query":query}).to_string(),"id":format!("fc_{round}"),"call_id":format!("call_{round}"),"status":"completed"}]}),DAY)?;
        }
        // The visible canvas was unshared after listing. Rechecking must block download.
        b.db.put("fixture:files.info",&json!({"file":{"id":selected,"filetype":"canvas","channels":["C2"],"title":"Hidden now"}}),DAY)?;
        b.handle(&mention("UA", "1.4", "what does our launch canvas say?"))
            .await?;
        let second = b.db.get("mock:request:2")?;
        assert_eq!(second["tools"][0]["name"], "read_canvas");
        let evidence = second["input"].to_string();
        assert!(
            evidence.contains("F11111")
                && !evidence.contains("F22222")
                && !evidence.contains("F33333")
                && !evidence.contains("F44444")
        );
        let opened = b.db.get("mock:files.info")?;
        if selected == "F22222" {
            assert!(opened.is_null());
        } else {
            assert_eq!(opened["file"], "F11111");
            assert!(!b.db.get("mock:input")?.to_string().contains("Hidden now"));
        }
    }
    Ok(())
}

#[tokio::test]
async fn forgetting_a_wait_removes_all_saved_work_for_that_thread_only() -> Result<()> {
    let b = fixture();
    for root in ["1.0", "2.0"] {
        b.job_command("UOWNER", "D1", root, "!wait", "1h then review the plan")?;
    }
    b.handle(&json!({"event":{"type":"message","channel":"D1","user":"UOWNER","text":"forget this thread","thread_ts":"1.0","ts":"1.5"}})).await?;
    let jobs = b.db.list("work:UOWNER:")?;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["thread"], "2.0");
    Ok(())
}

#[tokio::test]
async fn direct_app_tags_and_location_corrections_stay_local() -> Result<()> {
    let b = history_fixture()?;
    let info = b.db.get("fixture:conversations.info")?;
    let mut here = info.clone();
    here["channel"]["id"] = json!("C1");
    b.db.put("fixture:conversations.info", &here, DAY)?;
    b.handle(&mention(
        "UA",
        "2.0",
        "didnt u see me getting pinged nonstop by sailor’s log 😭",
    ))
    .await?;
    assert!(b.db.get("mock:ai")?.is_null());
    b.db.put("fixture:conversations.info", &info, DAY)?;
    b.db.put("fixture:conversations.history",&json!({"messages":[
        {"ts":"1.9","bot_id":"B1","bot_profile":{"name":"Sailor’s Log"},"text":"<@UA> secret words"},
        {"ts":"1.8","bot_id":"B1","username":"Sailor’s Log","subtype":"bot_message","text":"fallback","blocks":[{"type":"section","text":{"type":"mrkdwn","text":"hi <@UA|example>"}}]},
        {"ts":"1.7","bot_id":"B2","team":"TOTHER","text":"<@UA>"},
        {"ts":"1.6","bot_id":"B2","text":"<@UAX>"},
        {"ts":"1.5","user":"UBOT123","bot_id":"B2","text":"<@UA>"},
        {"ts":"1.4","user":"UNEW","text":"<@UA>"},
        {"ts":"1.3","hidden":true,"bot_id":"B1","text":"<@UA>"},
        {"ts":"2.3","bot_id":"B1","text":"<@UA>"}
    ]}),DAY)?;
    b.handle(&json!({"event":{"user":"UA","type":"message","channel":"C1","ts":"2.1","thread_ts":"1.0","text":"nah in <#C12345|winds-cove>"}})).await?;
    let reply = b.db.get("mock:chat.postMessage")?;
    let text = s(&reply["text"]);
    assert!(
        text.contains("Sailor’s Log")
            && text.contains("2 posts")
            && text.contains("/C12345/p19")
            && !text.contains("secret words"),
        "{reply}"
    );
    assert!(b.db.get("mock:ai")?.is_null());
    b.handle(&mention(
        "UA",
        "2.2",
        "when is launch in <#C12345|project>?",
    ))
    .await?;
    assert!(!b.db.get("mock:input")?.to_string().contains("secret words"));
    Ok(())
}

#[tokio::test]
async fn code_formatted_display_names_are_not_slack_mentions() -> Result<()> {
    let b = history_fixture()?;
    b.db.put("fixture:users.info",&json!({"user":{"id":"UOWNER","team_id":"T12345","profile":{"display_name":"Example User"}}}),DAY)?;
    b.db.put("fixture:conversations.history",&json!({"messages":[
        {"ts":"1.8","bot_id":"B1","bot_profile":{"name":"Sailor's Log"},"text":"`@Example User` coded for 6 hours"},
        {"ts":"1.7","bot_id":"B1","bot_profile":{"name":"Sailor's Log"},"text":"`@Example User 2`"},
        {"ts":"1.6","bot_id":"B1","bot_profile":{"name":"Sailor's Log"},"text":"`@Example User` coded for 5 hours"}
    ]}),DAY)?;
    b.handle(&mention(
        "UOWNER",
        "2.0",
        "didnt u see me getting pinged in <#C12345|test>",
    ))
    .await?;
    let reply = b.db.get("mock:chat.postMessage")?;
    let text = s(&reply["text"]);
    assert!(
        text.contains("2 posts")
            && text.contains("backticks")
            && !text.contains("tagged u")
            && !text.contains("hours"),
        "{text}"
    );
    assert!(b.db.get("mock:ai")?.is_null());
    Ok(())
}

#[test]
fn indexed_notes_rebuild_and_follow_edits_deletion_and_expiry() -> Result<()> {
    let file = std::env::temp_dir().join(format!("breezy-index-{}.db", id()));
    let path = file.to_str().unwrap();
    let k = "memo:UA:item";
    {
        let db = Store::open(path)?;
        db.put(k, &json!({"text":"Deployments use a canary."}), DAY)?;
        db.put("memo:UB:other", &json!({"text":"Deployment hidden"}), DAY)?;
        db.put("memo:UA:expired", &json!({"text":"Deployment expired"}), -1)?;
        db.put(
            "history:UA:other",
            &json!({"text":"Deployment private"}),
            DAY,
        )?;
    }
    let db = Store::open(path)?;
    let find = |q| db.search_notes("memo:UA:", q);
    assert_eq!(find("deployment")?.len(), 1);
    assert_eq!(find("deployment OR NEAR (*")?.len(), 1);
    assert!(db.search_notes("memo:*:", "deployment").is_err());
    db.put(k, &json!({"text":"Migration checksums"}), DAY)?;
    assert!(find("deployment")?.is_empty());
    assert_eq!(find("migrations")?.len(), 1);
    db.take(k)?;
    db.prune()?;
    assert!(find("migrations")?.is_empty());
    drop(db);
    std::fs::remove_file(file)?;
    Ok(())
}

#[test]
fn searches_older_thread_notes_and_keeps_dm_projects_private() -> Result<()> {
    let b = fixture();
    b.db.put("watch:C:1", &json!({"active":true}), DAY)?;
    b.observe_thread("UA", "C", "1", "100.1", "we chose canary deployments")?;
    for i in 1..=32 {
        b.observe_thread(
            "UA",
            "C",
            "1",
            &format!("{}.1", 100 + i),
            &format!("next: unrelated item {i}"),
        )?;
    }
    assert!(
        b.thread_notes("C", "1", "UB", "recall", "deployment")?
            .contains("canary")
    );
    let result = b.thread_notes("C", "1", "UB", "!notes", "deployment")?;
    assert!(result.contains("/archives/C/p1001") && !result.contains("unrelated"));
    assert!(
        !b.thread_notes("C", "2", "UB", "!notes", "deployment")?
            .contains("canary")
    );
    let row = b.db.get("obs:C:1:100.1:UA")?;
    b.thread_notes("C", "1", "UA", "!forget_note", s(&row["id"]))?;
    assert!(
        b.thread_notes("C", "1", "UB", "recall", "deployment")?
            .is_empty()
    );
    b.project("UA", "work on project comet")?;
    b.project("UA", "the deadline is Friday")?;
    assert!(
        b.project("UA", "show my project index")?
            .unwrap()
            .contains("comet (active)")
    );
    assert!(
        b.memory("UA", "D1", "!memories", "deadlines")?
            .contains("Friday")
    );
    assert!(
        !b.memory("UB", "D1", "!memories", "deadlines")?
            .contains("Friday")
    );
    assert_eq!(
        bot::route("search my memories for deadlines"),
        ("!memories", "deadlines")
    );
    b.set_consent("UA", false)?;
    assert!(b.db.search_notes("obs:C:1:", "unrelated")?.is_empty());
    Ok(())
}

fn observer_fixture() -> Result<Arc<Bot>> {
    let b = fixture();
    b.db.put("watch:C:1", &json!({"active":true,"generation":"g"}), DAY)?;
    for (i, text) in [
        "We need the mobile checkout ready by Friday before the demo.",
        "Does the simulator work on this version?",
        "The iOS build passed on the staging phone.",
        "Could you check that again later?",
    ]
    .into_iter()
    .enumerate()
    {
        b.queue_observation("C", "1", "UA", &format!("1.{i}"), text, &json!("g"))?;
    }
    Ok(b)
}

#[tokio::test]
async fn observer_is_incremental_scoped_and_correctable() -> Result<()> {
    let b = observer_fixture()?;
    b.db.put(
        "fixture:ai",
        &json!(r#"[[0,"deadline",null],[2,"verified",null],[5,"other",null]]"#),
        DAY,
    )?;
    b.reflect_pending().await?;
    assert_eq!(b.db.live_count("obs:")?, 2);
    b.reflect_pending().await?;
    assert_eq!(b.db.get("mock:ai")?, 1);
    for i in 4..=7 {
        b.queue_observation(
            "C",
            "1",
            "UA",
            &format!("1.{i}"),
            &format!("The mobile checkout deadline moved to Monday, sprint {i}."),
            &json!("g"),
        )?;
    }
    b.db.put("fixture:ai", &json!(r#"[[0,"correction",1]]"#), DAY)?;
    b.reflect_pending().await?;
    let recalled = b.thread_notes("C", "1", "UB", "recall", "mobile checkout deadline")?;
    assert!(
        recalled.contains("Monday") && !recalled.contains("Friday"),
        "{recalled}"
    );
    assert!(
        b.thread_notes("C", "1", "UB", "!notes", "")?
            .contains("superseded")
    );
    assert!(
        !b.thread_notes("C", "2", "UB", "recall", "checkout")?
            .contains("Monday")
    );
    assert_eq!(b.feature_limit("memory")?, 1_000_000);
    b.set_consent("UA", false)?;
    assert_eq!(b.db.live_count("obs:")?, 0);
    assert_eq!(b.db.live_count("input:observer:")?, 0);
    Ok(())
}

#[tokio::test]
async fn background_memory_skips_revoked_or_disabled_threads() -> Result<()> {
    let b = observer_fixture()?;
    b.db.put("fixture:ai", &json!("[]"), DAY)?;
    b.set_consent("UA", false)?;
    b.reflect_pending().await?;
    assert!(b.db.get("mock:ai")?.is_null());
    let b = observer_fixture()?;
    b.db.put("fixture:ai", &json!("[]"), DAY)?;
    b.policy("memory", "off", 100)?;
    b.reflect_pending().await?;
    assert!(b.db.get("mock:ai")?.is_null());
    Ok(())
}

#[tokio::test]
#[ignore = "Live OpenAI with synthetic samples, no Slack delivery"]
async fn live_observer_maintains_original_evidence() -> Result<()> {
    dotenvy::dotenv().ok();
    let b = observer_fixture()?;
    b.reflect_pending().await?;
    let result = b.thread_notes("C", "1", "UA", "!notes", "")?;
    println!("{result}");
    assert!(
        result.contains("Friday")
            && result.contains("staging phone")
            && !result.contains("check that again")
    );
    Ok(())
}

#[tokio::test]
async fn active_project_recall_across_dm_threads_respects_forget_and_scope() -> Result<()> {
    let b = fixture();
    b.project("UA", "work on project orbit")?;
    b.db.put("watch:D1:1", &json!({"active":true,"generation":"g"}), DAY)?;
    b.db.put("fixture:ai", &json!(r#"[[0,"constraint",null]]"#), DAY)?;
    for i in 1..=4 {
        b.queue_observation(
            "D1",
            "1",
            "UA",
            &format!("1.{i}"),
            &format!("The mobile export needs an offline fallback for region {i}."),
            &json!("g"),
        )?;
    }
    b.reflect_pending().await?;
    assert!(b.recalled("UA", "mobile export")?.contains("region 1"));
    assert!(b.recalled("UB", "mobile export")?.is_empty());
    assert!(
        b.project("UA", "show project orbit")?
            .unwrap()
            .contains("archives/D1/p11")
    );
    b.project("UA", "end project focus")?;
    assert!(b.recalled("UA", "mobile export")?.is_empty());
    b.project("UA", "forget project orbit")?;
    assert!(b.db.list("obs:D1:")?.is_empty());
    Ok(())
}

#[tokio::test]
async fn ordinary_chat_auto_observes_without_a_memory_command() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("okay"), DAY)?;
    let msg = "Our offline export has to support the old Android client until the end of June.";
    b.handle(&mention("UA", "1.1", msg)).await?;
    let key = "input:observer:C1:1.0:queue:UA";
    let mut batch = b.db.get(key)?;
    assert_eq!(batch["turns"][0][1], msg);
    batch["at"] = json!(now() - 110);
    b.db.put(key, &batch, 600)?;
    b.db.put("fixture:ai", &json!(r#"[[0,"constraint",null]]"#), DAY)?;
    b.reflect_pending().await?;
    assert!(
        b.thread_notes("C1", "1.0", "UB", "recall", "Android")?
            .contains(msg)
    );
    b.db.put("fixture:ai", &json!("example"), DAY)?;
    b.handle(&mention(
        "UA",
        "1.2",
        "what's our Android compatibility constraint again?",
    ))
    .await?;
    let data = b.db.get("mock:input")?.to_string();
    assert_eq!(data.matches(msg).count(), 1, "{data}");
    Ok(())
}

fn relay_setup() -> Result<Arc<Bot>> {
    let b = fixture();
    for (id, name) in [("UOTHER", "Alex"), ("UTHIRD", "Lee")] {
        b.db.put(
            &format!("fixture:users.info:{id}"),
            &json!({"user":{"id":id,"team_id":b.team,"deleted":false,"is_bot":false,"name":name}}),
            DAY,
        )?;
    }
    b.db.put(
        "fixture:conversations.open",
        &json!({"channel":{"id":"DDEST1"}}),
        DAY,
    )?;
    Ok(b)
}

fn direct(user: &str, ts: &str, text: &str) -> Value {
    json!({"event":{"user":user,"type":"message","channel":"DTEST1","ts":ts,"text":text}})
}

#[tokio::test]
async fn relay_binds_signed_sender_recipient_and_exact_body_once() -> Result<()> {
    let b = relay_setup()?;
    b.handle(&direct(
        "UOTHER",
        "1.1",
        "please dm <@UTHIRD>: ready &amp; shipped",
    ))
    .await?;
    let preview = b.db.take("mock:chat.postMessage")?;
    assert_eq!(
        preview["blocks"][1]["text"]["text"], "ready & shipped",
        "{preview}"
    );
    assert!(b.db.get("mock:conversations.open")?.is_null() && b.db.get("mock:ai")?.is_null());
    let key = &preview["blocks"][2]["elements"][0]["value"];
    let click = |u: &str, c: &str| json!({"type":"block_actions","user":{"id":u},"channel":{"id":c},"message":{"ts":"999.1"},"actions":[{"action_id":"relay_send","value":key}]});
    b.handle(&click("UOWNER", "DTEST1")).await?;
    b.handle(&click("UOTHER", "DWRONG")).await?;
    assert!(b.db.get("mock:chat.postMessage")?.is_null());
    b.handle(&click("UOTHER", "DTEST1")).await?;
    assert_eq!(b.db.take("mock:conversations.open")?["users"], "UTHIRD");
    let posted = b.db.take("mock:chat.postMessage")?;
    assert_eq!(posted["channel"], "DDEST1");
    assert_eq!(posted["username"], "Alex via Breezy");
    assert_eq!(posted["blocks"][1], preview["blocks"][1]);
    assert!(s(&posted["text"]).contains("UOTHER"));
    assert_eq!(posted["mrkdwn"], false);
    b.handle(&click("UOTHER", "DTEST1")).await?;
    assert!(
        b.db.get("mock:conversations.open")?.is_null()
            && b.db.get("mock:chat.postMessage")?.is_null()
    );
    assert!(b.db.get("history:DTEST1:1.1:UOTHER")?.is_null());
    Ok(())
}

#[tokio::test]
async fn relay_discards_and_rechecks_mutes_profiles_and_consent() -> Result<()> {
    for mode in ["cancel", "mute", "stranger", "optout", "renamed", "stop"] {
        let b = relay_setup()?;
        b.handle(&direct(
            "UOTHER",
            "1.1",
            "send as me to <@UTHIRD> check this",
        ))
        .await?;
        let preview = b.db.take("mock:chat.postMessage")?;
        let key = s(&preview["blocks"][2]["elements"][0]["value"]);
        assert!(!key.is_empty());
        match mode {
            "mute" => b.handle(&direct("UTHIRD", "1.2", "stop relay DMs")).await?,
            "optout" => b.set_consent("UOTHER", false)?,
            "stop" => {
                b.db.put("stopped", &json!(true), DAY)?;
            }
            "stranger" | "renamed" => {
                let mut p = b.db.get("fixture:users.info:UTHIRD")?;
                if mode == "stranger" {
                    p["user"]["is_stranger"] = json!(true);
                } else {
                    p["user"]["name"] = json!("Changed");
                }
                b.db.put("fixture:users.info:UTHIRD", &p, DAY)?;
            }
            _ => (),
        }
        b.db.take("mock:chat.postMessage")?;
        b.finish_relay("UOTHER", "DTEST1", key, "999.1", mode != "cancel")
            .await?;
        assert!(b.db.get("mock:chat.postMessage")?.is_null(), "{mode}");
    }
    Ok(())
}

fn vectors(axes: &[usize]) -> Value {
    let mut data = vec![];
    for (index, axis) in axes.iter().enumerate().rev() {
        let mut v = vec![0.; 256];
        v[*axis] = 1.;
        data.push(json!({"index":index,"embedding":v}));
    }
    json!({"data":data})
}

#[tokio::test]
async fn semantic_search_scopes_reuses_and_invalidates_vectors() -> Result<()> {
    let b = fixture();
    let key = "memo:UA:a";
    b.db.put(key, &json!({"id":"a","text":"We travel by train"}), DAY)?;
    b.db.put(
        "memo:UA:b",
        &json!({"id":"b","text":"Unrelated budget"}),
        DAY,
    )?;
    b.db.put("memo:UB:c", &json!({"id":"c","text":"another user"}), DAY)?;
    b.db.put("fixture:vectors", &vectors(&[0, 0, 1]), DAY)?;
    b.handle(&direct(
        "UA",
        "1.1",
        "search my memories for transportation",
    ))
    .await?;
    let posted = b.db.take("mock:chat.postMessage")?.to_string();
    assert!(
        posted.contains("travel by train") && !posted.contains("budget"),
        "{posted}"
    );
    let params = b.db.take("mock:vectors")?;
    assert_eq!(params["input"].as_array().unwrap().len(), 3);
    assert!(!params.to_string().contains("another user"));
    assert_eq!(b.db.note_vector(key)?.unwrap().len(), 256);
    b.db.put("fixture:vectors", &vectors(&[0]), DAY)?;
    b.handle(&direct("UA", "1.2", "search my memories for commuting"))
        .await?;
    assert_eq!(b.db.take("mock:vectors")?["input"], json!(["commuting"]));
    b.handle(&direct("UA", "1.3", "search my memories for train"))
        .await?;
    assert!(b.db.take("mock:vectors")?.is_null());
    b.db.put(key, &json!({"id":"a","text":"We fly"}), DAY)?;
    assert!(b.db.note_vector(key)?.is_none());
    b.db.clear("memo:UA:")?;
    assert!(b.db.note_vector("memo:UA:b")?.is_none());
    Ok(())
}

#[tokio::test]
async fn semantic_thread_recall_excludes_obsolete_forgotten_and_foreign_notes() -> Result<()> {
    let b = fixture();
    for (channel, ts, user, body) in [
        ("C1", "1.1", "UA", "forgotten"),
        ("C1", "1.2", "UA", "obsolete"),
        ("C2", "1.3", "UA", "private"),
        ("C1", "1.4", "UB", "opted out"),
        ("C1", "1.5", "UA", "Rail service"),
    ] {
        b.db.put(
            &format!("obs:{channel}:1.0:{ts}:{user}"),
            &json!({"id":ts,"ts":ts,"user":user,"body":body}),
            DAY,
        )?;
    }
    b.db.supersede("obs:C1:1.0:1.2:UA", "obs:C1:1.0:1.5:UA")?;
    b.db.put("forgot:history:C1:1.0:UA", &json!("1.1"), DAY)?;
    b.db.put("observing:UB", &json!(false), DAY)?;
    b.db.put("fixture:vectors", &vectors(&[0, 0]), DAY)?;
    b.handle(&mention("UA", "1.6", "search thread notes for transit"))
        .await?;
    assert_eq!(
        b.db.take("mock:vectors")?["input"],
        json!(["transit", "Rail service"])
    );
    assert!(
        b.db.get("mock:chat.postMessage")?
            .to_string()
            .contains("/C1/p15")
    );
    b.db.put("access:memory", &json!("off"), DAY)?;
    assert!(
        b.semantic_recall("UA", "C1", "1.0", "transit", semantic::Scope::Thread)
            .await?
            .is_empty()
    );
    assert!(b.db.get("mock:vectors")?.is_null());
    Ok(())
}

#[tokio::test]
#[ignore = "Uses the configured OpenAI account with synthetic text only"]
async fn live_synthetic_recall() -> Result<()> {
    dotenvy::dotenv().ok();
    let b = fixture();
    b.db.put("fixture:live_vectors", &json!(true), DAY)?;
    b.memory(
        "UA",
        "D1",
        "!remember",
        "Our production database is PostgreSQL.",
    )?;
    b.memory("UA", "D1", "!remember", "Ship the new logo on Thursday.")?;
    let found = b
        .semantic_recall(
            "UA",
            "D1",
            "1.0",
            "Which SQL engine powers the live service?",
            semantic::Scope::Personal,
        )
        .await?;
    assert!(
        found.contains("PostgreSQL") && !found.contains("logo"),
        "{found}"
    );
    assert!(b.usage_today()?["input"].as_u64().unwrap_or_default() > 0);
    Ok(())
}

#[tokio::test]
async fn visual_recall_uses_only_verified_dm_answer_excerpts() -> Result<()> {
    let b = fixture();
    let file = json!({"file":{"id":"F12345","user":"UA","url_private_download":"https://files.slack.com/files-pri/x","mimetype":"image/png","size":10,"is_external":false},"fixture_bytes":"private-image"});
    b.db.put("fixture:files.info", &file, DAY)?;
    b.db.put(
        "fixture:ai",
        &json!("The build failed on the linking step.\nSecond paragraph."),
        DAY,
    )?;
    let mut event = direct("UA", "1.1", "explain this error");
    event["event"]["files"] = json!([{"id":"F12345"}]);
    b.handle(&event).await?;
    let saved = b.db.get("visual:UA:DTEST1:1.1")?;
    assert_eq!(saved["excerpt"], "The build failed on the linking step.");
    assert!(
        !saved.to_string().contains("private-image") && !saved.to_string().contains("files.slack")
    );
    let prompt = "what failed in my previous screenshot?";
    b.handle(&direct("UA", "2.1", prompt)).await?;
    let input = b.db.get("mock:input")?.to_string();
    assert!(
        input.contains("linking step") && !input.contains("image_url"),
        "{input}"
    );
    assert!(
        b.visual_context("UB", "DTEST1", "1.1", prompt)
            .await?
            .is_empty()
    );
    assert!(
        b.visual_context("UA", "C1", "1.1", prompt)
            .await?
            .is_empty()
    );
    b.project("UA", "work on project portal")?;
    assert!(
        b.visual_context("UA", "DTEST1", "1.1", prompt)
            .await?
            .is_empty()
    );
    b.project("UA", "end project focus")?;
    b.db.take("fixture:files.info")?;
    assert!(
        b.visual_context("UA", "DTEST1", "1.1", prompt)
            .await?
            .is_empty()
    );
    b.memory("UA", "DTEST1", "!clear_memory", "")?;
    assert_eq!(b.db.live_count("visual:UA:")?, 0);
    Ok(())
}

#[tokio::test]
async fn paraphrased_followup_uses_semantic_notes_with_preferences_and_falls_back() -> Result<()> {
    let b = fixture();
    b.db.put("fixture:ai", &json!("Use rail."), DAY)?;
    b.db.put(
        "memo:UA:a",
        &json!({"id":"a","text":"I prefer concise answers"}),
        DAY,
    )?;
    b.db.put(
        "memo:UA:b",
        &json!({"id":"b","text":"Take the train from Brussels"}),
        DAY,
    )?;
    b.db.put("fixture:vectors", &vectors(&[0, 1, 0]), DAY)?;
    b.handle(&direct("UA", "1.1", "How are we getting there again?"))
        .await?;
    let input = b.db.take("mock:input")?.to_string();
    assert!(
        input.contains("train from Brussels") && input.contains("concise answers"),
        "{input}"
    );
    b.db.take("mock:vectors")?;
    b.db.put(
        "fixture:vectors",
        &json!({"data":[{"index":0,"embedding":[0]}]}),
        DAY,
    )?;
    b.handle(&direct("UA", "2.2", "What was our departure city?"))
        .await?;
    assert!(!b.db.get("mock:input")?.to_string().contains("Brussels"));
    assert!(b.db.take("mock:vectors")?.is_object());
    b.handle(&direct("UA", "3.3", "how do dunes form?")).await?;
    assert!(b.db.get("mock:vectors")?.is_null());
    Ok(())
}

#[tokio::test]
async fn relay_rejects_self_bots_external_and_excess_messages() -> Result<()> {
    let b = relay_setup()?;
    for target in ["UOTHER", "UBOT123", "USLACKBOT", "UUNKNOWN"] {
        assert!(
            b.preview_relay("UOTHER", "DTEST1", "1.1", &format!("<@{target}> hi"))
                .await
                .is_err()
        );
    }
    assert!(
        b.preview_relay("UOTHER", "C1111", "1.1", "<@UTHIRD> hi")
            .await
            .is_err()
    );
    assert!(
        b.preview_relay("UOTHER", "DTEST1", "1.1", "<@UTHIRD> api key=example")
            .await
            .is_err()
    );
    let profile = b.db.get("fixture:users.info:UTHIRD")?;
    let mut other = profile.clone();
    other["user"]["team_id"] = json!("T0001");
    b.db.put("fixture:users.info:UTHIRD", &other, DAY)?;
    assert!(
        b.preview_relay("UOTHER", "DTEST1", "1.1", "<@UTHIRD> hi")
            .await
            .is_err()
    );
    b.db.put("fixture:users.info:UTHIRD", &profile, DAY)?;
    assert_eq!(b.db.live_count("input:relay:")?, 0);
    for attempt in 1..=4 {
        b.preview_relay("UOTHER", "DTEST1", "1.1", "<@UTHIRD> hello")
            .await?;
        let draft = b.db.take("mock:chat.postMessage")?;
        let key = s(&draft["blocks"][2]["elements"][0]["value"]);
        b.finish_relay("UOTHER", "DTEST1", key, "999.1", true)
            .await?;
        assert_eq!(
            b.db.take("mock:chat.postMessage")?.is_object(),
            attempt <= 3
        );
    }
    Ok(())
}

#[tokio::test]
async fn semantic_recall_pauses_under_budget_pressure_and_ignores_secrets() -> Result<()> {
    let b = fixture();
    b.memory("UA", "D1", "!remember", "The demo is on Friday.")?;
    b.memory("UA", "D1", "!remember", "private token=example")?;
    let search =
        |q: &'static str| b.semantic_recall("UA", "D1", "1.0", q, semantic::Scope::Personal);
    search("password reset").await?;
    assert!(b.db.get("mock:vectors")?.is_null());
    search("showcase").await?;
    assert_eq!(
        b.db.take("mock:vectors")?["input"],
        json!(["showcase", "The demo is on Friday."])
    );
    b.db.put(&b.db.month()?, &json!(21_000_000), DAY)?;
    search("showcase").await?;
    assert!(b.db.get("mock:vectors")?.is_null());
    assert!(
        b.memory("UA", "D1", "!memories", "demo")?
            .contains("Friday")
    );
    Ok(())
}
