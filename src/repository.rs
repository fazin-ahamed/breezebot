// Public reads never use the owner's GitHub client or run project code.
use crate::{
    tools::{notice, request},
    *,
};

pub fn links(text: &str) -> Vec<String> {
    let mut repos = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || "<>\"()[]".contains(c)) {
        let word = word.split('|').next().unwrap_or("");
        let Some(rest) = word
            .strip_prefix("https://github.com/")
            .or_else(|| word.strip_prefix("github.com/"))
        else {
            continue;
        };
        let mut parts = rest.split(['/', '?', '#']);
        let (Some(org), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        let name = name
            .trim_end_matches(['.', ',', ':', '!'])
            .trim_end_matches(".git");
        let key = format!("{org}/{name}");
        if org.len() <= 39
            && name.len() <= 100
            && github::valid_repo(&key)
            && !repos.iter().any(|r: &String| r.eq_ignore_ascii_case(&key))
        {
            repos.push(key);
        }
    }
    repos
}

pub fn related(text: &str) -> bool {
    let q = text.to_ascii_lowercase();
    q.split(|c: char| !c.is_alphanumeric())
        .any(|w| matches!(w, "repo" | "repository" | "github" | "codebase"))
        || q.contains("source code")
        || q.contains("file tree")
        || q.contains("code review")
        || q.contains("review the code")
}
pub fn progress_question(text: &str) -> bool {
    let q = text.to_ascii_lowercase();
    [
        "did u start",
        "did you start",
        "are you doing it",
        "are u doing it",
        "any progress",
        "did you check",
        "did u check",
        "i sent it",
        "i linked it",
    ]
    .iter()
    .any(|w| q.contains(w))
}

pub fn handoff(state: &Value, user: &str, prompt: &str) -> bool {
    state["user"] == user
        && state["active"] == true
        && state["at"]
            .as_i64()
            .is_some_and(|t| now().abs_diff(t) <= 1800)
        && (related(s(&state["reply"]))
            || state["turns"]
                .as_array()
                .and_then(|v| v.last())
                .is_some_and(|r| related(s(&r[1]))))
        && (!links(prompt).is_empty() || progress_question(prompt))
}

pub struct Repo {
    name: String,
    revision: String,
    files: Vec<String>,
    vm: bool,
    evidence: String,
    seen: std::collections::HashSet<(String, u64)>,
}

impl Repo {
    // Keep only the revision and paths. The handle becomes active only once
    // a reply was delivered, and only for that speaker in the same thread.
    pub fn pin(&self, b: &Bot) -> Result<()> {
        let key = format!(
            "repo:{}:{}",
            control::actor().context("missing sender")?,
            id()
        );
        b.db.put(
            &key,
            &json!([self.name, self.revision, self.files, self.vm]),
            600,
        )?;
        control::RUN.with(|r| r.stream.lock().unwrap().repo = Some(key));
        Ok(())
    }
    pub fn previous(b: &Bot, user: &str, channel: &str, thread: &str) -> Option<Self> {
        let state = b.db.get(&format!("watch:{channel}:{thread}")).ok()?;
        if state["user"] != user || state["active"] != true {
            return None;
        }
        let key = state["repo"].as_str()?;
        if !key.starts_with(&format!("repo:{user}:")) {
            return None;
        }
        let data = b.db.get(key).ok()?;
        Some(Self {
            name: data[0].as_str()?.into(),
            revision: data[1].as_str()?.into(),
            files: serde_json::from_value(data[2].clone()).ok()?,
            vm: data[3] == true && Self::eligible(b),
            seen: Default::default(),
            evidence: String::new(),
        })
    }
    fn eligible(b: &Bot) -> bool {
        // Offline/synthetic tests must never wake the real VM.
        #[cfg(test)]
        if b.token == "fake" && b.db.get("fixture:vm").unwrap_or_default() != true {
            return false;
        }
        control::actor().as_ref() == Some(&b.owner)
            && !var("INSTABOX_MACHINE_ID").is_empty()
            && !var("INSTABOX_API_KEY").is_empty()
            && !b.cancelled()
            && b.permitted("code").is_ok()
    }

    pub fn searchable(&self) -> bool {
        self.vm
    }

    pub fn has_evidence(&self) -> bool {
        !self.seen.is_empty()
    }

