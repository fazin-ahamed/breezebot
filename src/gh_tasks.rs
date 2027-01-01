// Personal GitHub actions are parsed from a signed DM. Only fixed REST routes
// can be selected. A confirmation re-parses the original input and rechecks the session.
use crate::{
    tools::{notice, request},
    *,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Method, Url};

const ALIASES: &[(&str, &str)] = &[
    ("list open issues in ", "issues"),
    ("list issues in ", "issues"),
    ("list prs in ", "prs"),
    ("list pull requests in ", "prs"),
    ("list branches in ", "branches"),
    ("list commits in ", "commits"),
    ("list labels in ", "labels"),
    ("show repository ", "info"),
    ("show issue ", "issue"),
    ("show pr ", "pr"),
    ("show checks for ", "checks"),
    ("read file from ", "file"),
    ("create issue in ", "create"),
    ("open an issue in ", "create"),
    ("comment on issue ", "comment"),
    ("comment on pr ", "comment"),
    ("close issue ", "close"),
    ("reopen issue ", "reopen"),
    ("compare commits in ", "compare"),
    ("request reviewers in ", "reviewers"),
    ("create draft pr in ", "draft"),
    ("search code in ", "code"),
    ("search issues in ", "search"),
];

pub fn direct(text: &str) -> bool {
    let (op, tail) = split(text);
    (op == "repositories" && !tail.is_empty()) || github::valid_repo(split(tail).0)
}
pub fn natural(text: &str) -> bool {
    ALIASES.iter().any(|(p, _)| {
        text.strip_prefix(p)
            .is_some_and(|tail| github::valid_repo(split(tail).0))
    })
}
fn split(v: &str) -> (&str, &str) {
    v.trim()
        .split_once(char::is_whitespace)
        .map(|(a, b)| (a, b.trim()))
        .unwrap_or((v.trim(), ""))
}
fn component(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 150
        && !v.starts_with('.')
        && !v.contains("..")
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
}
fn parts(text: &str) -> (&str, &str) {
    for &(prefix, op) in ALIASES {
        if text
            .get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
        {
            return (op, text[prefix.len()..].trim());
        }
    }
    split(text)
}
struct Task {
    method: Method,
    url: Url,
    body: Value,
    op: String,
    repo: String,
}

