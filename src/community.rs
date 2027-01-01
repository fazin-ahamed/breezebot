// Public channel topics and Loadout's public docs index. Inject only a matching entry.
use crate::{tools::notice, *};

const GUIDE: &[(&[&str], &str)] = &[
    (
        &["loadout", "ore", "builder profile", "track xp"],
        "Loadout is a draft Hack Club YSWS. Choose Hardware, Systems, Tools or Compute. Projects earn Ore and Track XP. The draft connects XP to discounts on track items and coupons. #loadout for discussion, #loadout-help for support, #loadout-bulletin for announcements, #loadout-suggestions for ideas. Check #loadout-docs-public for rules and current status. https://hackclub.slack.com/archives/C0C92STM56C",
    ),
    (
        &["embassy", "hack club passport", "hack club id"],
        "Embassy is the Hack Club YSWS for shipping projects to earn a Hack Club ID and passport. See #embassy and https://embassy.hackclub.com/",
    ),
    (
        &["tty", "terminal apps"],
        "#tty is Hack Club’s YSWS for building terminal apps and TUIs. See #tty-bulletin for updates and https://tty.hackclub.com/",
    ),
    (
        &["hideout"],
        "Find Hideout in #hideout or at https://hideout.hackclub.com/. Check the current season there.",
    ),
    (
        &["tandem", "tandem-home"],
        "Tandem tracks time spent building with AI agents. See #tandem-home and https://tandem.fazin.surf/",
    ),
    (
        &["winds-cove", "cryne"],
        "Wind shares Cryne AI lab and personal project updates in #winds-cove. https://hackclub.slack.com/archives/C0BSYGPLLL8",
    ),
    (
        &["zrl-land"],
        "#zrl-land is Hack Club founder Zach Latta’s personal channel.",
    ),
    (
        &[
            "hackclub-ai",
            "hack club ai",
            "ai.hackclub.com",
            "hackclub ai",
        ],
        "Use #ai for general AI discussion. For Hack Club’s AI service, ask in a thread in #hackclub-ai. Docs https://docs.ai.hackclub.com and status https://status.ai.hackclub.com",
    ),
    (
        &["ysws"],
        "YSWS means You Ship, We Ship. #ysws is for ideas and discussion, #ysws-bulletin for announcements and #ask-the-ysws-orgs for organizer questions. https://ysws.hackclub.com",
    ),
    (
        &["nest", "hackclub.app"],
        "Nest is Hack Club’s hosting service. Ask hosting and outage questions in #nest-help. https://hackclub.app",
    ),
    (
        &["#ship", "ship channel"],
        "Share finished builds in #ship. Reply in threads. Attach an image or video and react with :scrappy: for https://hackclub.com/ship/",
    ),
];
fn relevant<'a>(q: &'a str) -> impl Iterator<Item = &'static str> + 'a {
    GUIDE
        .iter()
        .filter(move |(keys, _)| {
            keys.iter().any(|k| {
                q.match_indices(k).any(|(i, _)| {
                    !q[..i].ends_with(char::is_alphanumeric)
                        && !q[i + k.len()..].starts_with(char::is_alphanumeric)
                })
            })
        })
        .map(|(_, answer)| *answer)
}
pub fn facts(lower: &str) -> String {
    relevant(lower).take(2).collect::<Vec<_>>().join(" ")
}

