//! View models: serde mirrors of the core monitor payloads (the same
//! JSON shapes the QML panels consumed), plus small presentation
//! helpers. Parsing is total: a malformed/absent payload yields
//! `None`, which the views treat exactly like the QML `null` states.

use serde::Deserialize;
use serde_json::Value;

pub fn parse<T: for<'de> Deserialize<'de>>(value: &Value) -> Option<T> {
    serde_json::from_value(value.clone()).ok()
}

/// QML `Zerodyne.errorText`: daemon errors print `<op>: <detail>`;
/// panels show only the detail.
pub fn error_text(error: &str) -> String {
    let msg = error.trim();
    if msg.is_empty() {
        return "command failed".to_string();
    }
    match msg.find(": ") {
        Some(index) => msg[index + 2..].trim().to_string(),
        None => msg.to_string(),
    }
}

// -- audio (`status audio`) -------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SinkInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, rename = "class")]
    pub class: String,
    #[serde(default)]
    pub bluetooth: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SinkEntry {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, rename = "class")]
    pub class: String,
    #[serde(default)]
    pub bluetooth: bool,
    #[serde(default)]
    pub index: i32,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub volume_pct: i32,
    #[serde(default)]
    pub muted: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, rename = "class")]
    pub class: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceEntry {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, rename = "class")]
    pub class: String,
    #[serde(default)]
    pub index: i32,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AudioView {
    #[serde(default)]
    pub volume_pct: i32,
    #[serde(default)]
    pub muted: bool,
    /// Absent when disconnected (the QML "connected" sentinel).
    #[serde(default)]
    pub volume_sink: Option<String>,
    #[serde(default)]
    pub sink: SinkInfo,
    #[serde(default)]
    pub sinks: Vec<SinkEntry>,
    #[serde(default)]
    pub source: SourceInfo,
    #[serde(default)]
    pub sources: Vec<SourceEntry>,
    #[serde(default)]
    pub input_volume_pct: i32,
    #[serde(default)]
    pub input_muted: bool,
}

impl AudioView {
    pub fn connected(&self) -> bool {
        self.volume_sink.is_some()
    }
    pub fn out_muted(&self) -> bool {
        !self.connected() || self.muted
    }
    /// QML quirk: input reads muted unless explicitly reported false
    /// (and whenever disconnected).
    pub fn input_muted_qml(&self) -> bool {
        !self.connected() || self.input_muted
    }
    pub fn source_present(&self) -> bool {
        !self.source.name.is_empty()
    }
}

// -- network (`status network`, `status wifi`) ------------------------

#[derive(Debug, Clone, Default, Deserialize)]
pub struct LinkView {
    #[serde(default, rename = "type")]
    pub link_type: String,
    #[serde(default)]
    pub ssid: Option<String>,
    #[serde(default)]
    pub signal_pct: Option<i32>,
    #[serde(default)]
    pub freq_mhz: Option<i32>,
    #[serde(default)]
    pub speed_mb: Option<i32>,
    #[serde(default)]
    pub iface: String,
    #[serde(default)]
    pub ip: Option<String>,
    #[serde(default)]
    pub gateway: Option<String>,
    #[serde(default)]
    pub internet_ping_avg_ms: Option<f64>,
    #[serde(default)]
    pub router_ping_avg_ms: Option<f64>,
    #[serde(default)]
    pub internet_loss_pct: i32,
    #[serde(default)]
    pub download_bps: f64,
    #[serde(default)]
    pub upload_bps: f64,
    #[serde(default)]
    pub rx_bytes: u64,
    #[serde(default)]
    pub tx_bytes: u64,
}

impl LinkView {
    pub fn title(&self) -> String {
        match self.link_type.as_str() {
            "ethernet" => "Ethernet".to_string(),
            "wifi" => self.ssid.clone().unwrap_or_else(|| "Wi-Fi".to_string()),
            _ => "Disconnected".to_string(),
        }
    }

