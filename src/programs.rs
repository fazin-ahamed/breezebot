// Fetch only fixed public catalogs. Slack text and location never leave the process for these reads.
use crate::*;

pub fn related(text: &str) -> bool {
    [
        "ysws",
        "you ship we ship",
        "you ship, we ship",
        "hack club programs",
        "hack club events",
        "phantom shop",
        "taiyaki shop",
        "tty shop",
        "torque shop",
    ]
    .iter()
    .any(|w| text.contains(w))
}

fn source(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "upcoming" => (
            "https://hackclub.com/api/v1/events?status=upcoming&limit=100",
            "data",
        ),
        "ongoing" => (
            "https://hackclub.com/api/v1/events?status=ongoing&limit=100",
            "data",
        ),
        "phantom" => ("https://phantom.hackclub.com/api/shop", "products"),
        "taiyaki" => ("https://taiyaki.hackclub.com/api/shop/items", ""),
        "tty" => ("https://tty.hackclub.com/api/shop/catalog", "prizes"),
        "torque" => ("https://torque.hackclub.com/api/shop/marquee", ""),
        _ => return None,
    })
}

impl Bot {
    pub async fn programs(&self, query: &str) -> Result<String> {
        let q = query.trim().to_ascii_lowercase();
        let (first, term) = q.split_once(' ').unwrap_or((&q, ""));
        let (name, term) = if source(first).is_some() {
            (first, term.trim())
        } else {
            ("ongoing", q.as_str())
        };
        let (url, key) = source(name).unwrap();
        let cache = format!("web:catalog:{name}");
        let _guard = self.flight(&cache).await;
        let mut catalog = self.db.get(&cache)?;
        if catalog.is_null() {
            catalog = tools::request(
                self.http.get(url).timeout(Duration::from_secs(6)),
                "Hack Club",
                512_000,
            )
            .await?;
            ensure!(
                catalog.is_array() || catalog[key].is_array(),
                "invalid catalog"
            );
            self.db.put(&cache, &catalog, 600)?;
        }
        let rows = if key.is_empty() {
            &catalog
        } else {
            &catalog[key]
        };
        let mut out = format!("Source {url}");
        if name == "tty" {
            out.push_str(&format!(
                " (region {}, shells per hour {})",
                catalog["region"], catalog["rate"]
            ))
        }
        if name == "torque" {
            out.push_str(" (public sample only, volts)")
        }
        if name == "phantom" {
            out.push_str(&format!(" (shop open {})", catalog["shop"]["open"]))
        }
        let mut matched = 0;
        let mut returned = 0;
        for row in rows.as_array().context("catalog items")? {
            let title = s(&row["name"]);
            if title.is_empty()
                || row["available"] == false
                || row["isDraft"] == true
                || row["isActive"] == false
            {
                continue;
            }
            if !term.is_empty()
                && ![title, s(&row["slug"]), s(&row["description"])]
                    .iter()
                    .any(|s| s.to_ascii_lowercase().contains(term))
            {
                continue;
            }
            matched += 1;
            let mut line = format!("\n{title}");
            for field in [
                "url",
                "startDate",
                "endDate",
                "slackChannel",
                "priceHours",
                "regions",
                "cost",
                "shells",
                "per",
                "price",
                "requiresEligibility",
                "blackMarket",
                "countries",
            ] {
                if !row[field].is_null() {
                    line.push_str(&format!(" {field}={}", row[field]))
                }
            }
            if !term.is_empty() {
                for field in ["description", "requirements", "prices", "sale"] {
                    if !row[field].is_null() {
                        line.push_str(&format!(" {field}={}", row[field]))
                    }
                }
            }
            if out.len() + line.len() <= 9000 {
                out.push_str(&line);
                returned += 1
            }
        }
        Ok(format!(
            "{out}\n{returned}/{matched} matches. Narrow the query for details."
        ))
    }
}

#[tokio::test]
async fn catalog_filters_without_sending_queries() -> Result<()> {
    let b = tests::fixture();
    b.db.put("web:catalog:phantom",&json!({"products":[{"name":"Screen","priceHours":11,"countries":{"blocked":["XX"]}},{"name":"Screen 2","available":false},{"name":"Pen"}]}),600)?;
    let result = b.programs("Phantom screen").await?;
    assert!(
        result.contains("priceHours=11")
            && result.contains("XX")
            && !result.contains("Pen")
            && !result.contains("Screen 2")
    );
    Ok(())
}
#[tokio::test]
#[ignore = "Public program and shop catalogs, no user data"]
async fn live_catalogs() -> Result<()> {
    let b = tests::fixture();
    for name in ["ongoing", "upcoming", "phantom", "taiyaki", "tty", "torque"] {
        let result = b.programs(name).await.with_context(|| name)?;
        println!("{name} {}", result.lines().last().unwrap());
        assert!(result.contains("matches."));
    }
    Ok(())
}