pub fn instant(q: &str) -> Option<String> {
    let q = q.trim_end_matches(['?', '.', '!']).trim();
    if matches!(
        q,
        "what are the loadout tracks"
            | "what tracks does loadout have"
            | "how does loadout xp work"
            | "what is track xp"
            | "how does loadout work"
    ) {
        return Some("the draft has four tracks — Hardware, Systems, Tools and Compute. you earn Ore and Track XP by building. leveling up unlocks discounts on items in your track and coupons. https://hackclub.slack.com/archives/C0B9KCZU13N/p1797418959164009".into());
    }
    if matches!(q, "what is ore" | "what's ore") {
        return None;
    }
    if q.contains("loadout")
        && !q.contains("deployment")
        && (q.contains("docs") || q.starts_with("where ") || q.starts_with("how do i "))
        && !economy::fresh_only(q)
    {
        let page = [
            ("eligib", "eligibility"),
            ("track", "tracks"),
            ("research", "research"),
            ("ship", "shipping"),
            ("first project", "first-project"),
            ("build", "projects"),
        ]
        .iter()
        .find(|(k, _)| q.contains(k))
        .map(|x| x.1)
        .unwrap_or("start");
        return Some(format!(
            "the draft docs are in #loadout-docs-public. try https://loadout.dino.icu/docs/{page} or ask in #loadout-help."
        ));
    }
    let subject = [
        "what is ",
        "what's ",
        "whats ",
        "where is ",
        "where's ",
        "tell me about ",
        "what is the ",
        "what’s ",
    ]
    .iter()
    .find_map(|p| q.strip_prefix(p))?
    .trim_start_matches('#')
    .trim_end_matches(" by hack club");
    GUIDE
        .iter()
        .find(|(keys, _)| keys.contains(&subject))
        .map(|(_, a)| a.to_string())
}

pub fn tag(text: &str) -> Option<&str> {
    let mut ids = text
        .split("<@")
        .skip(1)
        .filter_map(|v| research::member(v.split_once('>')?.0.split('|').next()?).ok());
    let first = ids.next()?;
    ids.all(|u| u == first).then_some(first)
}

pub fn addressed(text: &str, id: &str) -> bool {
    text.split("<@").skip(1).any(|v| {
        v.split_once('>')
            .is_some_and(|(v, _)| v.split('|').next() == Some(id))
    })
}

pub fn clean(text: &str, id: &str) -> String {
    let mut result = String::new();
    let mut left = text;
    while let Some((start, rest)) = left.split_once("<@") {
        result.push_str(start);
        let Some((token, tail)) = rest.split_once('>') else {
            result.push_str("<@");
            left = rest;
            break;
        };
        let who = token.split('|').next().unwrap_or("");
        if who != id {
            result.push_str("<@");
            result.push_str(who);
            result.push('>');
        }
        left = tail;
    }
    result.push_str(left);
    result
        .trim()
        .trim_start_matches([',', ':'])
        .trim()
        .to_owned()
}

pub fn inline_label(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace(['|', '*', '~', '\n', '\r', '`'], " ")
}

pub fn profile_question(q: &str) -> bool {
    q.contains("<@")
        && [
            "timezone",
            "time zone",
            "what time is it for",
            "local time",
            "pronouns",
            "slack profile",
            "slack status",
            "job title",
        ]
        .iter()
        .any(|word| q.contains(word))
}

pub fn asks_activity(q: &str) -> bool {
    q.contains("background check")
        || q.contains("bg check")
        || q.contains("public activity")
        || q.contains("check on ")
        || q.starts_with("!background ")
        || tagged_research(q)
}

// Only the current signed message can select a subject. A mention may also
// be the listener ("hey @Sam, …") or a recipient ("send this to @Sam").
fn tagged_research(q: &str) -> bool {
    let Some((before, tail)) = q.split_once("<@") else {
        return false;
    };
    let Some((_, after)) = tail.split_once('>') else {
        return false;
    };
    let before = before.trim_end();
    if before.is_empty() || before.starts_with(['!', '>', '`']) {
        return false;
    }
    let task = before.split_whitespace().collect::<Vec<_>>().join(" ");
    let task = task.strip_prefix("please ").unwrap_or(&task);
    let task = [
        "can u ",
        "can you ",
        "could you ",
        "could u ",
        "pls ",
        "please ",
        "breezy, ",
        "breezy ",
    ]
    .iter()
    .find_map(|prefix| task.strip_prefix(prefix))
    .unwrap_or(task);
    let task = task
        .strip_prefix("do some ")
        .or_else(|| task.strip_prefix("do "))
        .unwrap_or(task);
    let task = task.trim_start_matches("deep ");
    matches!(
        task,
        "research"
            | "research about"
            | "research on"
            | "look into"
            | "look up"
            | "find out about"
            | "tell me about"
            | "what do you know about"
            | "what do u know about"
            | "check out"
            | "search slack for"
            | "what has"
            | "what's"
            | "what did"
            | "what does"
            | "what is"
            | "has"
            | "did"
            | "what projects has"
            | "show me posts by"
            | "find posts by"
            | "what can you tell me about"
    ) && (!matches!(task, "what's" | "what is" | "did" | "has")
        || [
            "built",
            "worked",
            "shipped",
            "made",
            "doing",
            "posted",
            "said",
            "say",
            "working",
            "write",
            "written",
            "review",
            "project",
            "contribut",
            "building",
            "make",
            "ship",
        ]
        .iter()
        .any(|w| after.contains(w)))
}