    fn terms(task: &str, name: &str) -> Vec<String> {
        const STOP: &str = "breezy github https com www this that there these them what where when why how did for and the from with all can you could would please into here through repo codebase repository code files file read review check give show tell find search look start full everything instabox clone line cite does use implementation explain using please about";
        // Do not send Slack markup, link query strings or sensitive prompts to the VM.
        let task = task
            .split_whitespace()
            .filter(|w| !w.contains("://") && !w.starts_with('<'))
            .collect::<Vec<_>>()
            .join(" ");
        if projects::private(&task) {
            return vec![];
        }
        let mut terms = vec![];
        for word in task.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
            let w = word.to_ascii_lowercase();
            if !(3..=42).contains(&w.len())
                || projects::private(&w)
                || name.split('/').any(|part| part.eq_ignore_ascii_case(&w))
                || terms.contains(&w)
                || STOP.split_whitespace().any(|t| t == w)
            {
                continue;
            }
            terms.push(w);
            if terms.len() >= 10 {
                break;
            }
        }
        terms
    }

    async fn scan(
        b: &Bot,
        name: &str,
        revision: &str,
        terms: &[String],
        offset: usize,
    ) -> Result<Value> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        ensure!(
            Self::eligible(b) && github::valid_repo(name) && offset <= 4096,
            "not available"
        );
        let payload = STANDARD.encode(serde_json::to_vec(&(name, revision, terms, offset))?);
        // Only this fixed reader runs on the VM. The payload contains data, never shell syntax.
        let script = format!(
            "exec /usr/bin/python3 -I - {payload} <<'BREEZY_SCAN'\n{}\nBREEZY_SCAN",
            include_str!("repo_scan.py")
        );
        let v = b.repository_report(&script).await?;
        let sha = s(&v["revision"]);
        ensure!(
            sha.len() == 40
                && sha.bytes().all(|c| c.is_ascii_hexdigit())
                && (revision.is_empty() || sha == revision),
            "unexpected revision"
        );
        b.metric(if v["reused"] == true {
            "repo_reuse"
        } else {
            "repo_clone"
        });
        Ok(v)
    }

    fn collect(&mut self, v: &Value, offset: usize) -> Result<String> {
        let mut rows =
            std::collections::BTreeMap::<&str, std::collections::BTreeMap<u64, &str>>::new();
        let mut next = offset;
        let mut reused = 0;
        let mut bytes = 0;
        for field in ["rows", "context"] {
            let budget = if field == "rows" { 3900 } else { 7200 };
            for row in v[field].as_array().into_iter().flatten() {
                let path = s(&row[0]);
                let text = s(&row[2]).trim_end();
                if bytes + text.len() + path.len() > budget {
                    break;
                }
                if field == "rows" {
                    next += 1;
                }
                let Some(n) = row[1].as_u64() else { continue };
                if !github::safe_path(path)
                    || n == 0
                    || text.is_empty()
                    || projects::private(text)
                    || text.contains(['\0', '\u{202e}'])
                {
                    continue;
                }
                if self.seen.contains(&(path.to_owned(), n)) {
                    reused += 1;
                    continue;
                }
                if !self.files.iter().any(|p| p == path) {
                    self.files.push(path.to_owned());
                }
                bytes += text.len() + path.len();
                if text.chars().count() < 500 {
                    self.seen.insert((path.to_owned(), n));
                }
                rows.entry(path).or_default().insert(n, text);
            }
        }
        let mut result = json!({"tracked":v["tracked"],"text_files_searched":v["searched"],"matching_lines":v["matches"],"lines_by_file":rows});
        if reused > 0 {
            result["already_supplied"] = json!(reused);
        }
        let mut paths = vec![];
        for path in v["path_matches"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if github::safe_path(path) {
                if !self.files.iter().any(|p| p == path) {
                    self.files.push(path.to_owned());
                }
                paths.push(path);
            }
        }
        if !paths.is_empty() {
            result["path_matches"] = json!(paths);
        }
        if v["matches"].as_u64().unwrap_or_default() > next as u64 && next <= 4096 {
            result["next_offset"] = json!(next);
        }
        Ok(result.to_string())
    }

    async fn clone_public(b: &Bot, name: &str, task: &str) -> Result<Self> {
        let terms = Self::terms(task, name);
        b.progress("Instabox", "Opening the project and searching its files…")
            .await;
        let v = Self::scan(b, name, "", &terms, 0).await?;
        let mut repo = Self {
            name: name.into(),
            revision: s(&v["revision"]).to_owned(),
            files: vec![],
            vm: true,
            seen: Default::default(),
            evidence: String::new(),
        };
        let report = repo.collect(&v, 0)?;
        for path in v["paths"]
            .as_array()
            .context("missing paths")?
            .iter()
            .filter_map(Value::as_str)
        {
            if github::safe_path(path) && !repo.files.iter().any(|p| p == path) {
                repo.files.push(path.to_owned());
            }
        }
        ensure!(!repo.files.is_empty(), "empty tree");
        repo.evidence = format!("Instabox search, terms {terms:?}, numbered lines {report}");
        Ok(repo)
    }

    pub async fn search(&mut self, b: &Bot, query: &str) -> Result<String> {
        let (offset, term) = query
            .strip_prefix('@')
            .and_then(|s| s.split_once(' '))
            .and_then(|(num, t)| Some((num.parse::<usize>().ok()?, t)))
            .unwrap_or((0, query));
        ensure!(
            self.vm
                && (2..=100).contains(&term.len())
                && !projects::private(term)
                && !term.chars().any(char::is_control),
            "invalid search"
        );
        let terms = term
            .split('|')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        ensure!((1..=10).contains(&terms.len()), "bad terms");
        let v = Self::scan(b, &self.name, &self.revision, &terms, offset).await?;
        Ok(format!(
            "{}\n{}",
            self.reference(),
            self.collect(&v, offset)?
        ))
    }
    pub async fn open(b: &Bot, name: String, task: &str) -> Result<Self> {
        ensure!(github::valid_repo(&name), "invalid repository");
        let attempted = Self::eligible(b);
        if attempted {
            if let Ok(repo) = Self::clone_public(b, &name, task).await {
                return Ok(repo);
            }
            ensure!(!b.cancelled(), "cancelled");
            b.metric("repo_fallback");
            b.progress("GitHub", "Instabox unavailable. Checking public files…")
                .await;
        }
        let api = format!("https://api.github.com/repos/{name}");
        let fetch = |path: String, limit| async move {
            #[cfg(test)]
            if b.token == "fake" {
                let fixture = b.db.get(&format!("fixture:{path}"))?;
                if !fixture.is_null() {
                    return Ok(fixture);
                }
            }
            request(
                b.http.get(path).timeout(Duration::from_secs(7)),
                "Public GitHub",
                limit,
            )
            .await
        };
        let head = fetch(format!("{api}/commits?per_page=1"), 128_000).await?;
        let revision = s(&head[0]["sha"]).to_owned();
        ensure!(
            revision.len() == 40 && revision.bytes().all(|v| v.is_ascii_hexdigit()),
            "invalid revision"
        );
        let tree = fetch(format!("{api}/git/trees/{revision}?recursive=1"), 2_000_000).await?;
        let q = task.to_ascii_lowercase();
        let words: Vec<_> = q
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() >= 4)
            .take(48)
            .collect();
        let mut paths = vec![];
        for entry in tree["tree"].as_array().context("missing tree")? {
            let path = s(&entry["path"]);
            if entry["type"] != "blob"
                || entry["mode"] == "120000"
                || !github::safe_path(path)
                || entry["size"].as_u64().unwrap_or(u64::MAX) > 96_000
            {
                continue;
            }
            let lower = path.to_ascii_lowercase();
            if lower.starts_with("vendor/")
                || lower.contains("node_modules/")
                || !matches!(
                    lower.rsplit('.').next(),
                    Some(
                        "rs" | "py"
                            | "ts"
                            | "js"
                            | "tsx"
                            | "jsx"
                            | "mjs"
                            | "vue"
                            | "svelte"
                            | "go"
                            | "java"
                            | "kt"
                            | "c"
                            | "h"
                            | "cpp"
                            | "cs"
                            | "php"
                            | "rb"
                            | "md"
                            | "toml"
                            | "swift"
                            | "sql"
                            | "html"
                            | "css"
                            | "dart"
                            | "ex"
                            | "exs"
                            | "lua"
                            | "astro"
                            | "prisma"
                    )
                ) && lower != "package.json"
            {
                continue;
            }
            let score = words.iter().filter(|w| lower.contains(**w)).count() * 10
                + if matches!(lower.as_str(), "readme.md" | "package.json" | "cargo.toml") {
                    5
                } else {
                    0
                };
            paths.push((std::cmp::Reverse(score), path.len(), path));
        }
        paths.sort_unstable();
        let mut bytes = 0;
        let files: Vec<_> = paths
            .into_iter()
            .take(80)
            .take_while(|(_, _, path)| {
                bytes += path.len();
                bytes <= 3600
            })
            .map(|(_, _, path)| path.to_owned())
            .collect();
        ensure!(
            !files.is_empty(),
            notice("I found the repository but no supported text files under 96 KB.")
        );
        Ok(Self {
            name,
            revision,
            files,
            vm: false,
            seen: Default::default(),
            evidence: if attempted {
                "Instabox unavailable. Partial GitHub API index only.".into()
            } else {
                String::new()
            },
        })
    }
    fn reference(&self) -> String {
        format!("https://github.com/{}/tree/{}", self.name, self.revision)
    }
    pub fn index(&self) -> String {
        format!(
            "Public GitHub {} (selected paths, not a complete review)\n{}\n{}",
            self.reference(),
            self.evidence,
            self.files
                .iter()
                .filter(|p| !self.evidence.contains(p.as_str()))
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        )
    }

    async fn file(&self, b: &Bot, path: &str) -> Result<String> {
        let url = format!(
            "https://raw.githubusercontent.com/{}/{}/{path}",
            self.name, self.revision
        );
        #[cfg(test)]
        if b.token == "fake"
            && let Some(data) = b.db.get(&format!("fixture:{url}"))?.as_str()
        {
            return Ok(data.into());
        }
        let mut response = b
            .http
            .get(&url)
            .timeout(Duration::from_secs(6))
            .send()
            .await?
            .error_for_status()?;
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                data.len() + chunk.len() <= if self.vm { 2_000_000 } else { 96_000 },
                "file too large"
            );
            data.extend_from_slice(&chunk);
        }
        Ok(String::from_utf8(data)?)
    }

    fn resolve(&self, path: &str) -> Option<&str> {
        let path = path.strip_prefix("./").unwrap_or(path);
        if let Some(found) = self.files.iter().find(|p| p.as_str() == path) {
            return Some(found);
        }
        let mut matches = self
            .files
            .iter()
            .filter(|p| p.rsplit('/').next() == Some(path));
        let first = matches.next()?;
        matches.next().is_none().then_some(first.as_str())
    }

    pub fn mentioned(&self, text: &str) -> Vec<&str> {
        text.split(|c: char| !c.is_ascii_alphanumeric() && !"._-/".contains(c))
            .filter(|w| w.contains('.'))
            .filter_map(|w| self.resolve(w.trim_end_matches('.')))
            .take(3)
            .collect()
    }
    pub async fn read(&mut self, b: &Bot, query: &str) -> Result<String> {
        if query.is_empty() {
            return Ok(format!("{}\n{}", self.reference(), self.files.join("\n")));
        }
        let mut results = Vec::new();
        for spec in query.split(',').map(str::trim).take(3) {
            let (path, start) = spec
                .rsplit_once(':')
                .and_then(|(path, n)| Some((path, n.parse::<usize>().ok()?)))
                .unwrap_or((spec, 1));
            let Some(path) = self.resolve(path).map(str::to_owned) else {
                continue;
            };
            if b.cancelled() {
                break;
            }
            let Ok(data) = self.file(b, &path).await else {
                continue;
            };
            let mut excerpt = String::new();
            let mut next = None;
            let mut reused = 0;
            for (i, line) in data.lines().enumerate().skip(start.saturating_sub(1)) {
                if line.trim().is_empty()
                    || projects::private(line)
                    || line.contains(['\0', '\u{202e}'])
                {
                    continue;
                }
                if excerpt.len() >= 4800 {
                    next = Some(i + 1);
                    break;
                }
                if !self.seen.insert((path.clone(), i as u64 + 1)) {
                    reused += 1;
                    continue;
                }
                let body = if line.len() > 4096 {
                    format!("{} … [long line]", cut(line, 4096))
                } else {
                    line.into()
                };
                excerpt.push_str(&format!("{} {}\n", i + 1, body));
            }
            if !excerpt.is_empty() || reused > 0 {
                let mut row = json!({"source":format!("https://github.com/{}/blob/{}/{path}",self.name,self.revision),"filtered_excerpt":excerpt});
                if reused > 0 {
                    row["already_supplied_lines"] = json!(reused)
                }
                if let Some(n) = next {
                    row["continue_at"] = json!(format!("{path}:{n}"))
                }
                results.push(row);
            }
        }
        ensure!(!results.is_empty(), "no matching readable files");
        Ok(json!(results).to_string())
    }
}

