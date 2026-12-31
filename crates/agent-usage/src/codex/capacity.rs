//! Rebuild the estimate from persistent Codex observations, independent of
//! how often the user opens the panel. Never compare across reset boundaries.
use super::{Limits, Window};
use chrono::{DateTime, Local};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub(crate) struct Sample {
    at: i64,
    short_reset: i64,
    week_reset: i64,
    short: f64,
    week: f64,
}

fn window(windows: &[Window], minutes: u64) -> Option<&Window> {
    windows.iter().find(|w| w.window_minutes == minutes)
}

impl Sample {
    pub(super) fn new(at: i64, windows: &[Window]) -> Option<Self> {
        let short = window(windows, 300)?;
        let week = window(windows, 10080)?;
        Some(Self {
            at,
            short_reset: short.resets_at,
            week_reset: week.resets_at,
            short: short.used_percent,
            week: week.used_percent,
        })
    }
}

// One independent observation per window. Require enough movement to
// overcome integer rounding and agreement across three recent windows.
fn estimate(samples: &mut [Sample]) -> Option<f64> {
    samples.sort_by_key(|s| s.at);
    let mut spans: Vec<(Sample, Sample)> = Vec::new();
    for &s in samples.iter() {
        if let Some((first, last)) = spans.last_mut()
            && first.short_reset.abs_diff(s.short_reset) <= 10
            && first.week_reset.abs_diff(s.week_reset) <= 10
            && s.at < first.short_reset.min(first.week_reset)
        {
            if s.short >= last.short && s.week >= last.week {
                *last = s;
            }
        } else {
            spans.push((s, s))
        }
    }
    let mut short = 0.;
    let mut week = 0.;
    let mut recent = Vec::new();
    for (first, last) in spans.into_iter().rev() {
        let x = last.short - first.short;
        let y = last.week - first.week;
        if x < 20. {
            continue;
        }
        if y <= 0. || y > x {
            return None;
        }
        recent.push((x, y));
        short += x;
        week += y;
        if recent.len() == 5 {
            break;
        }
    }
    if recent.len() < 3 || short < 100. {
        return None;
    }
    let ratio = week / short;
    recent
        .iter()
        .all(|(x, y)| (y - x * ratio).abs() <= 1.25 + 0.1 * x * ratio)
        .then_some(ratio)
}

pub(crate) fn report(limits: Option<&Limits>, samples: &mut [Sample], now: i64) -> Option<Value> {
    let windows = &limits?.windows;
    let week = window(windows, 10080).filter(|w| w.resets_at > now)?;
    let short = window(windows, 300).filter(|w| w.resets_at > now);
    let remaining = 100. - week.used_percent;
    let bright =
        short.and_then(|s| Some(((100. - s.used_percent) * estimate(samples)?).min(remaining)));
    let next = short
        .filter(|s| s.used_percent > week.used_percent)
        .unwrap_or(week);
    let reset = DateTime::from_timestamp(next.resets_at, 0)?.with_timezone(&Local);
    Some(json!({
        "weekly_remaining":remaining,
        "estimated_available":bright,
        "reset_label":format!("{} reset {}",if next.window_minutes==300{"5h"}else{"Weekly"},reset.format("%-d %b %H:%M")),
        "valid_until":short.map_or(week.resets_at,|s|s.resets_at.min(week.resets_at))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn history() -> Vec<Sample> {
        (0..3)
            .flat_map(|i| {
                let start = Sample {
                    at: i * 18000,
                    short_reset: (i + 1) * 18000,
                    week_reset: 100000,
                    short: 0.,
                    week: 5. * i as f64,
                };
                [
                    start,
                    Sample {
                        at: start.at + 100,
                        short: 40.,
                        week: start.week + 5.,
                        ..start
                    },
                ]
            })
            .collect()
    }
    #[test]
    fn confidence_and_drift() {
        let mut h = history();
        assert_eq!(estimate(&mut h[..4]), None);
        h.reverse();
        assert_eq!(estimate(&mut h), Some(0.125));
        h[5].week += 6.;
        assert_eq!(estimate(&mut h), None);
    }
    #[test]
    fn reject_weekly_reset_inside_short_window() {
        let mut h = history();
        h[5].week_reset += 10000;
        assert_eq!(estimate(&mut h), None);
    }
    #[test]
    fn remaining_and_cap() {
        let mut l = Limits {
            observed_at: 0,
            windows: vec![
                Window {
                    used_percent: 31.,
                    window_minutes: 300,
                    resets_at: 500,
                },
                Window {
                    used_percent: 88.,
                    window_minutes: 10080,
                    resets_at: 1000,
                },
            ],
        };
        let r = report(Some(&l), &mut history(), 1).unwrap();
        assert_eq!(r["weekly_remaining"], 12.);
        assert_eq!(r["estimated_available"], 8.625);
        assert!(r["reset_label"].as_str().unwrap().starts_with("Weekly"));
        l.windows[1].used_percent = 98.;
        assert_eq!(
            report(Some(&l), &mut history(), 1).unwrap()["estimated_available"],
            2.
        );
        assert!(report(Some(&l), &mut history(), 501).unwrap()["estimated_available"].is_null());
        assert!(report(Some(&l), &mut history(), 1000).is_none());
    }
}
