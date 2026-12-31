pub(crate) mod capacity;
use super::{Tokens, Usage};

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

#[derive(Serialize, Deserialize)]
pub(super) struct Window {
    used_percent: f64,
    window_minutes: u64,
    resets_at: i64,
}

#[derive(Serialize)]
pub(super) struct Limits {
    observed_at: i64,
    windows: Vec<Window>,
}

fn quota(usage: &mut Usage, at: i64, limits: &Value) {
    if limits["limit_id"].as_str().is_some_and(|id| id != "codex") {
        return;
    }
    let windows: Vec<Window> = ["primary", "secondary"]
        .into_iter()
        .filter_map(|key| serde_json::from_value::<Window>(limits[key].clone()).ok())
        .filter(|w| {
            w.window_minutes > 0 && (0.0..=100.0).contains(&w.used_percent) && w.resets_at > at
        })
        .collect();
    if let Some(sample) = capacity::Sample::new(at, &windows) {
        usage.samples.push(sample);
    }
    if !windows.is_empty() && usage.limits.as_ref().is_none_or(|l| l.observed_at <= at) {
        usage.limits = Some(Limits {
            observed_at: at,
            windows,
        });
    }
}

fn tokens(value: &Value) -> Tokens {
    let get = |key: &str| value[key].as_u64().unwrap_or_default();
    let input = get("input_tokens");
    let cache_read = get("cached_input_tokens").min(input);
    let cache_write = get("cache_write_input_tokens").min(input - cache_read);
    // Codex already includes reasoning in output and cached tokens in input.
    Tokens {
        input: input - cache_read - cache_write,
        cache_read,
        cache_write,
        output: get("output_tokens"),
    }
}

#[derive(Default)]
struct Log {
    model: String,
    last_total: Option<Value>,
    modern: bool,
    session: String,
}

type Responses = HashSet<(String, String)>;

impl Log {
    fn event(&mut self, entry: &Value, usage: &mut Usage, seen: &mut Responses) {
        let p = &entry["payload"];
        let kind = entry["type"].as_str().unwrap_or_default();
        if kind == "turn_context" {
            if let Some(model) = p["model"].as_str() {
                self.model = model.into();
            }
            return;
        }
        let Some(at) = entry["timestamp"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        else {
            return;
        };
        let at = at.with_timezone(&Local);
        let counts = match kind {
            "token_usage_record" => {
                self.modern = true;
                if let Some(id) = p["response_id"].as_str().filter(|s| !s.is_empty())
                    && !p["thread_token_usage"].is_null()
                    && !seen.insert((id.into(), p["thread_token_usage"].to_string()))
                {
                    return;
                }
                &p["usage"]
            }
            "event_msg" if p["type"] == "token_count" => {
                quota(usage, at.timestamp(), &p["rate_limits"]);
                // New clients emit a quota event after each usage record.
                if self.modern {
                    return;
                }
                let info = &p["info"];
                let total = &info["total_token_usage"];
                if total.as_object().is_some_and(|map| !map.is_empty()) {
                    if self.last_total.as_ref() == Some(total) {
                        return;
                    }
                    self.last_total = Some(total.clone());
                }
                &info["last_token_usage"]
            }
            _ => return,
        };
        let model = p["model"].as_str().unwrap_or(&self.model);
        usage.record(
            at,
            &self.session,
            "openai",
            if model.is_empty() { "unknown" } else { model },
            tokens(counts),
        );
    }
}

fn scan(
    ctx: &dyn Fn() -> bool,
    path: &Path,
    usage: &mut Usage,
    seen: &mut Responses,
) -> io::Result<()> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut log = Log {
        session: path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        ..Default::default()
    };
    let mut line = Vec::new();
    // Large message attachments should not grow the buffer without bound.
    const MAX: u64 = 1024 * 1024;
    loop {
        if ctx() {
            usage.status = "partial";
            break;
        }
        line.clear();
        let n = reader.by_ref().take(MAX).read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        if line.last() != Some(&b'\n') {
            if n as u64 == MAX {
                reader.skip_until(b'\n')?;
            }
            continue;
        }
        let Ok(raw) = std::str::from_utf8(&line) else {
            continue;
        };
        if !raw.contains("\"token_usage_record\"")
            && !raw.contains("\"token_count\"")
            && !raw.contains("\"turn_context\"")
        {
            continue;
        }
        if let Ok(event) = serde_json::from_str::<Value>(raw) {
            log.event(&event, usage, seen);
        } else {
            usage.status = "partial";
        }
    }
    Ok(())
}

pub(super) fn collect(ctx: &dyn Fn() -> bool, home: &Path, usage: &mut Usage) {
    let mut seen = Responses::new();
    let mut dirs = vec![home.join("archived_sessions"), home.join("sessions")];
    while let Some(dir) = dirs.pop() {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => {
                usage.status = "partial";
                continue;
            }
        };
        if usage.status == "missing" {
            usage.status = "ok";
        }
        for entry in entries {
            if ctx() {
                usage.status = "partial";
                return;
            }
            let Ok(entry) = entry else {
                usage.status = "partial";
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                usage.status = "partial";
                continue;
            };
            if kind.is_dir() {
                dirs.push(entry.path());
                continue;
            }
            if !kind.is_file() || !entry.path().extension().is_some_and(|ext| ext == "jsonl") {
                continue;
            }
            // A resumed session may be in an old directory. Check file time.
            if let Ok(modified) = entry.metadata().and_then(|m| m.modified())
                && DateTime::<Local>::from(modified).date_naive() < usage.first
            {
                continue;
            }
            if scan(ctx, &entry.path(), usage, &mut seen).is_err() {
                usage.status = "partial";
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn modern_record_and_repeated_quota_do_not_double_count() {
        let now = Local::now();
        let mut u = Usage::new(now.date_naive());
        let mut log = Log::default();
        let mut seen = Responses::new();
        let record = json!({"timestamp":now.to_rfc3339(),"type":"token_usage_record","payload":{
            "model":"sample","response_id":"r","thread_token_usage":{"total_tokens":105},
            "usage":{"input_tokens":100,"cached_input_tokens":70,"cache_write_input_tokens":5,"output_tokens":5,"reasoning_output_tokens":3}}});
        for _ in 0..2 {
            log.event(&record, &mut u, &mut seen);
        }
        log.event(&json!({"timestamp":now.to_rfc3339(),"type":"event_msg","payload":{"type":"token_count",
            "info":{"last_token_usage":{"input_tokens":100}},"rate_limits":{"secondary":{"used_percent":47.0,"window_minutes":10080,"resets_at":now.timestamp()+10}}}}),&mut u,&mut seen);
        assert_eq!(u.week.tokens.total(), 105);
        assert_eq!(u.week.tokens.input, 25);
        assert_eq!(u.limits.unwrap().windows[0].used_percent, 47.0);
    }

    #[test]
    fn equal_legacy_turns_with_different_running_totals_both_count() {
        let now = Local::now();
        let mut u = Usage::new(now.date_naive());
        let mut log = Log::default();
        for n in [10, 10, 20] {
            log.event(&json!({"timestamp":now.to_rfc3339(),"type":"event_msg","payload":{"type":"token_count",
                "info":{"total_token_usage":{"total_tokens":n},"last_token_usage":{"output_tokens":10}}}}),&mut u,&mut Responses::new());
        }
        assert_eq!(u.week.tokens.total(), 20);
    }
}