#[cfg(test)]
mod vm_tests {
    use super::*;

    #[test]
    fn search_terms_skip_links_and_sensitive_requests() {
        let task = "check <https://github.com/demo/lantern?ref=abc|github.com/demo/lantern> for theme_color and theme_color";
        assert_eq!(Repo::terms(task, "demo/lantern"), vec!["theme_color"]);
        assert!(Repo::terms("password=not-a-real-password", "demo/lantern").is_empty());
    }

    #[test]
    fn ranked_pages_keep_line_numbers_and_reject_private_or_duplicate_evidence() -> Result<()> {
        let mut repo = Repo {
            name: "demo/app".into(),
            revision: "a".repeat(40),
            files: vec![],
            vm: true,
            seen: Default::default(),
            evidence: String::new(),
        };
        let data = json!({"tracked":120,"searched":98,"matches":6,"rows":[
            ["src/lib.rs",27,"    return answer;"],[".env",1,"never"],["src/lib.rs",28,"password=never"],
            ["src/lib.rs",27,"    return answer;"]],"context":[["src/lib.rs",26,"fn answer() {"]],
            "path_matches":["src/other.rs","../outside"]});
        let first = repo.collect(&data, 0)?;
        let page: Value = serde_json::from_str(&first)?;
        assert_eq!(
            page["lines_by_file"]["src/lib.rs"]["27"],
            "    return answer;"
        );
        assert_eq!(page["next_offset"], 4);
        assert_eq!(page["text_files_searched"], 98);
        assert!(!first.contains("never") && !first.contains("outside"));
        assert!(repo.resolve("other.rs").is_some());
        assert!(!repo.collect(&data, 0)?.contains("return answer"));
        Ok(())
    }