// For a second question the model may recognize a reference, never select
// a person. Only a signed owner's previous tag in this conversation qualifies.
fn person_reference(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric()).any(|w| {
        matches!(
            w,
            "they" | "them" | "their" | "he" | "she" | "him" | "her" | "his"
        )
    })
}
fn refers_back(q: &str) -> bool {
    let text = q.trim_end_matches(['?', '.', '!', ' ']);
    ["bg check", "background check", "public activity"]
        .iter()
        .any(|term| {
            text.rsplit_once(term).is_some_and(|(_, tail)| {
                matches!(
                    tail.trim(),
                    "" | "by" | "on them" | "on him" | "on her" | "on this person"
                )
            })
        })
}

pub fn pointer(q: &str) -> bool {
    (q.starts_with("<@") && research::member(q).is_ok())
        || tag(q).is_some()
            && q.split_once('>').is_some_and(|(_, t)| {
                matches!(
                    t.trim()
                        .trim_end_matches(['?', '.', '!'])
                        .to_ascii_lowercase()
                        .as_str(),
                    "this guy"
                        | "this person"
                        | "them"
                        | "this one"
                        | "him"
                        | "her"
                        | "who is this"
                )
            })
}
fn directory_query(lower: &str) -> Option<&str> {
    let q = lower
        .trim_end_matches(['?', '.', '!'])
        .trim_start_matches("can u ")
        .trim_start_matches("can you ")
        .trim_start_matches("do a ")
        .trim_start_matches("run a ")
        .trim_start_matches("full on ")
        .trim_start_matches("full ");
    let term = [
        "who is ",
        "who's ",
        "whos ",
        "find member ",
        "look up ",
        "bg check on ",
        "bg check for ",
        "bg check ",
        "background check on ",
        "background check for ",
        "check on ",
        "background check ",
        "do a background check on ",
        "can you do a background check on ",
    ]
    .iter()
    .find_map(|p| q.strip_prefix(p))?;
    let term = term
        .trim_end_matches(" on slack")
        .trim_end_matches(" in slack")
        .trim_start_matches('@');
    (term.len() >= 2
        && term.len() <= 50
        && term.split_whitespace().count() <= 3
        && term
            .chars()
            .all(|c| c.is_alphanumeric() || " ._-".contains(c)))
    .then_some(term)
}

