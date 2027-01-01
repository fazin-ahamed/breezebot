// No paths supplied by Slack are opened. Search only the same sources compiled into this build.
use crate::{tools::notice, *};
use std::sync::OnceLock;
pub const REPO: &str = "fazin-ahamed/breezebot";
macro_rules! source_map {
    ($($file:literal),*) => { &[$(($file,include_str!($file))),*] }
}
const MODULES: &[(&str, &str)] = source_map!(
    "main.rs",
    "accounts.rs",
    "bot.rs",
    "agent.rs",
    "economy.rs",
    "emoji.rs",
    "budget.rs",
    "calls.rs",
    "canvas.rs",
    "runtime.rs",
    "identity.rs",
    "community.rs",
    "connectors.rs",
    "consent.rs",
    "control.rs",
    "intelligence.rs",
    "observations.rs",
    "programs.rs",
    "projects.rs",
    "thread.rs",
    "stream.rs",
    "tools.rs",
    "jobs.rs",
    "home.rs",
    "adaptive.rs",
    "admin.rs",
    "admin.js",
    "admin.css",
    "admin.html",
    "artifacts.rs",
    "browser.rs",
    "read_page.py",
    "gh_tasks.rs",
    "github.rs",
    "research.rs",
    "repository.rs",
    "repo_scan.py",
    "reflection.rs",
    "relay.rs",
    "semantic.rs",
    "reminders.rs",
    "schedule.rs",
    "store.rs",
    "workspace.rs"
);

pub fn build() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        use sha2::Digest;
        let mut hash = Sha256::new();
        for (name, body) in MODULES {
            hash.update(name.as_bytes());
            hash.update([0]);
            hash.update(body.as_bytes());
            hash.update([0]);
        }
        cut(&hex::encode(hash.finalize()), 12)
    })
}
pub fn implementation(query: &str) -> Result<String> {
    let q = query.trim().strip_prefix("src/").unwrap_or(query.trim());
    ensure!(
        q.len() <= 100 && !q.chars().any(char::is_control),
        "invalid selector"
    );
    if q.is_empty() {
        return Ok(format!(
            "Rust build {} · src/\n{}",
            build(),
            MODULES.iter().map(|v| v.0).collect::<Vec<_>>().join(" ")
        ));
    }
    let (file, term) = q.split_once(' ').unwrap_or((q, ""));
    let selected = MODULES.iter().any(|v| v.0 == file);
    if !selected && (q.contains('/') || q.starts_with('.') || q.len() < 3) {
        return Err(notice("Choose a deployed module or a search term."));
    }
    let term = if selected { term } else { q }.to_ascii_lowercase();
    let mut rows = vec![];
    for (name, body) in MODULES {
        if selected && file != *name {
            continue;
        }
        for (index, line) in body.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            if term.is_empty() {
                if !line.contains("fn ") && !line.starts_with("function ") {
                    continue;
                }
            } else if !line.to_ascii_lowercase().contains(&term) {
                continue;
            }
            rows.push(format!("{name}:{} {}", index + 1, cut(line, 150)));
            if rows.len() == 12 {
                break;
            }
        }
        if rows.len() == 12 {
            break;
        }
    }
    Ok(if rows.is_empty() {
        "No matching lines in the deployed source index.".into()
    } else {
        rows.join("\n")
    })
}
pub fn asks_about_self(q: &str) -> bool {
    [
        "your code",
        "your repo",
        "your source",
        "your implementation",
        "your own code",
        "your harness",
        "your budget",
        "improve yourself",
        "your learning",
        "your features",
        "your own tools",
        "your own memory",
        "your limits",
        "your memory",
        "your tools",
        "your model",
        "how do you work",
        "how are you built",
        "your deployment",
        "breezy's",
        "breezy’s",
        "your spending",
        "your sandbox",
        "your remaining",
        "how do you decide",
        "how do you handle",
        "your token efficiency",
        "your own repo",
        "your github",
        "your running build",
        "your capabilities",
        "your architecture",
    ]
    .iter()
    .any(|term| q.contains(term))
}

