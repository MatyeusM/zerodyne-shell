//! Replacement keeps the sender's active ID. Explicit timeouts win,
//! including zero for persistence. Hover pauses the expiration timer.

use std::time::Instant;

use zerodyne_core::notifications::{NotificationData, NotificationEvent};

use super::ShellApp;

#[derive(Debug, Clone)]
pub struct StoredNotification {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    pub urgency: u8,
    pub expire_timeout_ms: i32,
    pub has_default: bool,
    /// Fraction of lifetime remaining (1.0 at birth).
    pub remaining: f64,
    pub born: Instant,
}

impl StoredNotification {
    fn lifetime_ms(&self) -> i64 {
        if self.expire_timeout_ms >= 0 {
            return i64::from(self.expire_timeout_ms);
        }
        match self.urgency {
            2 => 0, // critical: sticky, never expires
            0 => 5_000,
            _ => 8_000,
        }
    }
}

impl ShellApp {
    pub(crate) fn logic_notifications(&mut self) {
        let now = Instant::now();
        let previous = self.last_logic_at;
        self.last_logic_at = now;
        let mut changed = false;

        while let Ok(event) = self.notif_rx.try_recv() {
            changed = true;
            match event {
                NotificationEvent::Notify(data) => self.store(data, now),
                NotificationEvent::Closed(id) => {
                    self.notifications.retain(|n| n.id != id);
                }
            }
        }

        let mut expired: Vec<u32> = Vec::new();
        for notif in &mut self.notifications {
            let lifetime = notif.lifetime_ms();
            if lifetime > 0 && self.notif_hovered != Some(notif.id) {
                let dt = now.duration_since(previous.max(notif.born));
                notif.remaining -= dt.as_secs_f64() / (lifetime as f64 / 1000.0);
                if notif.remaining <= 0.0 {
                    expired.push(notif.id);
                }
            }
        }
        for id in expired {
            self.notifications.retain(|n| n.id != id);
            if let Some(handle) = &self.notif_handle {
                handle.close(id, 1); // expired
            }
            changed = true;
        }
        if changed {
            self.generation += 1;
        }
    }

    fn store(&mut self, data: NotificationData, now: Instant) {
        self.notifications.retain(|n| n.id != data.id);
        let has_default = data.has_default_action();
        self.notifications.push(StoredNotification {
            id: data.id,
            app: data.app_name,
            summary: data.summary,
            body: strip_markup(&data.body),
            urgency: data.urgency,
            expire_timeout_ms: data.expire_timeout_ms,
            has_default,
            remaining: 1.0,
            born: now,
        });
    }

    /// Dismiss (or default-activate then dismiss) a toast by click.
    pub(crate) fn activate_notification(&mut self, id: u32) {
        let Some(handle) = &self.notif_handle else {
            self.notifications.retain(|n| n.id != id);
            return;
        };
        let has_default = self
            .notifications
            .iter()
            .find(|n| n.id == id)
            .is_some_and(|n| n.has_default);
        if has_default {
            handle.invoke_action(id, "default");
        }
        handle.close(id, 2); // dismissed by user
        self.notifications.retain(|n| n.id != id);
        self.generation += 1;
    }
}

/// Strip simple markup (`<b>`, `<a href=…>`, …) to plain text and
/// unescape the standard entities. QML rendered `StyledText`
/// markup; egui paints plain text, so tags are dropped (inner text
/// kept) — a noted deviation, revisit if rich bodies matter.
pub fn strip_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '<' => {
                // Skip to closing '>' (tags never nest quotes here
                // beyond attributes without '>' inside them).
                for skipped in chars.by_ref() {
                    if skipped == '>' {
                        break;
                    }
                }
            }
            '&' => {
                let mut entity = String::new();
                let mut closed = false;
                for next in chars.by_ref() {
                    if next == ';' {
                        closed = true;
                        break;
                    }
                    entity.push(next);
                    if entity.len() > 10 {
                        break;
                    }
                }
                if closed {
                    match entity.as_str() {
                        "amp" => out.push('&'),
                        "lt" => out.push('<'),
                        "gt" => out.push('>'),
                        "quot" => out.push('"'),
                        "apos" => out.push('\''),
                        _ => {
                            if let Some(code) = entity
                                .strip_prefix('#')
                                .and_then(|digits| digits.parse::<u32>().ok())
                                && let Some(ch) = char::from_u32(code)
                            {
                                out.push(ch);
                            } else {
                                out.push('&');
                                out.push_str(&entity);
                                out.push(';');
                            }
                        }
                    }
                } else {
                    out.push('&');
                    out.push_str(&entity);
                }
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_tags_and_entities() {
        assert_eq!(
            strip_markup("<b>Hello</b> &amp; <i>world</i>"),
            "Hello & world"
        );
        assert_eq!(strip_markup("<a href=\"https://x\">link</a>!"), "link!");
        assert_eq!(strip_markup("a &lt; b &#65;"), "a < b A");
        assert_eq!(strip_markup("plain &simple"), "plain &simple");
    }

    #[test]
    fn sender_timeouts_override_urgency_defaults() {
        let mk = |urgency: u8, expire: i32| StoredNotification {
            id: 1,
            app: String::new(),
            summary: String::new(),
            body: String::new(),
            urgency,
            expire_timeout_ms: expire,
            has_default: false,
            remaining: 1.0,
            born: Instant::now(),
        };
        assert_eq!(mk(0, -1).lifetime_ms(), 5000);
        assert_eq!(mk(1, -1).lifetime_ms(), 8000);
        assert_eq!(mk(2, -1).lifetime_ms(), 0);
        assert_eq!(mk(2, 5000).lifetime_ms(), 5000);
        assert_eq!(mk(1, 0).lifetime_ms(), 0);
        assert_eq!(mk(0, 0).lifetime_ms(), 0);
        assert_eq!(mk(1, 60_000).lifetime_ms(), 60_000);
        assert_eq!(mk(1, 3000).lifetime_ms(), 3000);
    }
}