    pub fn subtitle(&self) -> String {
        match self.link_type.as_str() {
            "ethernet" => {
                let mut parts: Vec<String> = Vec::new();
                if !self.iface.is_empty() {
                    parts.push(self.iface.clone());
                }
                if let Some(ip) = &self.ip {
                    parts.push(ip.clone());
                }
                if let Some(speed) = self.speed_mb {
                    parts.push(format!("{speed} Mb/s"));
                }
                parts.join(" · ")
            }
            "wifi" => {
                let mut parts: Vec<String> = Vec::new();
                if let Some(pct) = self.signal_pct {
                    parts.push(format!("{pct}%"));
                }
                if let Some(freq) = self.freq_mhz {
                    let ghz_tenths = (freq as f64 / 100.0).round() as i64;
                    let whole = ghz_tenths / 10;
                    let frac = ghz_tenths % 10;
                    parts.push(format!("{whole}.{frac} GHz"));
                }
                if !self.iface.is_empty() {
                    parts.push(self.iface.clone());
                }
                parts.join(" · ")
            }
            _ => "no route".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WifiNetwork {
    #[serde(default)]
    pub ssid: String,
    #[serde(default)]
    pub bssid: String,
    #[serde(default)]
    pub signal: i32,
    #[serde(default)]
    pub security: String,
    #[serde(default)]
    pub in_use: bool,
    #[serde(default)]
    pub known: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WifiScanView {
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub networks: Vec<WifiNetwork>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BandView {
    #[serde(default)]
    pub band: String,
    #[serde(default)]
    pub available: Vec<String>,
    #[serde(default)]
    pub selected: String,
}

// -- performance (`status performance`, `status gpu`) -----------------

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PerformanceView {
    #[serde(default)]
    pub cpu_percent: f64,
    #[serde(default)]
    pub cpu_name: String,
    #[serde(default)]
    pub cpu_cores: i32,
    #[serde(default)]
    pub cpu_temp_c: Option<f64>,
    #[serde(default)]
    pub mem_percent: f64,
    #[serde(default)]
    pub mem_total_kb: u64,
    #[serde(default)]
    pub mem_avail_kb: u64,
    #[serde(default)]
    pub swap_total_kb: u64,
    #[serde(default)]
    pub swap_free_kb: u64,
}

impl PerformanceView {
    pub fn connected(&self) -> bool {
        self.mem_total_kb > 0
    }
    pub fn mem_bar_pct(&self) -> f64 {
        let total = (self.mem_total_kb + self.swap_total_kb) as f64;
        if total <= 0.0 {
            return 0.0;
        }
        let used = (self.mem_total_kb - self.mem_avail_kb
            + self.swap_total_kb.saturating_sub(self.swap_free_kb)) as f64;
        used / total * 100.0
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct GpuView {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub util_pct: f64,
    #[serde(default)]
    pub temp_c: f64,
    #[serde(default)]
    pub power_w: f64,
    #[serde(default)]
    pub vram_pct: f64,
    #[serde(default)]
    pub vram_used_mb: f64,
    #[serde(default)]
    pub vram_total_mb: f64,
}

impl GpuView {
    pub fn connected(&self) -> bool {
        self.vram_total_mb > 0.0
    }
}

// -- wifi QR (`exec wifi-qr` data) ------------------------------------
// Contains the Wi-Fi PSK: deliberately no Debug derive, never logged.

#[derive(Clone, Default, Deserialize)]
pub struct QrView {
    #[serde(default)]
    pub iface: String,
    #[serde(default)]
    pub ssid: String,
    #[serde(default)]
    pub security: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub size: usize,
    #[serde(default)]
    pub rows: Vec<String>,
}

// -- formatting helpers (NetworkPanel/LinkStats QML arithmetic) ------

pub fn format_ms(value: Option<f64>) -> String {
    match value {
        Some(v) => format!("{} ms", round1(v)),
        None => "--".to_string(),
    }
}

/// QML `round(v*10)/10` display: one decimal, trailing `.0` dropped
/// by JS number printing.
pub fn round1(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if r.fract() == 0.0 {
        format!("{}", r as i64)
    } else {
        format!("{r:.1}")
    }
}

pub fn round0(v: f64) -> String {
    format!("{}", v.round() as i64)
}

pub fn format_rate(bps: f64) -> String {
    let b = bps.round();
    if b >= 1_000_000.0 {
        format!("{} Mb/s", round1(b / 1_000_000.0))
    } else if b >= 1000.0 {
        format!("{} Kb/s", round1(b / 1000.0))
    } else {
        format!("{} b/s", b as i64)
    }
}

pub fn format_bytes(bytes: u64) -> String {
    let b = bytes as f64;
    const GIB: f64 = 1_073_741_824.0;
    const MIB: f64 = 1_048_576.0;
    if b >= GIB {
        format!("{} GB", round1(b / GIB))
    } else if b >= MIB {
        format!("{} MB", round1(b / MIB))
    } else if b >= 1024.0 {
        format!("{} KB", round1(b / 1024.0))
    } else {
        format!("{} B", bytes)
    }
}

/// One decimal place, always (`toFixed(1)` in QML).
pub fn fixed1(v: f64) -> String {
    format!("{v:.1}")
}

/// `<used> / <total> GB` with one decimal, as in PerformancePanel.
pub fn gb_text(used_mb: f64, total_mb: f64) -> String {
    format!(
        "{} / {} GB",
        fixed1(used_mb / 1024.0),
        fixed1(total_mb / 1024.0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_text_strips_op_prefix() {
        assert_eq!(
            error_text("wifi-connect: Secrets were required"),
            "Secrets were required"
        );
        assert_eq!(error_text(""), "command failed");
        assert_eq!(error_text("plain"), "plain");
    }

    #[test]
    fn formats_match_qml() {
        assert_eq!(format_ms(Some(26.44)), "26.4 ms");
        assert_eq!(format_ms(None), "--");
        assert_eq!(format_rate(1_500_000.0), "1.5 Mb/s");
        assert_eq!(format_rate(500.0), "500 b/s");
        assert_eq!(format_bytes(1024), "1 KB");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(gb_text(2048.0, 8192.0), "2.0 / 8.0 GB");
    }

    #[test]
    fn link_subtitles() {
        let wifi = LinkView {
            link_type: "wifi".into(),
            ssid: Some("Home".into()),
            signal_pct: Some(80),
            freq_mhz: Some(5220),
            iface: "wlan0".into(),
            ..LinkView::default()
        };
        assert_eq!(wifi.title(), "Home");
        assert_eq!(wifi.subtitle(), "80% · 5.2 GHz · wlan0");
        let eth = LinkView {
            link_type: "ethernet".into(),
            iface: "enp1".into(),
            ip: Some("192.168.1.2".into()),
            speed_mb: Some(1000),
            ..LinkView::default()
        };
        assert_eq!(eth.subtitle(), "enp1 · 192.168.1.2 · 1000 Mb/s");
    }
}
