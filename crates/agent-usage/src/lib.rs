//! Local agent usage. Only aggregate counters and quota windows leave this module.
//! Keep the application and the billing provider distinct: an OpenAI request
//! made inside OpenCode belongs to OpenCode, not both applications.

mod codex;
mod opencode;

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use chrono::{DateTime, Datelike, Days, Local, NaiveDate};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Default)]
pub struct Collector {
    cache: Mutex<Option<(Instant, NaiveDate, Value)>>,
}

impl Collector {
    /// The host supplies cancellation, a scan deadline and bounded SQLite execution.
    pub fn snapshot(
        &self,
        cancelled: impl Fn() -> bool,
        scan_expired: impl Fn() -> bool,
        sqlite: impl Fn(&[&str]) -> Result<String, String>,
    ) -> Result<Value> {
        ensure!(!cancelled(), "usage collection cancelled");
        // On-demand only. Do not start a log scanner on desktop login.
        let mut cache = self
            .cache
            .try_lock()
            .map_err(|_| anyhow::anyhow!("usage collection busy"))?;
        let now = Local::now();
        let today = now.date_naive();
        if let Some((at, date, data)) = &*cache
            && *date == today
            && data["capacity"]["valid_until"]
                .as_i64()
                .is_none_or(|end| end > now.timestamp())
            && at.elapsed() < Duration::from_secs(60)
        {
            return Ok(data.clone());
        }
        let home = env_path("HOME").ok_or_else(|| anyhow::anyhow!("HOME is unset"))?;
        let codex_home = env_path("CODEX_HOME").unwrap_or_else(|| home.join(".codex"));
        let data = env_path("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
        let mut codex = Usage::new(today);
        let mut opencode = Usage::new(today);

        codex::collect(&scan_expired, &codex_home, &mut codex);
        ensure!(!cancelled(), "usage collection cancelled");
        opencode::collect(sqlite, &opencode::database(&data), &mut opencode);
        ensure!(!cancelled(), "usage collection cancelled");
        let capacity =
            codex::capacity::report(codex.limits.as_ref(), &mut codex.samples, now.timestamp());
        let report = json!({
        "capacity":capacity,
                   "collected_at":now.timestamp(),
                   "local_date":today.to_string(),
                   "week_start":codex.monday.to_string(),
                   "combined":{
                       "today":codex.days[6].tokens.total().saturating_add(opencode.days[6].tokens.total()),
                       "this_week":codex.calendar.tokens.total().saturating_add(opencode.calendar.tokens.total()),
                       "complete":codex.status=="ok" && opencode.status=="ok"
                   },
                   "codex":codex.report(),
                   "opencode":opencode.report(),
               });
        *cache = Some((Instant::now(), today, report.clone()));
        Ok(report)
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

#[derive(Default, Serialize, Clone, Copy, Debug, PartialEq)]
struct Tokens {
    input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
}

impl Tokens {
    fn total(self) -> u64 {
        self.input
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
            .saturating_add(self.output)
    }

    fn add(&mut self, other: Self) {
        self.input = self.input.saturating_add(other.input);
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
        self.output = self.output.saturating_add(other.output);
    }
}

#[derive(Default)]
struct Bucket {
    tokens: Tokens,
    sessions: HashSet<String>,
    models: BTreeMap<(String, String), Tokens>,
}

impl Bucket {
    fn add(&mut self, session: &str, provider: &str, model: &str, tokens: Tokens) {
        self.tokens.add(tokens);
        self.sessions.insert(session.into());
        self.models
            .entry((provider.into(), model.into()))
            .or_default()
            .add(tokens);
    }

    fn report(&self) -> Value {
        let models: Vec<_> = self
            .models
            .iter()
            .map(|((provider, model), tokens)| {
                json!({
                    "provider":provider,"model":model,"tokens":tokens,"total":tokens.total()
                })
            })
            .collect();
        json!({"total":self.tokens.total(),"tokens":self.tokens,"sessions":self.sessions.len(),"models":models})
    }
}

struct Usage {
    first: NaiveDate,
    days: [Bucket; 7],
    week: Bucket,
    calendar: Bucket,
    monday: NaiveDate,
    status: &'static str,
    limits: Option<codex::Limits>,
    samples: Vec<codex::capacity::Sample>,
}

impl Usage {
    fn new(today: NaiveDate) -> Self {
        Self {
            first: today - Days::new(6),
            days: Default::default(),
            week: Bucket::default(),
            calendar: Bucket::default(),
            monday: today - Days::new(today.weekday().num_days_from_monday().into()),
            status: "missing",
            limits: None,
            samples: Vec::new(),
        }
    }

    fn record(
        &mut self,
        at: DateTime<Local>,
        session: &str,
        provider: &str,
        model: &str,
        tokens: Tokens,
    ) {
        let index = (at.date_naive() - self.first).num_days();
        if tokens.total() == 0 || !(0..7).contains(&index) {
            return;
        }
        self.days[index as usize].add(session, provider, model, tokens);
        if at.date_naive() >= self.monday {
            self.calendar.add(session, provider, model, tokens);
        }
        self.week.add(session, provider, model, tokens);
    }

    fn report(&self) -> Value {
        let days: Vec<_> = self
            .days
            .iter()
            .enumerate()
            .map(|(i, b)| {
                json!({
                    "date":(self.first+Days::new(i as u64)).to_string(),
                    "total":b.tokens.total(),"tokens":b.tokens,"sessions":b.sessions.len()
                })
            })
            .collect();
        json!({"status":self.status,"today":self.days[6].report(),"this_week":self.calendar.report(),"last_7_days":self.week.report(),"days":days,"limits":self.limits})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn monday_starts_a_new_week() {
        use chrono::TimeZone;
        let monday = Local.with_ymd_and_hms(2026, 12, 28, 12, 0, 0).unwrap();
        let mut u = Usage::new(monday.date_naive());
        for at in [monday - Days::new(1), monday] {
            u.record(
                at,
                "s",
                "p",
                "m",
                Tokens {
                    output: 5,
                    ..Default::default()
                },
            );
        }
        assert_eq!(u.calendar.tokens.total(), 5);
        assert_eq!(u.week.tokens.total(), 10);
    }

    #[test]
    fn seven_local_dates_and_distinct_sessions() {
        let now = Local::now();
        let mut u = Usage::new(now.date_naive());
        for age in [0, 6, 7] {
            u.record(
                now - Days::new(age),
                "private-session",
                "p",
                "model",
                Tokens {
                    output: 10,
                    ..Default::default()
                },
            );
        }
        let report = u.report();
        assert_eq!(report["today"]["total"], 10);
        assert_eq!(report["last_7_days"]["total"], 20);
        assert_eq!(report["last_7_days"]["sessions"], 1);
        assert!(!report.to_string().contains("private-session"));
    }
}
