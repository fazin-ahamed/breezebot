use crate::{
    tools::{Work, notice},
    *,
};
use std::sync::{Mutex, Weak};
use tokio::sync::{Mutex as Gate, OwnedMutexGuard};

pub const FEATURES: [&str; 9] = [
    "quick", "standard", "deep", "brief", "web", "code", "image", "decision", "memory",
];
pub type Flights = Mutex<HashMap<String, Weak<Gate<()>>>>;

impl Bot {
    pub fn feature_limit(&self, name: &str) -> Result<i64> {
        Ok(self
            .db
            .get(&format!("cap:{name}"))?
            .as_i64()
            .unwrap_or(if name == "memory" {
                1_000_000
            } else {
                budget::LIMIT
            }))
    }

    pub async fn flight(&self, key: &str) -> OwnedMutexGuard<()> {
        let gate = {
            let mut gates = self.flights.lock().unwrap();
            gates.retain(|_, v| v.strong_count() > 0);
            let entry = gates.entry(key.into()).or_default();
            entry.upgrade().unwrap_or_else(|| {
                let gate = Arc::new(Gate::new(()));
                *entry = Arc::downgrade(&gate);
                gate
            })
        };
        gate.lock_owned().await
    }

    pub fn cache_hit(&self, row: &Value) -> Result<()> {
        self.metric("cache_hits");
        let n = row["tokens"].as_i64().unwrap_or_default();
        if n > 0 {
            self.db
                .charge(&format!("metric:{}:avoided", now() / DAY), n, i64::MAX)?;
        }
        Ok(())
    }

    pub fn tune_request(&self, params: &mut Value, work: Work) -> Result<()> {
        let low = self.pace()?.1;
        let text = params["input"]
            .as_array()
            .and_then(|rows| rows.last())
            .map(|r| s(&r["content"]))
            .unwrap_or_else(|| s(&params["input"]));
        let fenced = text.contains("```");
        let short = text.len() < 180 && !agent::demanding(text);
        let single = ["one search", "single search"]
            .iter()
            .any(|p| text.to_ascii_lowercase().contains(p));
        if work == Work::Search && (low || single || short) {
            params["max_tool_calls"] = json!(1);
        }
        if work == Work::Quick && short {
            params["max_output_tokens"] = json!(if low { 200 } else { 320 });
        }
        if low && matches!(work, Work::Chat | Work::Brief) {
            params["max_output_tokens"] = json!(600);
        }
        if work == Work::Deep && low && short && !fenced && params["reasoning"].is_object() {
            params["reasoning"]["effort"] = json!("low");
            params["max_output_tokens"] = json!(1600);
        }
        Ok(())
    }

    pub fn policy(&self, feature: &str, mode: &str, cents: i64) -> Result<()> {
        ensure!(
            FEATURES.contains(&feature)
                && matches!(mode, "everyone" | "owner" | "off")
                && (0..=2500).contains(&cents),
            "invalid policy"
        );
        self.db
            .put(&format!("cap:{feature}"), &json!(cents * 10000), 3650 * DAY)?;
        self.db
            .put(&format!("access:{feature}"), &json!(mode), 3650 * DAY)?;
        self.audit(
            &self.owner,
            &format!("policy {feature} · {mode} · {cents} cents"),
        );
        Ok(())
    }
    pub fn permitted(&self, feature: &str) -> Result<()> {
        let access = self.db.get(&format!("access:{feature}"))?;
        if access == "off"
            || (access == "owner" && control::actor().is_some_and(|u| u != self.owner))
        {
            return Err(notice("This feature is disabled for your account."));
        }
        Ok(())
    }
}

