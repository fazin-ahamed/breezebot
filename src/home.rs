use crate::{
    tools::{Work, notice},
    *,
};

fn header(text: &str) -> Value {
    json!({"type":"header","text":{"type":"plain_text","text":text}})
}
fn section(text: &str) -> Value {
    json!({"type":"section","text":{"type":"plain_text","text":text}})
}
fn fields(lines: Vec<(&str, String)>) -> Value {
    let cells: Vec<_> = lines
        .into_iter()
        .map(|(name, value)| json!({"type":"mrkdwn","text":format!("*{name}*\n{value}")}))
        .collect();
    json!({"type":"section","fields":cells})
}
fn button(action: &str, text: &str, value: &str) -> Value {
    json!({"type":"button","action_id":action,"text":{"type":"plain_text","text":text},"value":value})
}
impl Bot {
    pub fn spend(&self) -> Result<String> {
        let amount = self.db.get(&self.db.month()?)?.as_i64().unwrap_or(0);
        Ok(format!(
            "${:.3} of ${:.2} · estimate",
            amount as f64 / 1e6,
            budget::LIMIT as f64 / 1e6
        ))
    }

    fn votes(&self) -> Result<(usize, usize, Value)> {
        let mut total = 0;
        let mut by_style = json!({});
        let mut good = 0;
        self.db.scan("vote:", None, |v| {
            total += 1;
            let helpful = v == "good" || v["rating"] == "good";
            let style = v["style"].as_str().unwrap_or("unknown");
            let label = if helpful {
                good += 1;
                "helpful"
            } else {
                "needs_work"
            };
            by_style[style][label] = json!(by_style[style][label].as_u64().unwrap_or(0) + 1);
        })?;
        Ok((good, total - good, by_style))
    }

    pub fn home(&self, user: &str) -> Result<Value> {
        self.home_view(user, false)
    }