fn plan(text: &str) -> Result<Task> {
    let (op, tail) = parts(text);
    let (repo, rest) = split(tail);
    if !github::valid_repo(repo) || repo.len() > 200 || rest.len() > 2000 {
        return Err(notice(
            "try “list issues in owner/repo” or “github file owner/repo src/main.rs”.",
        ));
    }
    let mut url = Url::parse(&format!("https://api.github.com/repos/{repo}"))?;
    let (first, more) = split(rest);
    let num = || {
        first
            .trim_start_matches('#')
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| notice("give an issue or pull request number."))
    };
    let mut method = Method::GET;
    let mut body = Value::Null;
    let (title, description) = rest
        .split_once('|')
        .map(|(a, b)| (a.trim(), b.trim()))
        .unwrap_or((rest, ""));
    let path = match op {
        "info" => String::new(),
        "issues" | "branches" | "commits" | "labels" => op.into(),
        "prs" => "pulls".into(),
        "issue" => format!("issues/{}", num()?),
        "comments" => format!("issues/{}/comments", num()?),
        "pr" => format!("pulls/{}", num()?),
        "reviews" | "files" => format!("pulls/{}/{op}", num()?),
        "commit" | "checks" | "ci" if component(first) => {
            let suffix = if op == "commit" { "" } else { "/check-runs" };
            format!("commits/{first}{suffix}")
        }
        "tree" if first.is_empty() || component(first) => format!(
            "git/trees/{}",
            if first.is_empty() { "HEAD" } else { first }
        ),
        "file" if github::safe_path(rest) => format!("contents/{rest}"),
        "compare" if component(first) && component(more) => format!("compare/{first}...{more}"),
        "code" | "search" if !rest.is_empty() && !rest.contains(':') && !rest.contains(" OR ") => {
            url = Url::parse(if op == "code" {
                "https://api.github.com/search/code"
            } else {
                "https://api.github.com/search/issues"
            })?;
            url.query_pairs_mut()
                .append_pair("q", &format!("{rest} repo:{repo}"));
            String::new()
        }
        "create" if !title.is_empty() && title.len() <= 200 => {
            method = Method::POST;
            body = json!({"title":title,"body":description});
            "issues".into()
        }
        "draft" => {
            let (base, content) = split(more);
            let (title, body_text) = content.split_once('|').unwrap_or((content, ""));
            ensure!(
                component(first) && component(base) && !title.trim().is_empty(),
                "draft arguments"
            );
            method = Method::POST;
            body = json!({"title":title.trim(),"body":body_text.trim(),"base":base,"head":first,"draft":true});
            "pulls".into()
        }
        "comment" if !more.is_empty() => {
            method = Method::POST;
            body = json!({"body":more});
            format!("issues/{}/comments", num()?)
        }
        "edit" | "edit-pr" if !more.is_empty() => {
            let (key, value) = split(more);
            ensure!(
                matches!(key, "title" | "body") && !value.is_empty(),
                "title or body"
            );
            method = Method::PATCH;
            body = json!({(key):value});
            format!(
                "{}/{}",
                if op == "edit" { "issues" } else { "pulls" },
                num()?
            )
        }
        "close" | "reopen" if more.is_empty() => {
            method = Method::PATCH;
            body = json!({"state":if op=="close"{"closed"}else{"open"}});
            format!("issues/{}", num()?)
        }
        "label" | "assign" | "unassign" | "reviewers" if !more.is_empty() => {
            let values = more.split(',').map(str::trim).collect::<Vec<_>>();
            ensure!(
                values.len() <= 10 && values.iter().all(|v| !v.is_empty() && v.len() < 100),
                "invalid list"
            );
            let field = match op {
                "label" => "labels",
                "reviewers" => "reviewers",
                _ => "assignees",
            };
            body = json!({(field):values});
            method = if op == "unassign" {
                Method::DELETE
            } else {
                Method::POST
            };
            if op == "reviewers" {
                format!("pulls/{}/requested_reviewers", num()?)
            } else {
                format!("issues/{}/{field}", num()?)
            }
        }
        "unlabel" if !more.is_empty() && !matches!(more, "." | "..") => {
            method = Method::DELETE;
            url.path_segments_mut().unwrap().extend([
                "issues",
                &num()?.to_string(),
                "labels",
                more,
            ]);
            String::new()
        }
        _ => {
            return Err(notice(
                "try “github issues owner/repo”, “github pr owner/repo 12” or “github comment owner/repo 12 text”.",
            ));
        }
    };
    if !path.is_empty() {
        url.set_path(&format!("/repos/{repo}/{path}"));
    }
    if matches!(
        op,
        "issues"
            | "prs"
            | "commits"
            | "branches"
            | "labels"
            | "files"
            | "comments"
            | "reviews"
            | "code"
            | "search"
    ) {
        let page = if matches!(op, "comments" | "reviews" | "files") {
            more
        } else if matches!(op, "code" | "search") {
            ""
        } else {
            rest
        };
        let page = if page.is_empty() {
            1
        } else {
            page.parse::<u32>()?
        };
        url.query_pairs_mut()
            .append_pair("per_page", "15")
            .append_pair("page", &page.max(1).to_string());
    }
    Ok(Task {
        method,
        url,
        body,
        op: op.into(),
        repo: repo.into(),
    })
}

