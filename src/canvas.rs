use crate::{tools::notice, *};

// A file ID only locates a canvas. Slack must also report that this channel can see it.
fn shared(file: &Value, channel: &str) -> bool {
    let canvas = matches!(s(&file["filetype"]), "canvas" | "quip") || file["is_canvas"] == true;
    canvas
        && file["is_external"] != true
        && (["channels", "groups", "ims"].iter().any(|key| {
            file[key]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == channel))
        }) || ["public", "private"].iter().any(|k| {
            file["shares"][k][channel]
                .as_array()
                .is_some_and(|v| !v.is_empty())
        }))
}
fn plain_html(html: &str) -> String {
    let mut out = String::new();
    for (i, part) in html.split('<').enumerate() {
        if i == 0 {
            out.push_str(part);
            continue;
        }
        if let Some((tag, text)) = part.split_once('>') {
            match tag.split_whitespace().next().unwrap_or("") {
                "br" | "br/" | "/p" | "/h1" | "/h2" | "/h3" | "/li" | "/tr" | "/div" => {
                    out.push('\n')
                }
                "li" => out.push_str("• "),
                "/td" | "/th" => out.push_str(" | "),
                _ => {}
            }
            out.push_str(text);
        }
    }
    out.lines()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}
impl Bot {
    pub async fn canvas_read(&self, channel: &str, cmd: &str, args: &str) -> Result<String> {
        if cmd == "!canvases" {
            let query = args.to_ascii_lowercase();
            let data = self
                .slack(
                    "files.list",
                    json!({"types":"canvas","channel":channel,"count":50}),
                )
                .await?;
            let mut matches = vec![];
            for file in data["files"].as_array().context("canvas list")? {
                let title = s(&file["title"]);
                if shared(file, channel) && title.to_ascii_lowercase().contains(&query) {
                    matches.push(format!("{} · {}", title, s(&file["id"])))
                }
            }
            if matches.is_empty() {
                return Ok("no matching canvases in the latest 50 shared here.".into());
            }
            return Ok(format!(
                "{}\nSay “read canvas ID” to open one.",
                matches.join("\n")
            ));
        }
        let (id, offset) = args.split_once(' ').unwrap_or((args, "0"));
        let id = workspace::slack_id(id, 'F')?;
        let offset = offset.parse::<usize>()?;
        let data = self.slack("files.info", json!({"file":id})).await?;
        let file = &data["file"];
        if file["id"] != id || !shared(file, channel) {
            return Err(notice("choose a canvas shared in this conversation."));
        }
        let url = file["url_private_download"]
            .as_str()
            .or_else(|| file["url_private"].as_str())
            .context("canvas url")?;
        let bytes = self
            .download_slack(reqwest::Url::parse(url)?, 512_000)
            .await?;
        let text = plain_html(std::str::from_utf8(&bytes)?);
        let page = text.chars().skip(offset).take(10500).collect::<String>();
        let next = if text.chars().count() > offset.saturating_add(10500) {
            format!("\nContinue with “read canvas {id} {}”.", offset + 10500)
        } else {
            String::new()
        };
        Ok(format!("{}\n{page}{next}", s(&file["title"])))
    }
}
#[test]
fn canvas_scope_and_text() {
    let f = json!({"filetype":"quip","shares":{"private":{"G0":[{"ts":"1"}]}}});
    assert!(shared(&f, "G0") && !shared(&f, "C1"));
    assert!(!shared(&json!({"filetype":"text","channels":["C1"]}), "C1"));
    assert_eq!(
        plain_html("<h1>A &amp; B</h1><ul><li>one</li><li>two</li></ul>"),
        "A & B\n• one\n• two"
    );
}

#[tokio::test]
async fn listing_and_direct_reads_share_the_channel_boundary() -> Result<()> {
    let b = tests::fixture();
    let hidden = json!({"id":"F22222","title":"other channel","filetype":"canvas","groups":["G1"]});
    b.db.put("fixture:files.list",&json!({"files":[{"id":"F11111","title":"ours","filetype":"canvas","channels":["C1"]},hidden]}),DAY)?;
    let list = b.canvas_read("C1", "!canvases", "").await?;
    assert!(list.contains("ours") && !list.contains("other channel"));
    b.db.put("fixture:files.info", &json!({"file":hidden}), DAY)?;
    assert!(b.canvas_read("C1", "!read_canvas", "F22222").await.is_err());
    Ok(())
}
