use crate::{tools::notice, *};

// A file ID only locates a canvas. Slack must also report that this channel can see it.
fn shared(file: &Value, channel: &str) -> bool {
    (matches!(s(&file["filetype"]), "canvas" | "quip") || file["is_canvas"] == true)
        && visible(file, channel)
}

fn visible(file: &Value, channel: &str) -> bool {
    !channel.is_empty()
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
    async fn shared_canvas(&self, channel: &str, id: &str) -> Result<Value> {
        workspace::slack_id(id, 'F')?;
        let mut data = self.slack("files.info", json!({"file":id})).await?;
        let file = data["file"].take();
        if file["id"] != id || !shared(&file, channel) {
            return Err(notice("choose a canvas shared in this conversation."));
        }
        Ok(file)
    }

    async fn sections(&self, id: &str, term: &str) -> Result<Vec<String>> {
        ensure!(term.len() <= 180, "canvas query too long");
        let criteria = if term.is_empty() {
            json!({"section_types":["any_header"]})
        } else {
            json!({"contains_text":term})
        };
        let result = self
            .slack(
                "canvases.sections.lookup",
                json!({"canvas_id":id,"criteria":criteria}),
            )
            .await?;
        let rows = result["sections"]
            .as_array()
            .context("missing section list")?;
        rows.iter()
            .map(|row| {
                let id = s(&row["id"]);
                ensure!(
                    !id.is_empty()
                        && id.len() <= 160
                        && id
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"_-:".contains(&c)),
                    "invalid section id"
                );
                Ok(id.to_owned())
            })
            .collect()
    }

    pub(crate) async fn canvas_target(&self, channel: &str, id: &str, term: &str) -> Result<Value> {
        if term.trim().is_empty() {
            return Err(notice("Choose text unique to one section."));
        }
        let file = self.shared_canvas(channel, id).await?;
        let updated = file["updated"]
            .as_i64()
            .ok_or_else(|| notice("Slack didn't provide a canvas revision."))?;
        let sections = self.sections(id, term).await?;
        let [section] = sections.as_slice() else {
            return Err(notice("Choose text matching exactly one canvas section."));
        };
        Ok(json!({"id":section,"updated":updated,"match":term,"channel":channel}))
    }

    pub(crate) async fn shared_files(
        &self,
        channel: &str,
        query: &str,
        canvases: bool,
    ) -> Result<Vec<(String, String)>> {
        let query = query.to_ascii_lowercase();
        let types = if canvases { "canvas" } else { "all" };
        let data = self
            .slack(
                "files.list",
                json!({"types":types,"channel":channel,"count":50}),
            )
            .await?;
        let mut rows = vec![];
        for file in data["files"]
            .as_array()
            .context("Slack file list")?
            .iter()
            .take(50)
        {
            let title = file["title"].as_str().unwrap_or(s(&file["name"]));
            let id = s(&file["id"]);
            if !visible(file, channel)
                || canvases && !shared(file, channel)
                || file["is_tombstoned"] == true
                || workspace::slack_id(id, 'F').ok() != Some(id)
                || projects::private(title)
                || !title.to_ascii_lowercase().contains(&query)
            {
                continue;
            }
            rows.push((id.to_owned(), cut(&title.replace(['\r', '\n'], " "), 150)));
        }
        Ok(rows)
    }

    pub async fn canvas_read(&self, channel: &str, cmd: &str, args: &str) -> Result<String> {
        if matches!(cmd, "!canvases" | "!shared_files") {
            let canvases = cmd == "!canvases";
            let rows = self.shared_files(channel, args, canvases).await?;
            let kind = if canvases { "canvases" } else { "files" };
            if rows.is_empty() {
                return Ok(format!("no matching {kind} in the latest 50 shared here."));
            }
            let list = rows
                .iter()
                .map(|(id, title)| format!("{title} · {id}"))
                .collect::<Vec<_>>()
                .join("\n");
            return Ok(if canvases {
                format!("{list}\nSay “read canvas ID” to open one.")
            } else {
                list
            });
        }
        let (id, rest) = args.split_once(' ').unwrap_or((args, ""));
        let id = workspace::slack_id(id, 'F')?;
        let file = self.shared_canvas(channel, id).await?;
        if cmd == "!sections" {
            let ids = self.sections(id, rest.trim()).await?;
            if ids.is_empty() {
                return Ok("no matching sections in this canvas.".into());
            }
            return Ok(format!(
                "{} · {} matching sections\n{}",
                s(&file["title"]),
                ids.len(),
                ids.into_iter().take(24).collect::<Vec<_>>().join("\n")
            ));
        }
        let offset = if rest.is_empty() {
            0
        } else {
            rest.parse::<usize>()?
        };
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