fn render(task: &Task, data: &Value) -> Result<String> {
    if task.method != Method::GET {
        return Ok(format!(
            "GitHub updated {}. {}",
            task.repo,
            s(&data["html_url"])
        ));
    }
    if task.op == "file" {
        ensure!(
            data["type"] == "file" && data["encoding"] == "base64",
            "not a file"
        );
        let bytes = STANDARD.decode(s(&data["content"]).replace('\n', ""))?;
        let text = String::from_utf8(bytes).map_err(|_| notice("this isn’t a UTF-8 text file."))?;
        return Ok(format!("{}\n{text}", s(&data["html_url"])));
    }
    let mut lines = vec![];
    let rows = match task.op.as_str() {
        "code" | "search" => &data["items"],
        "tree" => &data["tree"],
        "checks" | "ci" => &data["check_runs"],
        "compare" => &data["commits"],
        _ => data,
    };
    if task.op == "compare" {
        lines.push(format!(
            "{} ahead · {} behind",
            data["ahead_by"], data["behind_by"]
        ))
    }
    if let Some(items) = rows.as_array() {
        for item in items.iter().take(120) {
            if task.op == "issues" && item["pull_request"].is_object() {
                continue;
            }
            if task.op == "ci"
                && matches!(s(&item["conclusion"]), "skipped" | "success" | "neutral")
            {
                continue;
            }
            let label = ["title", "path", "filename", "name", "body"]
                .iter()
                .find_map(|k| item[*k].as_str())
                .unwrap_or_else(|| s(&item["commit"]["message"]));
            let mut fields = vec![];
            if let Some(n) = item["number"].as_u64() {
                fields.push(format!("#{n}"))
            }
            if item["sha"].is_string() && task.op != "tree" {
                fields.push(cut(s(&item["sha"]), 8))
            }
            for part in [
                s(&item["user"]["login"]),
                label,
                s(&item["state"]),
                s(&item["status"]),
                s(&item["conclusion"]),
                s(&item["output"]["title"]),
                s(&item["html_url"]),
            ] {
                if !part.is_empty() {
                    fields.push(cut(part, 480))
                }
            }
            lines.push(fields.join(" · "));
        }
        if items.len() == 15
            && let Some((_, page)) = task.url.query_pairs().find(|(name, _)| name == "page")
            && !matches!(task.op.as_str(), "search" | "code")
        {
            lines.push(format!(
                "Append {} to the original request for the next page.",
                page.parse::<u32>().unwrap_or(1).saturating_add(1)
            ));
        }
        if items.len() > 120 || data["truncated"] == true {
            lines.push("Partial list.".into())
        }
    } else {
        for field in [
            "full_name",
            "title",
            "description",
            "state",
            "default_branch",
            "html_url",
            "body",
        ] {
            if let Some(v) = data[field].as_str() {
                lines.push(v.into())
            }
        }
        if let Some(v) = data["commit"]["message"].as_str() {
            lines.push(v.into())
        }
    }
    if lines.is_empty() {
        return Ok("no matches on this page.".into());
    }
    Ok(lines.join("\n"))
}

impl Bot {
    fn gh_session(&self, user: &str, repo: &str) -> Result<(String, String)> {
        let account = self.db.get(&self.gh_scope(user))?;
        if let Some(session) = account["session"].as_str() {
            return Ok((session.into(), s(&account["login"]).into()));
        }
        if user == self.owner
            && github::allowed(repo, &var("GITHUB_REPOS"))
            && !var("GITHUB_TOKEN").is_empty()
        {
            return Ok(("owner".into(), "owner integration".into()));
        }
        Err(notice(if accounts::configured() {
            "connect GitHub in Breezy’s Home tab first."
        } else {
            "personal GitHub connections aren’t configured yet. i can still read a public repository link."
        }))
    }
    async fn perform_gh(&self, user: &str, session: &str, task: Task) -> Result<String> {
        ensure!(
            self.gh_session(user, &task.repo)?.0 == session
                && self.consented(user)?
                && !self.banned(user)?
                && !self.cancelled(),
            "account changed"
        );
        let token = if session == "owner" {
            required("GITHUB_TOKEN")?
        } else {
            self.github_token(user, session).await?
        };
        let mut req = self
            .http
            .request(task.method.clone(), task.url.clone())
            .bearer_auth(token)
            .timeout(Duration::from_secs(20));
        if !task.body.is_null() {
            req = req.json(&task.body)
        }
        if task.method != Method::GET {
            self.audit(user, &format!("approved github {}", task.op))
        }
        let response = req.send().await?;
        let data = if response.status() == reqwest::StatusCode::NO_CONTENT {
            Value::Null
        } else {
            tools::response_json(response, "GitHub", 2_000_000).await?
        };
        ensure!(
            self.gh_session(user, &task.repo)?.0 == session
                && self.consented(user)?
                && !self.banned(user)?
                && !self.cancelled(),
            "account changed"
        );
        render(&task, &data)
    }