impl Bot {
    pub fn balance(&self) -> Result<Value> {
        let m = self.db.month()?;
        let used = self.db.get(&m)?.as_i64().unwrap_or_default();
        let left = (budget::LIMIT - used).max(0);
        let images = self
            .db
            .get(&format!("images:{m}"))?
            .as_i64()
            .unwrap_or_default();
        let (forecast, low) = self.pace()?;
        Ok(
            json!({"available":(left-budget::BUFFER).max(0),"remaining":left,"spent":used,"forecast":forecast,
            "image_attempts_left":(budget::IMAGE_LIMIT-images).max(0),"economy":low}),
        )
    }
    pub fn balance_text(&self) -> Result<String> {
        let v = self.balance()?;
        let usd = |k: &str| v[k].as_i64().unwrap_or_default() as f64 / 1e6;
        Ok(format!(
            "USD {:.3} left of $25 this UTC month · USD {:.3} available after the $1.25 buffer\nUSD {:.3} used or reserved · USD {:.2} projected · {} mode\n{} image attempts left, subject to the image and workspace budgets.",
            usd("remaining"),
            usd("available"),
            usd("spent"),
            usd("forecast"),
            if v["economy"] == true {
                "economy"
            } else {
                "normal"
            },
            v["image_attempts_left"]
        ))
    }
    pub fn identity(&self, owner_dm: bool) -> Result<String> {
        let mut brief = format!(
            "Breezy {} · Rust on Hack Club Nest · source build {}\nhttps://github.com/{REPO} · GitHub may differ from the deployed build.\n{} for hard tasks, GPT-6.1 Terra for quick replies, Luna for routing. One persistent Instabox VM.",
            env!("CARGO_PKG_VERSION"),
            build(),
            tools::model()
        );
        if owner_dm {
            brief.push_str(&format!(
                "\n{}\n{}\n{} saved skills · {} retained jobs · {} local responses today.",
                self.balance_text()?,
                self.vm_status()?,
                self.db.live_count("skill:")?,
                self.db.live_count("work:")?,
                self.metric_today("local")
            ));
            brief.push_str(&format!(
                "\n{}",
                s(&self.automatic_status()?["description"])
            ));
            let machine = self.db.get("machine")?;
            if let Some(state) = machine["state"].as_str() {
                brief.push_str(&format!(
                    " Last VM observation · {state} at {} UTC.",
                    jiff::Timestamp::from_second(machine["at"].as_i64().unwrap_or_default())?
                        .strftime("%F %T")
                ));
            }
        }
        Ok(brief)
    }
    pub fn available_tools(&self, user: &str, channel: &str) -> Result<String> {
        let owner = self.privileged(user, channel);
        let mut items = vec![
            "joined Slack channels, paged posts and thread replies via a channel tag or permalink. Private content only for verified members in that channel or a DM",
            "project guides, live YSWS catalogs and emoji search",
            "shared file listings, attachments, canvas sections, emoji reactions and thread notes",
            "read-only public GitHub links",
            "math and conversions",
            "file exports",
        ];
        if user == self.owner
            && !var("INSTABOX_MACHINE_ID").is_empty()
            && !var("INSTABOX_API_KEY").is_empty()
            && self.permitted("code").is_ok()
        {
            items.push("Instabox read-only search across public GitHub repos");
        }
        let grants = self.db.get("directory:grants")?;
        if grants[0] == true {
            items.push("member profiles")
        } else {
            items.push("tagged account links")
        }
        if grants[1] == true {
            items.push("Slack name search on eligible events")
        }
        if channel.starts_with('D') {
            if accounts::configured() {
                items.push("personal GitHub reads and confirmed changes")
            }
            items.extend([
                "project notes",
                "reminders",
                "background jobs and timed follow-ups",
            ])
        } else {
            items.push("this channel’s history");
            if grants[7] == true {
                items.push("channel pins");
            }
            if grants[8] == true {
                items.push("channel bookmarks");
            }
        }
        if !var("OPENAI_API_KEY").is_empty() {
            for (name, title) in [
                ("quick", "quick replies"),
                ("deep", "deep reasoning"),
                ("web", "web search"),
                ("image", "image generation"),
                ("brief", "recaps"),
            ] {
                let mode = self.db.get(&format!("access:{name}"))?;
                if mode != "off"
                    && (mode != "owner" || user == self.owner)
                    && self.feature_limit(name)? > 0
                {
                    items.push(title)
                }
            }
        }
        if owner {
            if !var("AGENTMAIL_API_KEY").is_empty() && !var("AGENTMAIL_INBOX").is_empty() {
                items.push("AgentMail inbox and reviewed email drafts")
            }
            if grants[5] == true {
                items.push("Slack profile email by tag");
            }
            if grants[6] == true {
                items.push("reviewed posts as you via Breezy");
            }
            items.push("private search with Slack authorization");
            items.push("reviewed canvas section edits");
            items.push("local emoji preparation and #emojibot handoff");
            items.extend([
                "public Slack activity",
                "deployed source inspection",
                "admin controls",
            ]);
            if !var("GITHUB_TOKEN").is_empty() && github::allowed(REPO, &var("GITHUB_REPOS")) {
                items.push("GitHub reviews, tested self-fixes and PR previews")
            }
            if !var("INSTABOX_MACHINE_ID").is_empty() && !var("INSTABOX_API_KEY").is_empty() {
                items.push("Instabox and browser")
            }
        }
        Ok(format!(
            "here i can use {}. paid tools depend on remaining limits.",
            items.join(", ")
        ))
    }
    pub fn self_reply(&self, user: &str, channel: &str, lower: &str) -> Result<Option<String>> {
        let q = lower.trim_end_matches(['?', '.', '!']);
        let dm = self.privileged(user, channel);
        if matches!(
            q,
            "what have you learned"
                | "are you learning"
                | "how do you learn"
                | "how do you improve yourself"
                | "show learning status"
                | "are you improving yourself"
        ) {
            let mode = if self.db.get(&format!("learning:{user}"))? == false {
                "paused"
            } else {
                "on"
            };
            let mut text = format!(
                "learning is {mode} for you. i use feedback to tune replies. channel corrections stay in their thread. DM “show my memories” to see your preferences."
            );
            if dm {
                let status = self.automatic_status()?;
                text.push_str(&format!("\n{} active thread notes · {} learned styles · {} open feedback groups\n{}\nrepo · https://github.com/{REPO} · build {}",self.db.live_count("obs:")?,self.db.live_count("learned:")?,self.db.live_count("request:")?,s(&status["description"]),build()));
            }
            return Ok(Some(text));
        }
        if matches!(
            q,
            "what tools can you use"
                | "what tools do you have"
                | "what all tools dyh"
                | "what can you do"
                | "what can u do"
                | "show your tools"
                | "which tools are enabled"
        ) {
            return Ok(Some(self.available_tools(user, channel)?));
        }
        if matches!(
            q,
            "your repo"
                | "your github"
                | "what's your repo"
                | "what’s your repo"
                | "what is your repo"
                | "where's your repo"
                | "where is your repo"
                | "where is your source code"
                | "show your repo"
                | "show me your repo"
                | "link your repo"
                | "what's your github"
                | "what is your github"
                | "what's your source code"
                | "what are you built with"
                | "where are you hosted"
                | "what build are you running"
                | "what version are you running"
                | "who are you"
                | "describe yourself"
                | "what do you know about yourself"
                | "show your runtime"
                | "what model are you using"
                | "what model are you"
        ) {
            return Ok(Some(self.identity(dm)?));
        }
        if matches!(
            q,
            "what's your budget"
                | "how much do you have left"
                | "how much budget is left"
                | "how much of the budget is left"
                | "how much budget do u have left"
                | "budget leftover"
                | "how much budget left"
                | "how much budget do you have left"
                | "how much money do you have left"
                | "how much is left in your budget"
                | "budget left"
                | "show your budget"
                | "what's left in your budget"
                | "how many images are left"
                | "what is your budget"
                | "how much have you spent"
                | "how much budget is remaining"
                | "how much of your budget is left"
        ) {
            return Ok(Some(if dm {
                self.balance_text()?
            } else {
                "my shared AI budget is $25 per UTC month, with up to 20 image attempts. exact spending is available in the owner DM.".into()
            }));
        }
        if dm
            && matches!(
                q,
                "how can you improve"
                    | "how can you improve yourself"
                    | "review your performance"
                    | "audit yourself"
            )
        {
            let mut largest = ("none", 0);
            let month = self.db.month()?;
            for feature in economy::FEATURES {
                let cost = self
                    .db
                    .get(&format!("{month}:{feature}"))?
                    .as_i64()
                    .unwrap_or_default();
                if cost > largest.1 {
                    largest = (feature, cost);
                }
            }
            let hint = match largest.0 {
                "web" => {
                    "Check freshness rules and cache hits in economy.rs before increasing search calls."
                }
                "deep" | "code" => {
                    "Review escalation rules in agent.rs and failed comparisons in github.rs."
                }
                "decision" => {
                    "Check local routing and false replies before changing the participation threshold."
                }
                _ => {
                    "Inspect context selection in agent.rs and feedback before changing the default style."
                }
            };
            return Ok(Some(format!(
                "{}\nLargest recorded feature · {} (USD {:.4})\n{}\n{}\n{hint}\nI can trial reply changes, share proven skills and open pull requests for eligible tested fixes. Merges and deployments stay separate.",
                self.balance_text()?,
                largest.0,
                largest.1 as f64 / 1e6,
                self.performance()?,
                self.diagnostics()?
            )));
        }
        Ok(None)
    }
}