impl Bot {
    pub async fn member_name(&self, id: &str) -> Option<String> {
        self.member_profile(id).await?["name"]
            .as_str()
            .map(str::to_owned)
    }
    pub async fn member_profile(&self, id: &str) -> Option<Value> {
        let id = research::member(id).ok()?;
        let key = format!("directory:{id}");
        let cached = self.db.get(&key).ok()?;
        if cached.is_object() {
            return Some(cached);
        }
        if self.db.get("directory:grants").ok()?[0] == false
            || self.db.get("directory:unavailable").ok()? == true
        {
            return None;
        }
        let Ok(r) = self.slack("users.info", json!({"user":id})).await else {
            let _ = self.db.put("directory:unavailable", &json!(true), 60);
            return None;
        };
        let u = &r["user"];
        if u["id"] != id || u["deleted"] == true || u["team_id"] != self.team {
            return None;
        }
        let name = [&u["profile"]["display_name"], &u["real_name"], &u["name"]]
            .into_iter()
            .map(s)
            .find(|n| !n.trim().is_empty())?;
        let name = cut(&name.replace(['<', '>', '\r', '\n'], " "), 65);
        let profile = &u["profile"];
        let real = profile["real_name"]
            .as_str()
            .filter(|v| !v.is_empty())
            .unwrap_or(s(&u["real_name"]));
        let title = s(&profile["title"]);
        let safe = |v: &str, n| {
            if projects::private(v) || v.contains(['@', '<', '>']) || v.contains("://") {
                String::new()
            } else {
                cut(v.trim(), n)
            }
        };
        let card = json!({"name":name,"real":safe(real,65),"title":safe(title,100),
            "tz":safe(s(&u["tz"]),64),"pronouns":safe(s(&profile["pronouns"]),40)});
        let _ = self.db.put(&key, &card, 3600);
        Some(card)
    }