    pub async fn gh_task(
        &self,
        user: &str,
        channel: &str,
        text: &str,
    ) -> Result<(String, Vec<Value>)> {
        if !channel.starts_with('D') || control::actor().as_deref() != Some(user) {
            return Err(notice(
                "use your DM with Breezy for personal GitHub actions.",
            ));
        }
        if let Some(query) = text.strip_prefix("repositories ") {
            ensure!(
                query.len() <= 140 && !projects::private(query),
                "invalid query"
            );
            let url = "https://api.github.com/search/repositories";
            let mut req = self
                .http
                .get(url)
                .query(&[("q", query), ("per_page", "15")]);
            let record = self.db.get(&self.gh_scope(user))?;
            if let Some(session) = record["session"].as_str() {
                req = req.bearer_auth(self.github_token(user, session).await?);
            }
            let data = request(req, "GitHub", 1_000_000).await?;
            ensure!(
                self.db.get(&self.gh_scope(user))?["session"] == record["session"]
                    && self.consented(user)?,
                "disconnected"
            );
            let rows = data["items"].as_array().context("repositories")?;
            let lines = rows
                .iter()
                .map(|r| {
                    format!(
                        "{} · {}\n{}",
                        s(&r["full_name"]),
                        cut(s(&r["description"]), 180),
                        s(&r["html_url"])
                    )
                })
                .collect::<Vec<_>>();
            return Ok((
                if lines.is_empty() {
                    "no repositories found.".into()
                } else {
                    lines.join("\n")
                },
                vec![],
            ));
        }
        let task = plan(text)?;
        let (session, actor) = match self.gh_session(user, &task.repo) {
            Ok(session) => session,
            Err(e)
                if task.method == Method::GET
                    && task.op != "code"
                    && !self.db.get(&self.gh_scope(user))?.is_object() =>
            {
                // The anonymous public path never borrows the owner's token.
                let response = self
                    .http
                    .get(task.url.clone())
                    .timeout(Duration::from_secs(15))
                    .send()
                    .await?;
                if response.status() == reqwest::StatusCode::NOT_FOUND {
                    return Err(e);
                }
                let data = tools::response_json(response, "Public GitHub", 2_000_000).await?;
                return Ok((render(&task, &data)?, vec![]));
            }
            Err(e) => return Err(e),
        };
        if task.method == Method::GET {
            return Ok((self.perform_gh(user, &session, task).await?, vec![]));
        }
        let nonce = id();
        self.db.put(
            &format!("input:gh-draft:{user}:{channel}:{nonce}"),
            &json!({"text":text,"session":session}),
            600,
        )?;
        let preview = format!(
            "GitHub · {actor} · {}\n{} {}\n{}\nConfirm within 10 minutes.",
            task.op,
            task.method,
            task.url.path(),
            if task.body.is_null() {
                String::new()
            } else {
                serde_json::to_string_pretty(&task.body)?
            }
        );
        let button = |action: &str, label: &str| json!({"type":"button","action_id":action,"text":{"type":"plain_text","text":label},"value":nonce});
        Ok((
            preview,
            vec![
                button("gh_apply", "Confirm"),
                button("gh_discard", "Discard"),
            ],
        ))
    }

