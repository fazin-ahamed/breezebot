// Estimated microdollars, using short-context standard rates and a safety margin.
// A reservation survives crashes or uncertain provider outcomes. Never replay a failed call.
use crate::{
    tools::{notice, request},
    *,
};

pub const LIMIT: i64 = 25_000_000;
pub const IMAGE_MODEL: &str = "gpt-image-2.6-flare";
pub const IMAGE_LIMIT: i64 = 20;
pub const IMAGE_BUDGET: i64 = 1_500_000;
pub const BUFFER: i64 = 1_250_000;

fn estimate(params: &Value, result: Option<&Value>, request_bytes: usize) -> i64 {
    if params["model"] == semantic::MODEL {
        let tokens = result
            .and_then(|v| v["usage"]["prompt_tokens"].as_u64())
            .unwrap_or(request_bytes as u64);
        return tokens.div_ceil(50).max(1) as i64;
    }
    if params["model"] == IMAGE_MODEL {
        // Text-only request, one square PNG. Retain the reservation on incomplete usage.
        let usage = result.map(|r| &r["usage"]);
        let input = usage
            .and_then(|u| u["input_tokens"].as_i64())
            .unwrap_or(s(&params["prompt"]).len() as i64 + 256);
        let output = usage
            .and_then(|u| u["output_tokens"].as_i64())
            .unwrap_or(2000);
        return 5 * input + 30 * output;
    }
    let usage = result.map(|v| &v["usage"]);
    let input = usage
        .and_then(|u| u["input_tokens"].as_i64())
        .unwrap_or_else(|| {
            if let Some(content) = params["input"][0]["content"].as_array()
                && content.iter().any(|p| p["type"] == "input_image")
            {
                // Reserve per image, never per base64 byte. Include every text part.
                1024 + content
                    .iter()
                    .map(|part| {
                        if part["type"] == "input_image" {
                            32768
                        } else {
                            s(&part["text"]).len() as i64
                        }
                    })
                    .sum::<i64>()
            } else {
                request_bytes as i64 + 1024
            }
        });
    if params["model"] == "gpt-6-luna" {
        return (input + 7) / 8;
    }
    let output = usage
        .and_then(|u| u["output_tokens"].as_i64())
        .or_else(|| params["max_output_tokens"].as_i64())
        .unwrap_or(3200);
    let tool = s(&params["tools"][0]["type"]);
    let web = if tool == "web_search" {
        result
            .and_then(|v| v["output"].as_array())
            .map(|items| {
                items
                    .iter()
                    .filter(|v| v["type"] == "web_search_call")
                    .count() as i64
            })
            .unwrap_or_else(|| params["max_tool_calls"].as_i64().unwrap_or(2))
            .max(1)
    } else {
        0
    };
    // Charge uncached rates even for cache hits. Allow for search context and cache writes.
    let context = if usage.is_none() { web * 32_000 } else { 0 };
    let (read, write) = if params["model"] == "gpt-6.1-terra" {
        (1, 5)
    } else {
        (2, 10)
    };
    ((input + context) * read * 5 + 3) / 4 + output * write + web * 10_000
}

impl Bot {
    pub fn image_usage(&self) -> Result<String> {
        let month = self.db.month()?;
        let attempts = self
            .db
            .get(&format!("images:{month}"))?
            .as_i64()
            .unwrap_or(0);
        let spent = self
            .db
            .get(&format!("pictures:{month}"))?
            .as_i64()
            .unwrap_or(0);
        Ok(format!(
            "{attempts}/{} attempts · ${:.3} of ${:.2}",
            IMAGE_LIMIT,
            spent as f64 / 1e6,
            IMAGE_BUDGET as f64 / 1e6
        ))
    }

    fn bill_feature(
        &self,
        month: &str,
        amount: i64,
        image: bool,
        reserving: bool,
        feature: &str,
    ) -> Result<bool> {
        let actor = control::actor().unwrap_or_else(|| self.owner.clone());
        let personal = format!("personal:{month}:{actor}");
        let pictures = format!("pictures:{month}");
        let count = format!("images:{month}");
        let limit = self
            .db
            .get(&format!("limit:{actor}"))?
            .as_i64()
            .unwrap_or(LIMIT);
        let cap = |v| if reserving { v } else { i64::MAX };
        let feature_key = format!("meter:{month}:{feature}");
        let old = self
            .db
            .get(&format!("{month}:{feature}"))?
            .as_i64()
            .unwrap_or_default();
        if self.db.get(&feature_key)?.is_null() {
            self.db.put(&feature_key, &json!(old), 90 * DAY)?;
        }
        let mut changes = vec![
            (
                &feature_key as &str,
                amount,
                cap(self.feature_limit(feature)?),
            ),
            (month, amount, cap(LIMIT - BUFFER)),
            (&personal, amount, cap(limit)),
        ];
        if image {
            changes.push((&pictures, amount, cap(IMAGE_BUDGET)));
            if reserving {
                changes.push((&count, 1, IMAGE_LIMIT));
            }
        }
        self.db.charge_all(&changes)
    }
    #[cfg(test)]
    fn bill(&self, month: &str, amount: i64, image: bool, reserving: bool) -> Result<bool> {
        self.bill_feature(
            month,
            amount,
            image,
            reserving,
            if image { "image" } else { "quick" },
        )
    }
    #[cfg(test)]
    fn reserve_image(&self, month: &str, amount: i64) -> Result<bool> {
        self.bill(month, amount, true, true)
    }

