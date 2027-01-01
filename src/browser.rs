use crate::{tools::notice, *};
impl Bot {
    pub async fn browse(&self, args: &str) -> Result<String> {
        let (url, options) = args.split_once(' ').unwrap_or((args, "text"));
        let (mode, query) = options
            .trim()
            .split_once(' ')
            .unwrap_or((options.trim(), ""));
        let query = query.trim();
        let raw = url
            .trim_matches(['<', '>'])
            .split('|')
            .next()
            .unwrap_or_default();
        let url = reqwest::Url::parse(raw).map_err(|_| {
            notice("Use browse https://example.com optionally followed by links or headings.")
        })?;
        if url.scheme() != "https"
            || url.domain().is_none()
            || url.port().is_some()
            || url.password().is_some()
            || !url.username().is_empty()
            || raw.len() > 1600
            || query.len() > 160
            || !match mode {
                "text" | "headings" | "links" | "tables" => query.is_empty(),
                "find" | "follow" => !query.is_empty(),
                _ => false,
            }
        {
            return Err(notice(
                "Use a public HTTPS URL followed by text, links, headings, tables, find PHRASE or follow LINK LABEL.",
            ));
        }
        use base64::{Engine, engine::general_purpose::STANDARD};
        let encoded = STANDARD.encode(url.as_str());
        let query = STANDARD.encode(query);
        let script = format!(
            "python3 - {encoded} {mode} '{query}' <<'PY'\n{}\nPY",
            include_str!("read_page.py")
        );
        let (ok, output) = self.sandbox(&script).await?;
        if !ok {
            return Err(notice(
                "Could not read this page. Use a direct public HTTPS URL without redirects.",
            ));
        }
        Ok(format!("{url}\n{output}"))
    }
}

#[test]
fn browser_extracts_without_following_ambiguous_or_external_links() {
    let check = r#"
from read_page import Page
p = Page('https://example.com/docs/')
p.feed('<script>private</script><a href="guide">User <b>guide</b></a><a href="//other.test/x">Away</a><a href="https://user@example.com/">Account</a><table><tr><th>A</th><td>1</td></tr></table>')
assert p.target('user guide')=='https://example.com/docs/guide'
assert not p.target('Away') and not p.target('Account')
assert p.extract('tables','')==['A | 1']
assert 'User guide' in p.extract('find','USER GUIDE')[0]
assert 'private' not in str(p.text)
p.feed('<a href="/else">User guide</a>')
assert not p.target('User guide')
"#;
    assert!(
        std::process::Command::new("python3")
            .args(["-B", "-c", check])
            .current_dir("src")
            .status()
            .unwrap()
            .success()
    );
}