// Signed requests only. Group product feedback without exporting other
// members' conversation text, channel IDs or links to the owner dashboard.
impl Bot {
    pub fn product_feedback(
        &self,
        user: &str,
        channel: &str,
        prompt: &str,
    ) -> Result<Option<String>> {
        let q = prompt.to_ascii_lowercase();
        let bug = q.starts_with("bug report:") || q.starts_with("report a bug:");
        let request = q.starts_with("feature request:")
            || q.starts_with("suggestion:")
            || [
                "add this feature",
                "add a feature",
                "implement this feature",
                "implement that feature",
                "add the ability",
                "teach yourself to",
                "update your tools",
                "improve your own",
                "add to your tools",
            ]
            .iter()
            .any(|phrase| q.contains(phrase))
            || (q.contains("feature") && q.contains("implement it"));
        if !bug && !request
            || prompt.len() > 2000
            || prompt.starts_with(['!', '>', '`'])
            || (!bug
                && !q.starts_with("feature request:")
                && !q.starts_with("suggestion:")
                && (q.contains("github.com/")
                    || q.contains("my app")
                    || q.contains("my repo")
                    || q.contains("my project")
                    || q.contains("my bot")))
        {
            return Ok(None);
        }
        let area = [
            (
                "Slack history",
                &["channel", "search slack", "through slack", "thread replies"][..],
            ),
            ("Memory", &["learn", "remember", "memory"]),
            ("GitHub", &["github", "repo"]),
            ("Sandbox", &["sandbox", "instabox"]),
            ("Images", &["image", "screenshot"]),
            ("Reply format", &["links", "format", "markdown"]),
            ("Participation", &["mention", "respond", "reply"]),
        ]
        .into_iter()
        .find(|(_, terms)| terms.iter().any(|w| q.contains(w)))
        .map_or("General", |(name, _)| name);
        let kind = if bug { "Bug" } else { "Suggestion" };
        let mut reply = String::new();
        if area == "Slack history" && !bug {
            reply.push_str("i can already check recent posts and replies in channels i’ve joined. tag a channel or paste a thread link. for a private channel, i verify membership and only answer there or in the member’s DM.\n\n");
        }
        if self.db.get(&format!("learning:{user}"))? == false {
            reply.push_str("learning is paused, so i didn’t save this feedback.");
            return Ok(Some(reply));
        }
        let detailed = self.privileged(user, channel)
            && !projects::private(prompt)
            && !prompt.contains(['<', '>']);
        let detail = if detailed {
            cut(prompt, 360)
        } else {
            String::new()
        };
        let hash = intelligence::fingerprint(&[kind, area, &detail.to_lowercase()]);
        let key = &hash[..16];
        let record = format!("request:{key}");
        let existing = self.db.get(&record)?;
        if existing.is_null() && self.db.live_count("request:")? >= 48 {
            reply.push_str("the feedback list is full. i haven’t saved this yet.");
        } else {
            let count = self.db.count(&format!("reports:{key}"), 30 * DAY)?;
            self.db.put(
                &record,
                &json!({"id":key,"kind":kind,"area":area,"detail":detail,"count":count,"at":now()}),
                30 * DAY,
            )?;
            if detailed {
                reply.push_str(&format!(
                    "saved this for review in the admin panel for {REPO}. no code changed."
                ));
            } else {
                reply.push_str(&format!("flagged a {} under *{area}* for review. only the category and count are shared.",kind.to_ascii_lowercase()));
            }
        }
        Ok(Some(reply))
    }
}