    pub async fn call_provider(&self, params: &Value, feature: &str) -> Result<Value> {
        self.permitted(feature)?;
        let _ = control::RUN.try_with(|r| self.trace(&r.key, "running", Some(feature)));
        let embedding = params["model"] == semantic::MODEL;
        #[cfg(test)]
        if embedding && self.token == "fake" && self.db.get("fixture:live_vectors")? != true {
            self.db.put("mock:vectors", params, DAY)?;
            return self.db.get("fixture:vectors");
        }
        #[cfg(test)]
        if self.token == "fake"
            && let Some(text) = self.db.get("fixture:ai")?.as_str()
        {
            let n = self.db.count("mock:ai", DAY)?;
            self.db.put("mock:input", &params["input"], DAY)?;
            self.db.put(&format!("mock:request:{n}"), params, DAY)?;
            let script = self.db.get(&format!("fixture:turn:{n}"))?;
            if script.is_object() {
                return Ok(script);
            }
            return Ok(
                json!({"id":"resp_fixture","model":params["model"],"status":"completed","output":[{"type":"message","id":"msg_fixture","status":"completed","role":"assistant","content":[{"type":"output_text","text":text,"annotations":[]}]}]}),
            );
        }
        let key = required("OPENAI_API_KEY").map_err(|_| notice("OpenAI isn't configured yet."))?;
        let decision = params["model"] == "gpt-6-luna";
        let image = params["model"] == IMAGE_MODEL;
        let (endpoint, timeout, max) = if embedding {
            ("embeddings", 4, 500_000)
        } else if decision {
            ("decisions", 3, 64_000)
        } else if image {
            ("images/generations", 180, 12_000_000)
        } else {
            ("responses", 80, 2_000_000)
        };
        let month = self.db.month()?;
        let body = serde_json::to_vec(params)?;
        let request_bytes = body.len();
        let reserve = estimate(params, None, request_bytes);
        if self.cancelled() {
            return Err(notice("Stopped."));
        }
        if !self.bill_feature(&month, reserve, image, true, feature)? {
            return Err(notice(if image {
                "Image allowance reached. The workspace shares 20 attempts each UTC month, subject to image, member and workspace budgets."
            } else {
                "Monthly feature, member or workspace AI allowance reached. Local commands still work."
            }));
        }
        let started = std::time::Instant::now();
        let req = self
            .http
            .post(format!("https://api.openai.com/v1/{endpoint}"))
            .bearer_auth(key)
            .timeout(Duration::from_secs(timeout))
            .header("Content-Type", "application/json")
            .body(body);
        let fetch = async {
            if params["stream"] == true {
                self.sse(req).await
            } else {
                request(req, "OpenAI", max).await
            }
        };
        let result = tokio::select! {
            value=fetch=>value,
            _=async {loop {tokio::time::sleep(Duration::from_millis(350)).await;if self.cancelled(){break;}}}=>return Err(notice("Cancelled.")),
        };
        let Ok(mut data) = result else {
            self.metric("provider_errors");
            return result;
        };
        if embedding && data["usage"]["prompt_tokens"].is_u64() {
            data["usage"]["input_tokens"] = data["usage"]["prompt_tokens"].clone();
        }
        let actual = estimate(params, Some(&data), request_bytes);
        self.bill_feature(&month, actual - reserve, image, false, feature)?;
        if !decision && !image {
            let tokens = data["usage"]["input_tokens"].as_u64().unwrap_or(0)
                + data["usage"]["output_tokens"].as_u64().unwrap_or(0);
            let _ = control::RUN.try_with(|r| r.stream.lock().unwrap().tokens += tokens);
        }
        let _ = self.db.charge_all(&[
            (
                &format!("cost:{month}:{}", s(&params["model"])),
                actual,
                i64::MAX,
            ),
            (&format!("{month}:{feature}"), actual, i64::MAX),
        ]);
        let elapsed = started.elapsed().as_millis() as u64;
        self.db.put(
            &format!("perf:{}:{}", now(), id()),
            &json!([elapsed, actual]),
            DAY,
        )?;
        if decision {
            if let Some(tokens) = data["usage"]["input_tokens"].as_i64() {
                let _ = self.db.charge(
                    &format!("metric:{}:routing_tokens", now() / DAY),
                    tokens,
                    i64::MAX,
                );
            }
            self.metric("decisions");
        } else if image {
            self.metric("images");
        } else if self
            .record_usage(&data, started.elapsed().as_millis() as u64)
            .is_err()
        {
            eprintln!("Could not record token counts");
        }
        Ok(data)
    }
    pub fn performance(&self) -> Result<String> {
        let mut ms = Vec::new();
        let mut cost = 0u64;
        self.db.scan("perf:", None, |v| {
            if let Some(time) = v[0].as_u64() {
                ms.push(time);
            }
            cost += v[1].as_u64().unwrap_or_default();
        })?;
        if ms.is_empty() {
            return Ok("No completed calls in 24h".into());
        }
        ms.sort_unstable();
        let pct = |n: usize| ms[(ms.len() * n).div_ceil(100) - 1];
        Ok(format!(
            "{} calls · p50 {} ms · p95 {} ms · ${:.4}/call",
            ms.len(),
            pct(50),
            pct(95),
            cost as f64 / 1e6 / ms.len() as f64
        ))
    }
    pub fn metric(&self, name: &str) {
        let _ = self
            .db
            .count(&format!("metric:{}:{name}", now() / DAY), 2 * DAY);
    }
    pub fn metric_today(&self, name: &str) -> i64 {
        self.db
            .get(&format!("metric:{}:{name}", now() / DAY))
            .ok()
            .and_then(|n| n.as_i64())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reservations_are_atomic_and_refunds_release_headroom() {
        let db = Store::open(":memory:").unwrap();
        let month = db.month().unwrap();
        assert!(db.charge(&month, 80, 100).unwrap());
        assert!(!db.charge(&month, 30, 100).unwrap());
        assert_eq!(db.get(&month).unwrap(), 80);
        assert!(db.charge(&month, -20, 100).unwrap());
        assert!(db.charge(&month, 40, 100).unwrap());
        assert!(db.charge("month:next", 10, 100).unwrap());
        assert_eq!(db.get(&month).unwrap(), 100);
    }
    #[test]
    fn image_caps_are_shared_and_roll_over_atomically() {
        let b = crate::tests::fixture();
        let month = b.db.month().unwrap();
        for _ in 0..20 {
            assert!(b.reserve_image(&month, 43585).unwrap());
        }
        assert!(!b.reserve_image(&month, 43585).unwrap());
        assert_eq!(b.db.get(&month).unwrap(), 871700);
        assert!(b.image_usage().unwrap().contains("20/20"));
        assert!(b.reserve_image("next", IMAGE_BUDGET).unwrap());
        assert!(!b.reserve_image("next", 1).unwrap());
        assert_eq!(b.db.get("images:next").unwrap(), 1);
        assert_eq!(b.db.get("next").unwrap(), IMAGE_BUDGET);
        b.db.charge("full", LIMIT - BUFFER, i64::MAX).unwrap();
        assert!(!b.reserve_image("full", 1).unwrap());
        assert!(b.db.get("images:full").unwrap().is_null());
    }
    #[test]
    fn priced_tools_and_models() {
        let response = json!({"usage":{"input_tokens":1000,"output_tokens":100},"output":[{"type":"web_search_call"}]});
        let charge = |model: &str, tool: &str| {
            estimate(
                &json!({"model":model,"tools":[{"type":tool}]}),
                Some(&response),
                0,
            )
        };
        assert_eq!(charge("gpt-6.2-sol", ""), 3500);
        assert_eq!(charge("gpt-6.1-terra", ""), 1750);
        assert_eq!(charge("gpt-6-luna", ""), 125);
        assert_eq!(charge("gpt-6.2-sol", "web_search"), 13500);
        assert_eq!(charge(IMAGE_MODEL, ""), 8000);
    }
}

#[tokio::test]
async fn individual_limit_cannot_debit_workspace_on_denial() {
    let b = crate::tests::fixture();
    b.manage("UOWNER", "D123", "!limit", "UOTHER 1").unwrap();
    let run = control::Run {
        user: "UOTHER".into(),
        channel: "D1".into(),
        thread: "1".into(),
        key: "example".into(),
        stream: Default::default(),
    };
    control::RUN
        .scope(run, async {
            assert!(!b.bill("month", 10001, true, true).unwrap());
            assert!(b.db.get("month").unwrap().is_null());
            assert!(b.bill("month", 10000, false, true).unwrap());
            assert!(!b.bill("month", 1, false, true).unwrap());
        })
        .await;
}

#[cfg(test)]
#[tokio::test]
async fn feature_denial_preserves_headroom() -> Result<()> {
    let b = crate::tests::fixture();
    let month = b.db.month()?;
    b.policy("web", "owner", 1)?;
    assert!(b.bill_feature(&month, 9000, false, true, "web")?);
    assert!(!b.bill_feature(&month, 2000, false, true, "web")?);
    assert_eq!(b.db.get(&month)?, 9000);
    let run = control::Run {
        user: "UMEMBER".into(),
        channel: "D1".into(),
        thread: "1".into(),
        key: "key".into(),
        stream: Default::default(),
    };
    control::RUN
        .scope(run, async {
            assert!(b.permitted("web").is_err());
            assert!(b.permitted("quick").is_ok());
        })
        .await;
    b.policy("web", "off", 0)?;
    assert!(b.permitted("web").is_err());
    Ok(())
}