    pub fn home_view(&self, user: &str, show: bool) -> Result<Value> {
        let owner = user == self.owner;
        let preference = self.db.get(&format!("style:{user}"))?;
        let learned = self.db.get(&format!("learned:{user}"))?;
        let personal = preference
            .as_str()
            .or(learned.as_str())
            .unwrap_or("automatic");
        let mut blocks = vec![
            header("Breezy"),
            section(
                "Pick up where someone left off in a thread. For a private chat, send me a DM.",
            ),
        ];
        if accounts::configured() && self.consented(user)? {
            let record = self.db.get(&self.gh_scope(user))?;
            let device = self.db.get(&format!("input:device:{user}"))?;
            blocks.push(header("Your GitHub"));
            let (text, action) = if let Some(login) = record["login"].as_str() {
                (
                    format!(
                        "Connected as {login}. In a DM try “list issues in owner/repo”. Review each change before sending."
                    ),
                    button("gh_disconnect", "Disconnect", "off"),
                )
            } else if let Some(code) = device["code"].as_str() {
                (
                    format!(
                        "Enter {code} at https://github.com/login/device and approve only if you started this sign-in. This view updates automatically."
                    ),
                    button("gh_disconnect", "Cancel", "cancel"),
                )
            } else {
                let label = if self.db.get(&format!("input:gh-error:{user}"))? == true {
                    "Sign-in failed. Try again."
                } else {
                    "Connect to use selected repositories in DMs."
                };
                (
                    format!(
                        "{label} Install the app at https://github.com/apps/{}",
                        var("GITHUB_APP_SLUG")
                    ),
                    button("gh_connect", "Connect GitHub", "connect"),
                )
            };
            let mut row = section(&text);
            row["accessory"] = action;
            blocks.push(row);
        }
        if owner {
            let u = self.usage_today()?;
            let n = |k: &str| u[k].as_u64().unwrap_or_default();
            let m = |k: &str| self.metric_today(k);
            let (good, bad, _) = self.votes()?;
            let tasks = self.db.list("task:")?;
            let active = tasks.iter().filter(|v| v["paused"] == false).count();
            let profile = self.db.get("strategy")?;
            let denied = self
                .db
                .get(&format!("denied:{}", now() / DAY))?
                .as_u64()
                .unwrap_or_default();
            blocks.extend([
                header("Owner diagnostics · UTC"),section("Open https://breezy.fazin.hackclub.app/admin and use /breezy admin in Slack for a one-time sign-in code."),section(&self.diagnostics()?),
                section(&self.performance()?),section(&self.vm_status()?),
                fields(vec![("Summary lines with citations today",format!("{} of {}",m("linked"),m("lines"))),("Draft PR watches",self.db.live_count("ci:")?.to_string())]),
                section(&format!("Recent controls · UTC timestamps\n{}",self.audit_lines(4)?)),
                fields(vec![("Monthly AI budget",self.spend()?),("Text requests today",format!("{} · {} ms average",n("requests"),n("ms")/n("requests").max(1))),
                    ("Text tokens today",format!("{} in · {} out · {} cached",n("input"),n("output"),n("cached"))),
                    ("Routes today",format!("{} quick · {} standard · {} deep · {} web",m("quick"),m("standard"),m("deep"),m("web"))),
                    ("Participation",format!("{} decisions · {} routing tokens · {} skipped · gate {}%",m("decisions"),m("routing_tokens"),m("skipped"),self.threshold()?)),
                    ("Health",format!("{} free slots · {} API errors",self.slots.available_permits(),m("provider_errors"))),
                    ("Owner controls",format!("{denied} denied requests · {} pending PRs",self.db.live_count("pr:")?)),
                    ("Schedules",format!("{active} active · {} paused",tasks.len()-active)),
                    ("Feedback · 30 days",format!("{good} helpful · {bad} needs work")),
                    ("Default strategy",profile.as_str().unwrap_or("balanced").into())]),
                fields(vec![("Images this month",self.image_usage()?),("First-time access today",format!("{} invited · {} approved · {} rejected",m("invited"),m("approved"),m("rejected")))]),
                fields(vec![("Local tools today",format!("{} lookups · {} cached recaps",m("lookups"),m("recaps"))),("DM reminders",format!("{} pending · {} errors today",self.db.live_count("reminder:")?,m("reminder_errors")))]),
                section("Sol handles detailed work. Terra handles simple requests. Luna checks ambiguous follow-ups. Use !improve in a DM to review a proposed strategy change."),
            ]);
        }
        blocks.extend([json!({"type":"divider"}),header("Your replies"),section(&format!("Style · {personal}. Say “that helped” or “that was wrong” to Breezy in the same thread. Automatic mode learns from the last week. Select Automatic to reset it.")),
            json!({"type":"actions","elements":[button("style_auto","Automatic","auto"),button("style_compact","Shorter","compact"),button("style_example","Examples","example"),button("style_verify","Verification","verify")]}),
            section(&self.personal_cost(user)?)]);
        let follow = self.db.get(&format!("follow:{user}"))? != false;
        let notes = self.db.get(&format!("observing:{user}"))? != false;
        blocks.push(section("In active threads I can reply without a mention and save short decisions, blockers and next steps for 30 days. Say “show thread notes” to edit yours. Turning notes off deletes yours."));
        blocks.push(json!({"type":"actions","elements":[if follow{button("follow_off","Require a mention","off")}else{button("follow_on","Allow follow-ups","on")},if notes{button("observing_off","Delete & stop notes","off")}else{button("observing_on","Enable thread notes","on")}]}));
        let prefix = format!("memo:{user}:");
        let total = self.db.live_count(&prefix)?;
        let paused = self.db.get(&format!("learning:{user}"))? == false;
        let mode = if paused { "paused" } else { "on" };
        blocks.extend([json!({"type":"divider"}),header("Your memory"),
            section(&format!("{total} of 24 saved · learning {mode}\nPersonal notes stay in DMs. With learning on, I can recall short excerpts of my DM image replies for a week. Thread notes can be selected in the background. Say “show thread notes” to review them. Link format and thread-reading preferences apply to your requests everywhere. DM “remember that …” to add a note or “clear my memories” to start over."))]);
        let mut controls = vec![if paused {
            button("learn_on", "Resume learning", "on")
        } else {
            button("learn_off", "Pause learning", "off")
        }];
        if total > 0 {
            controls.push(if show {
                button("refresh_home", "Hide notes", "hide")
            } else {
                button("show_memories", "View notes", "show")
            });
        }
        blocks.push(json!({"type":"actions","elements":controls}));
        if show {
            for row in self.db.list(&prefix)? {
                let label = if row["explicit"] == false {
                    "Learned"
                } else {
                    "Saved"
                };
                let mut block =
                    section(&format!("{label} · {}\n{}", s(&row["id"]), s(&row["text"])));
                block["accessory"] = button("drop_memo", "Forget", s(&row["id"]));
                blocks.push(block);
            }
        }
        blocks.extend([
            json!({"type":"divider"}),
            section(&self.help(owner)),
            json!({"type":"actions","elements":[button("refresh_home","Refresh","refresh")]}),
        ]);
        Ok(json!({"type":"home","blocks":blocks}))
    }

    pub async fn publish_home(&self, user: &str) -> Result<()> {
        self.publish_view(user, self.home(user)?).await
    }

    pub async fn publish_view(&self, user: &str, view: Value) -> Result<()> {
        self.slack("views.publish", json!({"user_id":user,"view":view}))
            .await?;
        Ok(())
    }