    pub async fn gh_confirm(
        &self,
        user: &str,
        channel: &str,
        nonce: &str,
        send: bool,
    ) -> Result<String> {
        ensure!(
            channel.starts_with('D')
                && self.consented(user)?
                && !self.stopped()?
                && !self.banned(user)?,
            "DM required"
        );
        let item = self
            .db
            .take(&format!("input:gh-draft:{user}:{channel}:{nonce}"))?;
        if item.is_null() {
            return Ok("already used or expired.".into());
        }
        if !send {
            return Ok("discarded.".into());
        }
        let task = plan(s(&item["text"]))?;
        ensure!(task.method != Method::GET, "invalid action");
        self.perform_gh(user, s(&item["session"]), task).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_routes_and_write_methods() -> Result<()> {
        for (args, verb, tail) in [
            ("list issues in a/b", "GET", "issues"),
            ("show pr a/b 42", "GET", "pulls/42"),
            ("checks a/b main", "GET", "commits/main/check-runs"),
            ("file a/b src/lib.rs", "GET", "contents/src/lib.rs"),
            ("label a/b 3 one,two", "POST", "issues/3/labels"),
            (
                "unlabel a/b 7 needs review",
                "DELETE",
                "issues/7/labels/needs%20review",
            ),
            ("comment a/b 5 nice", "POST", "issues/5/comments"),
            ("assign a/b 3 alice", "POST", "issues/3/assignees"),
            ("edit-pr a/b 1 title new title", "PATCH", "pulls/1"),
            ("draft a/b patch main subject | details", "POST", "pulls"),
            (
                "reviewers a/b 12 alice,bob",
                "POST",
                "pulls/12/requested_reviewers",
            ),
            ("close issue a/b 3", "PATCH", "issues/3"),
        ] {
            let p = plan(args)?;
            assert_eq!(p.method.as_str(), verb);
            assert_eq!(p.url.host_str(), Some("api.github.com"));
            assert_eq!(p.url.path(), format!("/repos/a/b/{tail}"));
        }
        for bad in [
            "file a/b .env",
            "file a/b ../secret",
            "issue a/b 0",
            "comment a/b 2",
            "tree a/b ../other",
            "checks a/b ref?x",
            "edit a/b 4 state closed",
            "code a/b repo:x/y",
            "push a/b arbitrary",
        ] {
            assert!(plan(bad).is_err(), "{bad}")
        }
        assert_eq!(
            bot::route("can you list issues in a/b"),
            ("!gh", "list issues in a/b")
        );
        assert_ne!(bot::route("github is confusing").0, "!gh");
        Ok(())
    }
    #[tokio::test]
    async fn draft_binds_member_dm_and_account_without_spending_tokens() -> Result<()> {
        let b = crate::tests::fixture();
        let user = "UA";
        let channel = "D1";
        let scope = b.gh_scope(user);
        b.db.put(&scope, &json!({"session":"original","login":"test"}), DAY)?;
        b.handle(&json!({"event":{"type":"message","user":user,"channel":channel,"ts":"1.1","text":"create issue in a/b title | details"}})).await?;
        let view = b.db.get("mock:chat.postMessage")?;
        assert!(view.to_string().contains("details"), "{view}");
        let nonce = s(&view["blocks"].as_array().unwrap().last().unwrap()["elements"][0]["value"]);
        assert!(!nonce.is_empty());
        assert!(
            b.gh_confirm("UB", channel, nonce, true)
                .await?
                .contains("expired")
        );
        assert!(
            b.gh_confirm(user, "D2", nonce, true)
                .await?
                .contains("expired")
        );
        assert!(b.gh_confirm(user, "C1", nonce, true).await.is_err());
        b.db.put(
            &scope,
            &json!({"session":"replacement","login":"test"}),
            DAY,
        )?;
        assert!(b.gh_confirm(user, channel, nonce, true).await.is_err());
        assert!(
            b.gh_confirm(user, channel, nonce, true)
                .await?
                .contains("expired")
        );
        assert!(b.db.get("mock:ai")?.is_null());
        b.set_consent(user, false)?;
        assert!(b.db.get(&scope)?.is_null());
        Ok(())
    }

    #[tokio::test]
    #[ignore = "Read-only GitHub API, no Slack delivery or model calls"]
    async fn live_public_routes() -> Result<()> {
        let b = crate::tests::fixture();
        for query in [
            "info techwithanirudh/gorkie",
            "commits techwithanirudh/gorkie",
            "file techwithanirudh/gorkie README.md",
        ] {
            let task = plan(query)?;
            let data = request(b.http.get(task.url.clone()), "GitHub", 2_000_000).await?;
            assert!(render(&task, &data)?.len() > 25);
        }
        Ok(())
    }
}