    pub async fn private_activity(
        &self,
        user: &str,
        channel: &str,
        thread: &str,
        prompt: &str,
        token: &str,
        threaded: bool,
    ) -> Result<bool> {
        if user != self.owner {
            return Ok(false);
        }
        let key = format!("lookup:{user}:{channel}:{thread}");
        let pending = self.db.get(&key)?;
        let q = prompt.to_ascii_lowercase();
        let follow = pointer(prompt) && pending["check"] == true;
        let (cmd, args) = bot::route(prompt);
        let (target, topic) = args.split_once(' ').unwrap_or((args, ""));
        let untagged = !prompt.contains("<@");
        let mut last = untagged && refers_back(&q);
        // A cheap fallback for unfamiliar wording. The model can decide
        // relevance, never invent a subject or choose a destination.
        let direct = asks_activity(&q);
        let inferred = if !direct
            && !follow
            && tag(prompt).is_some()
            && !cmd.starts_with('!')
            && !pointer(prompt)
            && !q.starts_with("who is ")
            && !q.starts_with("who's ")
            && !projects::private(prompt)
            && prompt.len() <= 500
            && !consent::aside(prompt)
            && !self.pace()?.1
        {
            let subject = tag(prompt).unwrap();
            let question = rig_core::decision::Question::predicate(
                Some("member_work".into()),
                "Is the sender asking to research the selected member’s public Slack contributions, posts, projects or work? False if merely addressing them, asking for a profile, writing to them, unrelated tasks or ambiguous.",
            );
            self.decisions(prompt.replace(subject, "selected_member"), vec![question])
                .await
                .is_ok_and(|d| {
                    d["answers"][0]["name"] == "member_work"
                        && d["answers"][0]["probability"].as_f64().unwrap_or_default() >= 0.87
                })
        } else {
            false
        };
        if !direct && !inferred && !follow {
            if !untagged
                || !pending["id"].is_string()
                || cmd.starts_with('!')
                || projects::private(prompt)
            {
                return Ok(false);
            }
            // Resolve pronouns against a recent, private lookup locally. Only
            // ambiguous follow-ups need another routing call.
            last = (person_reference(&q)
                && (q.ends_with('?')
                    || q.starts_with("what ")
                    || q.starts_with("did ")
                    || q.starts_with("research ")))
                || matches!(
                    q.trim_end_matches(['?', '!', '.']),
                    "dig deeper"
                        | "tell me more"
                        | "what else"
                        | "anything else"
                        | "show more"
                        | "more on them"
                );
            if !last {
                let input=json!({"previous_member_question":pending["question"],"previous_breezy_answer":pending["summary"],"latest":cut(prompt,360)}).to_string();
                let question = rig_core::decision::Question::predicate(
                    Some("followup".into()),
                    "Does the latest message ask about the preceding Slack lookup, its projects or evidence? False for a different person, new topic, side conversation or ambiguity.",
                );
                let decision = self.decisions(input, vec![question]).await;
                last = decision.is_ok_and(|d| {
                    d["answers"][0]["name"] == "followup"
                        && d["answers"][0]["probability"].as_f64().unwrap_or(0.) >= 0.8
                });
            }
            if !last {
                return Ok(false);
            }
        }
        let explicit = tag(prompt).or_else(|| {
            if cmd == "!background" && !prompt.contains("<@") {
                research::member(target).ok()
            } else {
                None
            }
        });
        let Some(id) = explicit.or_else(|| if last { pending["id"].as_str() } else { None }) else {
            if last || prompt.contains("<@") {
                self.db.put(&key, &json!({"check":true}), 600)?;
                self.post(
                    channel,
                    thread,
                    "who do you mean? tag one person here.",
                    vec![],
                )
                .await?;

                return Ok(true);
            }
            return Ok(false);
        };
        let topic = if cmd == "!background" && research::member(target).ok() == Some(id) {
            topic.trim()
        } else {
            ""
        };
        let question = if follow || projects::private(prompt) {
            "summarize their public Hack Club work".to_string()
        } else {
            cut(
                &prompt
                    .split_whitespace()
                    .map(|word| {
                        if word.contains("<@") || word.contains(id) {
                            "this member"
                        } else {
                            word
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
                360,
            )
        };
        let previous = if last { s(&pending["summary"]) } else { "" };
        self.db.put(
            &key,
            &json!({"id":id,"question":question,"summary":previous}),
            600,
        )?;
        self.audit(user, "public member posts");
        self.metric("tool_reads");
        let mut card = self
            .activity_card(id, topic, token, &question, previous)
            .await?;
        if self.cancelled() {
            return Ok(true);
        }
        let summary = s(&card["text"]["text"])
            .lines()
            .skip(1)
            .filter_map(|line| line.strip_prefix("• "))
            .map(|line| line.split('<').next().unwrap_or("").trim())
            .collect::<Vec<_>>()
            .join(" ");
        // A direct follow-up reads like a reply, without repeating the profile.
        if last && !previous.is_empty() {
            let body = s(&card["text"]["text"])
                .split_once('\n')
                .map(|(_, body)| body)
                .unwrap_or_default();
            if !body.is_empty() {
                card["text"]["text"] = json!(if body.contains('\n') {
                    body
                } else {
                    body.trim_start_matches("• ")
                });
            }
        }
        let mut params = json!({"channel":channel,"text":"Recent public Slack posts","blocks":[card],"unfurl_links":false,"unfurl_media":false});
        if threaded {
            params["thread_ts"] = json!(thread);
        }
        let method = if channel.starts_with('D') {
            "chat.postMessage"
        } else {
            params["user"] = json!(user);
            "chat.postEphemeral"
        };
        self.slack(method, params).await?;
        if !summary.is_empty() && !self.cancelled() {
            self.db.put(
                &key,
                &json!({"id":id,"question":question,"summary":cut(&summary,450)}),
                600,
            )?;
        }
        Ok(true)
    }

    pub async fn people(
        &self,
        user: &str,
        channel: &str,
        thread: &str,
        prompt: &str,
        token: &str,
    ) -> Result<Option<(String, Vec<Value>)>> {
        let lower = prompt.to_ascii_lowercase();
        let q = lower.trim();
        let key = format!("lookup:{user}:{channel}:{thread}");
        let pending = self.db.get(&key)?;
        let check = asks_activity(q);
        let slack = matches!(
            q,
            "in slack" | "on slack" | "in slack vro" | "on slack vro" | "slack" | "here in slack"
        );
        if let Some(id) = tag(prompt) {
            let follow = pointer(prompt)
                || (pending.is_object()
                    && prompt.trim().ends_with('>')
                    && prompt.starts_with("<@"));
            if !(follow
                || profile_question(q)
                || check
                || q.starts_with("who is ")
                || q.starts_with("who's ")
                || q.starts_with("look up ")
                || q.starts_with("whos ")
                || q.starts_with("tell me about ")
                || q.starts_with("find member "))
            {
                return Ok(None);
            }
            self.db.take(&key)?;
            if user == self.owner {
                self.db.put(&key, &json!({"id":id}), 600)?;
            }
            let profile = self.member_profile(id).await.unwrap_or_default();
            let name = profile["name"].as_str().unwrap_or("Slack profile");
            let mut result = format!("<{}team/{id}|{}>", self.workspace, inline_label(name));
            if let Some(title) = profile["title"].as_str().filter(|v| !v.is_empty()) {
                result.push_str(&format!(" · {}", inline_label(title)));
            }
            if profile_question(q) {
                let mut fields = vec![];
                if (q.contains("pronouns") || q.contains("profile"))
                    && !s(&profile["pronouns"]).is_empty()
                {
                    fields.push(inline_label(s(&profile["pronouns"])));
                }
                if (q.contains("time") || q.contains("profile"))
                    && let Ok(zone) = jiff::tz::TimeZone::get(s(&profile["tz"]))
                {
                    let local = jiff::Timestamp::from_second(now())?.to_zoned_datetime(zone);
                    fields.push(format!(
                        "{} · {}",
                        inline_label(s(&profile["tz"])),
                        local.strftime("%a %H:%M")
                    ));
                }
                if q.contains("slack status")
                    && let Ok(data) = self.slack("users.info", json!({"user":id})).await
                {
                    let u = &data["user"];
                    let status = s(&u["profile"]["status_text"]);
                    if u["team_id"] == self.team
                        && u["id"] == id
                        && u["deleted"] != true
                        && !status.is_empty()
                        && !projects::private(status)
                        && !status.contains(['@', '<', '>'])
                        && !status.contains("://")
                    {
                        fields.push(inline_label(&cut(status, 120)));
                    }
                }
                if !fields.is_empty() {
                    result.push_str(&format!(" · {}", fields.join(" · ")));
                } else if !q.contains("profile")
                    && !(q.contains("job title") && !s(&profile["title"]).is_empty())
                {
                    result.push_str(" · Slack hasn’t shared that field.");
                }
            }
            if check || (follow && pending["check"] == true) {
                result.push_str(" · only the workspace owner can search member activity.");
            }
            return Ok(Some((result, vec![])));
        }
        let name = if slack {
            pending["name"].as_str()
        } else {
            directory_query(q)
        };
        let Some(name) = name else { return Ok(None) };
        if !(slack
            || check
            || q.contains(" on slack")
            || q.contains(" in slack")
            || q.starts_with("find member ")
            || q.contains(" @")
            || (name.split_whitespace().count() == 1
                && !matches!(
                    name,
                    "breezy"
                        | "wind"
                        | "fazin"
                        | "you"
                        | "he"
                        | "she"
                        | "they"
                        | "this"
                        | "that"
                        | "it"
                        | "here"
                )))
        {
            return Ok(None);
        }
        self.db.put(
            &key,
            &json!({"name":name,"check":check||(slack && pending["check"]==true)}),
            600,
        )?;
        if !check && !token.is_empty() && self.db.get("directory:grants")?[1] != false {
            if let Ok(rows) = self
                .slack(
                    "assistant.search.context",
                    json!({"query":name,"action_token":token,"content_types":["users"],"limit":4}),
                )
                .await
            {
                let mut options = vec![];
                let mut labels = std::collections::HashSet::new();
                for u in rows["results"]["users"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(4)
                {
                    let Some(id) = u["user_id"]
                        .as_str()
                        .or(u["id"].as_str())
                        .filter(|id| research::member(id).is_ok())
                    else {
                        continue;
                    };
                    if u["deleted"] == true
                        || u["is_bot"] == true
                        || u["team_id"].as_str().is_some_and(|t| t != self.team)
                    {
                        continue;
                    }
                    let Some(profile) = self.member_profile(id).await else {
                        continue;
                    };
                    let label = if s(&profile["real"]).is_empty() {
                        s(&profile["name"])
                    } else {
                        s(&profile["real"])
                    };
                    if !labels.insert(label.to_lowercase()) {
                        options.clear();
                        break;
                    }
                    let url = format!("{}team/{id}", self.workspace);
                    options.push(format!("<{url}|{}>", inline_label(label)));
                }
                if !options.is_empty() {
                    return Ok(Some((
                        format!(
                            "which {}? tag the one you mean.\n{}",
                            inline_label(name),
                            options.join(" · ")
                        ),
                        vec![],
                    )));
                }
            }
        }
        Ok(Some((
            format!("which {}? tag them here.", inline_label(name)),
            vec![],
        )))
    }

    // Private channel discovery stays inside that channel and never enters prompts or durable memory.
    pub async fn channel_links(&self, channel: &str, query: &str) -> Result<(String, Vec<Value>)> {
        if !channel.starts_with(['C', 'G']) || query.trim().is_empty() || query.len() > 100 {
            return Err(notice("Ask in a channel with a short search phrase."));
        }
        let page = self
            .slack(
                "conversations.history",
                json!({"channel":channel,"limit":100}),
            )
            .await?;
        let words: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut results = vec![];
        for msg in page["messages"].as_array().context("no channel history")? {
            let who = s(&msg["user"]);
            let ts = s(&msg["ts"]);
            let text = s(&msg["text"]).to_lowercase();
            if who.is_empty()
                || who == self.id
                || !msg["bot_id"].is_null()
                || !msg["subtype"].is_null()
                || !self.enabled(who)?
                || self.banned(who)?
                || !ts.contains('.')
                || !ts.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                || !words.iter().all(|word| text.contains(word))
                || text.contains("this channel for ")
                || text.contains("find in this channel ")
            {
                continue;
            }
            results.push(format!(
                "{}archives/{channel}/p{}",
                self.workspace,
                ts.replace('.', "")
            ));
            if results.len() == 5 {
                break;
            }
        }
        Ok((
            if results.is_empty() {
                "no matching posts in the last 100 top-level messages here.".into()
            } else {
                format!("recent matches in this channel\n{}", results.join("\n"))
            },
            results
                .iter()
                .enumerate()
                .map(|(n, url)| link(&format!("Post {}", n + 1), url, n))
                .collect(),
        ))
    }
}

// Resolve known projects locally. Query the current Slack installation at request time.
// Only a currently public, local channel can provide a cross-channel result.
pub fn updates(q: &str) -> Option<(&'static str, &'static str)> {
    let q = q.trim_end_matches(['?', '.', '!']);
    let name = [
        "what's new in ",
        "what’s new in ",
        "what's new with ",
        "whats new in ",
        "latest updates on ",
        "latest in ",
        "latest from ",
        "any updates on ",
        "what's happening in ",
    ]
    .iter()
    .find_map(|p| q.strip_prefix(p))?
    .trim_start_matches('#');
    Some(match name {
        "loadout" | "loadout-bulletin" => ("C0CB22PAE5P", "loadout-bulletin"),
        "loadout-docs-public" => ("C0C92STM56C", "loadout-docs-public"),
        "embassy" => ("C0BM1L56D19", "embassy"),
        "winds-cove" | "cryne" => ("C0BSYGPLLL8", "winds-cove"),
        "tty" => ("C0CGJGGPRNU", "tty"),
        "hideout" => ("C0CFKL2CVMG", "hideout"),
        "tandem" | "tandem-home" => ("C0CQ3JY4T7U", "tandem-home"),
        "hackclub-ai" | "hack club ai" => ("C099S1LLFFU", "hackclub-ai"),
        "zrl-land" => ("C01FXNNF6F2", "zrl-land"),
        "ysws" => ("C0AP9N96LTX", "ysws-bulletin"),
        _ => return None,
    })
}

pub fn link(label: &str, url: &str, i: usize) -> Value {
    json!({"type":"button","action_id":format!("source_{i}"),"text":{"type":"plain_text","text":cut(label,65)},"url":url})
}