    // Model text can only suggest. Automatic changes are selected by local evidence.
    pub async fn improve(&self, cmd: &str, args: &str) -> Result<String> {
        let current = self.db.get("strategy")?;
        let profile = current.as_str().unwrap_or("balanced");
        match cmd {
            "!auto_status" => return Ok(s(&self.automatic_status()?["description"]).to_owned()),
            "!auto_on" | "!auto_off" => {
                self.toggle_auto(cmd == "!auto_on")?;
                return Ok(s(&self.automatic_status()?["description"]).to_owned());
            }
            "!auto_undo" | "!rollback" if !self.auto_change()?.is_null() => {
                let change = self.auto_change()?;
                self.undo_auto(s(&change["id"]), "owner rollback")?;
                return Ok(format!(
                    "Restored {} to {}.",
                    s(&change["kind"]),
                    change["base"]
                ));
            }
            "!auto_undo" => return Ok("No automatic improvement is active.".into()),
            "!teach" => return self.teach(args).await,
            "!tune" => return self.tune(),
            "!rollback" => {
                let prior = self.db.take("strategy:previous")?;
                if prior.is_null() {
                    return Err(notice("No previous strategy to restore."));
                }
                let key = if prior.is_number() {
                    "threshold"
                } else {
                    "strategy"
                };
                self.db.take("strategy:trial")?;
                self.db.put(key, &prior, 365 * DAY)?;
                self.db.take("strategy:pending")?;
                return Ok(format!("Restored {key} to {prior}."));
            }
            "!apply" => {
                if !self.auto_change()?.is_null() {
                    return Err(notice(
                        "Undo the active automatic trial before applying another change.",
                    ));
                }
                let preview = self.db.get("strategy:pending")?;
                let (key, base) = if preview["next"].is_number() {
                    ("threshold", json!(self.threshold()?))
                } else {
                    ("strategy", json!(profile))
                };
                if args.is_empty() || preview["id"] != args || preview["base"] != base {
                    return Err(notice("Invalid or expired change. Request a new preview."));
                }
                let change = self.db.take("strategy:pending")?;
                if change != preview {
                    return Err(notice("The preview expired. Request a new one."));
                }
                self.db.take("strategy:trial")?;
                if key == "strategy" {
                    self.db.put("strategy:trial",&json!({"id":id(),"prior":base,"next":change["next"],"members":{},"until":now()+7*DAY}),7*DAY)?;
                }
                self.db.put("strategy:previous", &base, 365 * DAY)?;
                self.db.put(key, &change["next"], 365 * DAY)?;
                return Ok(format!(
                    "Applied {key} {}. Use !rollback to restore {base}.",
                    change["next"]
                ));
            }
            _ => (),
        }
        self.consider_style()?;
        if !self.auto_change()?.is_null() {
            return Ok(s(&self.automatic_status()?["description"]).to_owned());
        }
        let (good, bad, styles) = self.votes()?;
        let failures = ["quick", "standard", "deep", "web", "brief"]
            .map(|k| json!([k, self.metric_today(&format!("bad_{k}"))]));
        let data = json!({"current":profile,"ratings_by_style":styles,"helpful":good,"needs_work":bad,"usage_today":self.usage_today()?,
            "owner_goal":cut(args,400),"monthly_budget":self.spend()?,"uncited":self.metric_today("uncited"),"failed_jobs":self.metric_today("job_errors"),"negative_feedback_by_route":failures});
        let suggestion=self.ai(json!(data.to_string()),
            "Recommend one different reply strategy for a Slack bot. Consider the owner's goal, cost and feedback. No causal claims from vote totals. Output only JSON with keys style (compact, example, verify or balanced) and reason (under 160 characters).",Work::Chat).await?;
        // A new feedback event can start a trial while the suggestion is in flight.
        if !self.auto_change()?.is_null() || self.db.get("strategy")? != current || self.cancelled()
        {
            return Err(notice(
                "The current settings changed. Review them before trying again.",
            ));
        }
        let pick: Value = serde_json::from_str(&suggestion)
            .map_err(|_| notice("No usable proposal. No changes made."))?;
        let next = s(&pick["style"]);
        if !matches!(next, "compact" | "example" | "verify" | "balanced") || profile == next {
            return Ok("No new strategy proposed.".into());
        }
        let token = cut(&id(), 10);
        self.db.put(
            "strategy:pending",
            &json!({"id":token,"base":profile,"next":next}),
            600,
        )?;
        Ok(format!(
            "Proposal · {profile} → {next}\n{}\n{}\nApplies to automatic replies without a personal preference. Reverts if four of the first five distinct raters reject the new style in a week. Send !apply {token} within 10 minutes. No permissions or code change.",
            agent::guidance(next),
            cut(s(&pick["reason"]), 160)
        ))
    }
}
