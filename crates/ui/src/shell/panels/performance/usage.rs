use super::*;

use serde::Deserialize;

pub(super) const HEIGHT: f32 = 2. * SPACE_SM + 1. + ROW_H;

#[derive(Deserialize)]
pub(in crate::shell) struct Usage {
    combined: Combined,
    capacity: Option<Capacity>,
    codex: Source,
    opencode: Source,
}
#[derive(Deserialize)]
struct Source {
    status: String,
    #[serde(default)]
    this_week: Week,
}
#[derive(Default, Deserialize)]
struct Week {
    models: Vec<Model>,
}
#[derive(Deserialize)]
struct Model {
    model: String,
    total: u64,
}
#[derive(Deserialize)]
struct Combined {
    today: u64,
    this_week: u64,
    complete: bool,
}
#[derive(Deserialize)]
struct Capacity {
    weekly_remaining: f64,
    estimated_available: Option<f64>,
    reset_label: String,
    valid_until: u64,
}

fn tokens(n: u64) -> String {
    for (unit, suffix) in [(1_000_000_000, "B"), (1_000_000, "M"), (1000, "K")] {
        if n >= unit {
            return format!("{:.1}{suffix}", n as f64 / unit as f64);
        }
    }
    n.to_string()
}

impl Usage {
    fn models(&self) -> Vec<(&str, u64)> {
        let mut totals = std::collections::BTreeMap::new();
        for m in self
            .codex
            .this_week
            .models
            .iter()
            .chain(&self.opencode.this_week.models)
        {
            if m.total > 0 && !m.model.is_empty() && m.model != "codex-auto-review" {
                let total = totals.entry(m.model.as_str()).or_insert(0_u64);
                *total = total.saturating_add(m.total);
            }
        }
        let mut ranked: Vec<_> = totals.into_iter().collect();
        ranked.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
        ranked
    }

    fn visible(&self) -> bool {
        [&self.codex, &self.opencode]
            .iter()
            .any(|s| matches!(s.status.as_str(), "ok" | "partial"))
    }

    fn totals(&self) -> String {
        let c = &self.combined;
        let prefix = if c.complete { "" } else { "Partial · " };
        format!(
            "{prefix}Tokens · {} this week · {} today",
            tokens(c.this_week),
            tokens(c.today)
        )
    }
}

pub(super) fn height(usage: Option<&Usage>) -> f32 {
    let Some(u) = usage.filter(|u| u.visible()) else {
        return 0.;
    };
    HEIGHT
        + if !u.models().is_empty() {
            // The card padding supplies the space below the model text.
            crate::theme::ROW_SINGLE - crate::theme::SPACE_XS
        } else {
            0.
        }
}

fn paint_models(p: &Painter, body: Rect, y: f32, usage: &Usage, palette: crate::theme::Palette) {
    let mut x = body.left();
    let cy = y + crate::theme::ROW_SINGLE / 2.;
    let font = text_medium(FONT_DETAIL);
    let bold = text(FONT_DETAIL);
    for (name, total) in usage.models() {
        let value = tokens(total);
        let width = p
            .layout_no_wrap(name.into(), font.clone(), palette.muted)
            .size()
            .x;
        let number = p
            .layout_no_wrap(value.clone(), bold.clone(), palette.text)
            .size()
            .x;
        let room = body.right() - x - number - SPACE_SM / 2.;
        if x > body.left() {
            if width + SPACE_MD > room {
                break;
            }
            p.text(
                pos2(x + SPACE_MD / 2., cy),
                egui::Align2::CENTER_CENTER,
                "·",
                bold.clone(),
                palette.muted,
            );
            x += SPACE_MD;
        }
        let label = shapes::elide_right(p, name, &font, room);
        text_left(p, x, cy, &label, &font, palette.muted);
        x += width.min(room) + SPACE_SM / 2.;
        text_left(p, x, cy, &value, &bold, palette.text);
        x += number;
    }
}

