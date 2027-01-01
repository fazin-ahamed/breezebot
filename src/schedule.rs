use crate::{tools::notice, *};
use croner::Cron;
use jiff::{Timestamp, tz::TimeZone};
fn zone(v: &str) -> Result<TimeZone> {
    TimeZone::get(v).map_err(|_| notice("Use an IANA time zone such as Asia/Dubai."))
}
pub fn parse<'a>(cmd: &str, args: &'a str) -> Result<(Value, &'a str)> {
    let (tz, rest) = args
        .split_once(' ')
        .ok_or_else(|| notice("Supply a timezone, schedule and prompt."))?;
    zone(tz)?;
    let (pattern, prompt) = if cmd == "!daily" {
        let (clock, prompt) = rest.split_once(' ').context("missing prompt")?;
        let (h, m) = clock
            .split_once(':')
            .ok_or_else(|| notice("Use !daily Asia/Dubai 09:00 prompt."))?;
        let (h, m) = (h.parse::<u8>()?, m.parse::<u8>()?);
        (format!("{m} {h} * * *"), prompt)
    } else {
        let (pattern, prompt) = rest
            .split_once('|')
            .ok_or_else(|| notice("Use !cron Asia/Dubai 0 9 * * 1-5 | prompt."))?;
        (pattern.trim().into(), prompt)
    };
    if pattern.len() > 100 || pattern.split_whitespace().count() != 5 {
        return Err(notice("Use a five-field cron schedule."));
    }
    let mut v = json!({"tz":tz,"cron":pattern});
    let due = next(&v, now())?;
    if next(&v, due)? - due < 900 {
        return Err(notice("Minimum schedule interval is 15 minutes."));
    }
    v["due"] = json!(due);
    Ok((v, prompt.trim()))
}

pub fn next(task: &Value, after: i64) -> Result<i64> {
    if let Some(interval) = task["interval"].as_i64() {
        return Ok(after + interval);
    }
    let z = zone(s(&task["tz"]))?;
    let c = s(&task["cron"])
        .parse::<Cron>()
        .map_err(|_| notice("Invalid cron expression."))?;
    let from = Timestamp::from_second(after)?.to_zoned_datetime(z);
    Ok(c.find_next_occurrence(&from, false)
        .map_err(|_| notice("No upcoming time for this schedule."))?
        .timestamp()
        .as_second())
}

pub fn quiet(args: &str) -> Result<Value> {
    if args == "off" {
        return Ok(Value::Null);
    }
    let (tz, hours) = args
        .split_once(' ')
        .ok_or_else(|| notice("Use !quiet Asia/Dubai 22-07 or !quiet off."))?;
    zone(tz)?;
    let (a, b) = hours.split_once('-').context("hours")?;
    let (a, b) = (a.parse::<u32>()?, b.parse::<u32>()?);
    if a > 23 || b > 23 || a == b {
        return Err(notice(
            "Choose different start and end hours from 00 to 23.",
        ));
    }
    Ok(json!({"tz":tz,"start":a,"end":b}))
}
pub fn muted(q: &Value, time: i64) -> Result<bool> {
    if q.is_null() {
        return Ok(false);
    }
    let h = Timestamp::from_second(time)?
        .to_zoned_datetime(zone(s(&q["tz"]))?)
        .hour() as u64;
    let (a, b) = (
        q["start"].as_u64().context("start")?,
        q["end"].as_u64().context("end")?,
    );
    Ok(if a < b {
        (a..b).contains(&h)
    } else {
        h >= a || h < b
    })
}

pub fn record(t: &mut Value, at: i64, status: &str) {
    let mut runs = t["runs"].as_array().cloned().unwrap_or_default();
    runs.insert(0, json!([at, status]));
    runs.truncate(10);
    t["runs"] = json!(runs);
    if status == "quiet" {
        return;
    }
    let failures = if status == "ok" {
        0
    } else {
        t["failures"].as_i64().unwrap_or_default() + 1
    };
    t["failures"] = json!(failures);
    if failures > 0 {
        t["due"] = json!(
            t["due"]
                .as_i64()
                .unwrap_or_default()
                .max(at + 900 * (1 << failures.min(6)))
        );
        if failures >= 4 {
            t["paused"] = json!(true);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schedules_handle_zones_and_failure_limits() {
        let (mut t, prompt) = parse("!cron", "Asia/Dubai 0 9 * * * | Hello").unwrap();
        assert_eq!(prompt, "Hello");
        assert_eq!(next(&t, 0).unwrap(), 18000);
        assert!(parse("!cron", "UTC * * * * * | flood").is_err());
        assert!(parse("!daily", "Mars/Here 12:00 hi").is_err());
        let q = quiet("Asia/Dubai 22-07").unwrap();
        assert!(muted(&q, 0).unwrap() && !muted(&q, 18000).unwrap());
        for _ in 0..4 {
            record(&mut t, now(), "failed");
        }
        assert_eq!(t["paused"], true);
        let t = json!({"tz":"America/New_York","cron":"0 9 * * *"});
        let first = next(
            &t,
            "2026-03-07T01:00:00Z"
                .parse::<Timestamp>()
                .unwrap()
                .as_second(),
        )
        .unwrap();
        assert_eq!(next(&t, first).unwrap() - first, 23 * 3600);
    }
}

// Natural weekly requests are restricted to owner DMs. No guessed workspaces.
pub fn weekly(args: &str) -> Result<(Value, &str)> {
    let (day, rest) = args
        .split_once([' ', ','])
        .ok_or_else(|| notice("Try “every Friday, summarize channel #ship”."))?;
    let dow = [
        "sunday",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
    ]
    .iter()
    .position(|d| day.eq_ignore_ascii_case(d))
    .context("weekday")?;
    let mut rest = rest.trim_start_matches([' ', ',']);
    let mut h = 9u8;
    let mut m = 0u8;
    if let Some(detail) = rest.strip_prefix("at ") {
        let (when, task) = detail.split_once(' ').context("weekly task")?;
        let (hours, minutes) = when
            .trim_end_matches(',')
            .split_once(':')
            .ok_or_else(|| notice("Use a 24-hour time like 14:30."))?;
        h = hours.parse()?;
        m = minutes.parse()?;
        rest = task;
    }
    let mut task = json!({"tz":"Asia/Dubai","cron":format!("{m} {h} * * {dow}")});
    task["due"] = json!(next(&task, now())?);
    Ok((task, rest))
}