    #[tokio::test]
    async fn regular_member_cannot_start_a_clone_or_run_search() -> Result<()> {
        let b = crate::tests::fixture();
        b.db.put("fixture:vm", &json!(true), DAY)?;
        b.db.put("running:vm", &json!(true), DAY)?;
        let run = control::Run {
            user: "UOTHER".into(),
            channel: "C1".into(),
            thread: "1.0".into(),
            key: "running:vm".into(),
            stream: Default::default(),
        };
        control::RUN
            .scope(run, async {
                assert!(!Repo::eligible(&b));
                assert!(Repo::scan(&b, "demo/app", "", &[], 0).await.is_err());
                assert!(b.db.get("machine")?.is_null());
                Ok(())
            })
            .await
    }

    #[tokio::test]
    #[ignore = "Uses the one configured Instabox VM and a public repo. Mock Slack, no model requests."]
    async fn live_repo_vm() -> Result<()> {
        dotenvy::dotenv().ok();
        let b = crate::tests::fixture();
        b.db.put("fixture:vm", &json!(true), DAY)?;
        b.db.put("running:vm", &json!(true), DAY)?;
        let run = control::Run {
            user: b.owner.clone(),
            channel: "C1".into(),
            thread: "1.1".into(),
            key: "running:vm".into(),
            stream: Default::default(),
        };
        control::RUN
            .scope(run, async {
                let mut repo =
                    Repo::clone_public(&b, "techwithanirudh/gorkie", "observational memory")
                        .await?;
                assert!(repo.searchable() && repo.files.iter().any(|p| p == "README.md"));
                println!(
                    "{} selected paths. VM state {}",
                    repo.files.len(),
                    b.db.get("machine")?["state"]
                );
                let result = repo.search(&b, "observational memory").await?;
                let v: Value = serde_json::from_str(result.split_once('\n').unwrap().1)?;
                println!(
                    "tracked {} searched {} matches {} reused {} state {}",
                    v["tracked"],
                    v["text_files_searched"],
                    v["matching_lines"],
                    b.metric_today("repo_reuse"),
                    b.db.get("machine")?["state"]
                );
                assert!(
                    v["matching_lines"].as_u64().unwrap_or_default() > 0
                        && b.metric_today("repo_reuse") > 0
                );
                Ok(())
            })
            .await
    }
}