pub(super) fn paint(
    usage: Option<&Usage>,
    palette: crate::theme::Palette,
    p: &Painter,
    body: Rect,
    y: f32,
) {
    let Some(usage) = usage.filter(|u| u.visible()) else {
        return;
    };
    let x = body.left();
    let y = y + SPACE_SM;
    separator(
        p,
        Rect::from_min_size(pos2(x, y), vec2(body.width(), 1.)),
        palette.muted,
    );
    let y = y + 1. + SPACE_SM;
    let totals = usage.totals();
    let now = crate::shell::timing_now_ms() / 1000;
    let capacity = usage
        .capacity
        .as_ref()
        .filter(|c| u128::from(c.valid_until) > now);
    let subtitle = capacity.map_or("Codex quota unavailable", |c| c.reset_label.as_str());
    let title = capacity.map_or_else(
        || "AI usage".into(),
        |c| format!("Codex · {:.0}% left", c.weekly_remaining),
    );
    row_labels(p, x, y, &title, subtitle, palette);
    let remaining = capacity.map_or(0., |c| c.weekly_remaining) / 100.;
    let bright = capacity
        .and_then(|c| c.estimated_available)
        .unwrap_or_default()
        / 100.;
    let bar_x = x + LABEL_COL + SPACE_SM;
    let rect = Rect::from_min_size(pos2(bar_x, y), vec2(body.right() - bar_x, ROW_H));
    let label = shapes::elide_right(p, &totals, &text(FONT_BODY), rect.width() - SPACE_SM);
    paint_bar(
        p,
        rect,
        &[
            (bright, palette.primary),
            (
                remaining - bright,
                crate::color::with_alpha(palette.primary, GHOST_ALPHA),
            ),
        ],
        &label,
        0.,
        palette,
    );
    paint_models(p, body, y + ROW_H, usage, palette);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_fits_and_both_segments_render() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let palette = crate::theme::Tokens::shell(true).palette;
        let reset = "Weekly reset 28 May 23:59";
        let usage:Usage=serde_json::from_value(serde_json::json!({
            "combined":{"today":42800000,"this_week":123300000,"complete":true},
            "codex":{"status":"ok"},"opencode":{"status":"ok"},
            "capacity":{"weekly_remaining":12,"estimated_available":8.625,"reset_label":reset,"valid_until":u64::MAX}
        })).unwrap();
        let body = Rect::from_min_size(pos2(0., 0.), vec2(WIDTH - 2. * PADDING, HEIGHT));
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let p = ui.painter().clone();
            assert!(
                p.layout_no_wrap(reset.into(), text_medium(FONT_DETAIL), palette.muted)
                    .size()
                    .x
                    <= LABEL_COL
            );
            assert!(
                p.layout_no_wrap(
                    "Tokens · 123.3M this week · 42.8M today".into(),
                    text(FONT_BODY),
                    palette.text
                )
                .size()
                .x <= body.width() - LABEL_COL - 2. * SPACE_SM
            );
            paint(Some(&usage), palette, &p, body, 0.);
        });
        out.textures_delta.clear();
        let width = |color| {
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill == color => Some(r.rect.width()),
                    _ => None,
                })
                .sum::<f32>()
        };
        let bar = body.width() - LABEL_COL - SPACE_SM;
        assert!((width(palette.primary) - bar * 0.08625).abs() < 1.);
        assert!(
            (width(crate::color::with_alpha(palette.primary, GHOST_ALPHA)) - bar * 0.03375).abs()
                < 1.
        );
    }

    #[test]
    fn rank_models_across_both_apps() {
        let u:Usage=serde_json::from_value(serde_json::json!({
            "combined":{"today":0,"this_week":116,"complete":true},
            "codex":{"status":"ok","this_week":{"models":[{"model":"codex-auto-review","total":100},{"model":"a","total":7},{"model":"b","total":6}]}},
            "opencode":{"status":"ok","this_week":{"models":[{"model":"b","total":3}]}}
        })).unwrap();
        assert_eq!(u.models(), vec![("b", 9), ("a", 7)]);
        assert_eq!(height(Some(&u)), HEIGHT + 24.);
        assert_eq!(height(None), 0.);
    }

    #[test]
    fn compact_totals_and_partial_sources() {
        let mut u: Usage = serde_json::from_value(serde_json::json!({
            "combined":{"today":42800000,"this_week":123300000,"complete":true},
            "codex":{"status":"ok"},"opencode":{"status":"ok"}
        }))
        .unwrap();
        assert_eq!(u.totals(), "Tokens · 123.3M this week · 42.8M today");
        u.combined.complete = false;
        u.opencode.status = "missing".into();
        assert!(u.totals().starts_with("Partial"));
        u.codex.status = "unavailable".into();
        assert_eq!(height(Some(&u)), 0.);
        u.codex.status = "missing".into();
        assert_eq!(height(Some(&u)), 0.);
        u.opencode.status = "ok".into();
        assert_eq!(height(Some(&u)), HEIGHT);
        u.opencode.status = "partial".into();
        assert_eq!(height(Some(&u)), HEIGHT);
    }
}