// Exact, standalone requests only. The cache never includes private model context.
pub fn fresh_only(q: &str) -> bool {
    q.to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| {
            matches!(
                w,
                "today"
                    | "tonight"
                    | "weather"
                    | "live"
                    | "latest"
                    | "current"
                    | "currently"
                    | "price"
                    | "prices"
                    | "stock"
                    | "now"
                    | "news"
                    | "fresh"
                    | "refresh"
                    | "updated"
                    | "status"
                    | "time"
                    | "score"
                    | "again"
                    | "recent"
                    | "newest"
                    | "yesterday"
                    | "tomorrow"
                    | "trending"
                    | "breaking"
                    | "week"
                    | "month"
                    | "deadline"
                    | "availability"
                    | "upcoming"
                    | "version"
                    | "update"
                    | "release"
            )
        })
}
pub fn local(prompt: &str) -> Option<String> {
    let lower = prompt
        .trim()
        .trim_end_matches(['?', '!', '.'])
        .to_ascii_lowercase();
    let t = lower
        .trim_start_matches("please ")
        .trim_start_matches("can you ");
    match t {
        "what is ysws"|"what does ysws mean"|"what's ysws"=>return Some("YSWS means You Ship, We Ship. you build and ship a project, then the program sends its reward. check https://ysws.hackclub.com for current programs.".into()),
        "what's hack club"|"what is hack club"=>return Some("Hack Club is a community of teens building software and hardware. start at https://hackclub.com or ask in #help.".into()),
        "what is nest"|"what's nest"=>return Some("Nest is Hack Club’s hosting service. start at https://hackclub.app and ask in #nest-help if you get stuck.".into()),
        _=>()
    }
    if [
        "where do i ",
        "where can i ",
        "what channel ",
        "which channel ",
        "where should i ",
    ]
    .iter()
    .any(|p| t.starts_with(p))
    {
        for (tokens, answer) in [
            (
                &["nest", "hosting", "host my"][..],
                "try #nest-help for hosting help. https://hackclub.app",
            ),
            (
                &["ship my", "show my", "share my", "finished project"],
                "show your finished project in #ship. include a demo or link so people can try it.",
            ),
            (
                &["get help", "ask for help", "ask questions"],
                "try #help on the Hack Club Slack. include what you tried and the exact error.",
            ),
        ] {
            if tokens.iter().any(|v| t.contains(v)) {
                return Some(answer.into());
            }
        }
    }
    let expr = t
        .trim_start_matches("what is ")
        .trim_start_matches("what's ")
        .trim_start_matches("calculate ")
        .trim_start_matches("convert ");
    if expr.len() > 90 || !expr.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
        return None;
    }
    let words: Vec<_> = expr.split_whitespace().collect();
    let number = |v: &str| {
        v.parse::<f64>()
            .ok()
            .filter(|x| x.is_finite() && x.abs() < 1e14)
    };
    let fmt = |v: f64| {
        if v == 0.0 {
            "0".into()
        } else if v.abs() < 1e-7 || v.abs() > 1e14 {
            format!("{v:e}")
        } else {
            format!("{v:.10}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string()
        }
    };
    if let [n, from, "to" | "in", to] = words.as_slice() {
        let x = number(n)?;
        let unit = |u: &str| {
            if u == "ms" {
                return Some((2, 0.001));
            }
            if u == "s" {
                return Some((2, 1.));
            }
            Some(match u.trim_end_matches('s') {
                "km" => (0, 1000.),
                "m" => (0, 1.),
                "cm" => (0, 0.01),
                "mm" => (0, 0.001),
                "mi" | "mile" => (0, 1609.344),
                "ft" | "feet" => (0, 0.3048),
                "in" | "inch" => (0, 0.0254),
                "kg" => (1, 1000.),
                "g" => (1, 1.),
                "lb" => (1, 453.59237),
                "second" | "sec" => (2, 1.),
                "minute" | "min" => (2, 60.),
                "hour" | "hr" => (2, 3600.),
                "day" => (2, 86400.),
                "mib" => (3, 1048576.),
                "gib" => (3, 1073741824.),
                "mb" => (3, 1e6),
                "gb" => (3, 1e9),
                "byte" => (3, 1.),
                _ => return None,
            })
        };
        let v = match (*from, *to) {
            ("c" | "°c", "f" | "°f") => x * 1.8 + 32.,
            ("f" | "°f", "c" | "°c") => (x - 32.) / 1.8,
            _ => {
                let a = unit(from)?;
                let b = unit(to)?;
                if a.0 != b.0 {
                    return None;
                }
                x * a.1 / b.1
            }
        };
        return Some(format!("{} {from} = {} {to}", fmt(x), fmt(v)));
    }
    if let [a, "of", b] = words.as_slice() {
        return Some(fmt(number(a.strip_suffix('%')?)? * number(b)? / 100.));
    }
    let (at, op) = expr
        .char_indices()
        .skip(1)
        .find(|(_, c)| "+-*/×÷".contains(*c))?;
    let a = number(expr[..at].trim())?;
    let b = number(expr[at + op.len_utf8()..].trim())?;
    let v = match op {
        '+' => a + b,
        '-' => a - b,
        '*' | '×' => a * b,
        '/' | '÷' if b != 0. => a / b,
        _ => return None,
    };
    v.is_finite().then(|| format!("{expr} = {}", fmt(v)))
}

pub fn steer(prompt: &str) -> Option<&str> {
    let lower = prompt.to_ascii_lowercase();
    [
        "wait actually ",
        "wait, actually ",
        "actually, ",
        "wait, instead ",
    ]
    .iter()
    .find(|p| lower.starts_with(**p))
    .map(|p| prompt[p.len()..].trim())
    .filter(|v| !v.is_empty() && v.len() <= 700)
}

pub fn snippet(text: &str) -> Option<(&'static str, &str)> {
    let (_, block) = text.split_once("```")?;
    let (language, body) = block.split_once('\n')?;
    let (code, _) = body.split_once("```")?;
    let file = match language.trim() {
        "rust" | "rs" => "snippet.rs",
        "js" | "javascript" => "snippet.js",
        "ts" | "typescript" => "snippet.ts",
        "python" | "py" => "snippet.py",
        "html" => "snippet.html",
        "css" => "snippet.css",
        "json" => "snippet.json",
        "go" => "snippet.go",
        _ => "snippet.txt",
    };
    (!code.trim().is_empty() && code.len() <= 12000).then_some((file, code))
}
