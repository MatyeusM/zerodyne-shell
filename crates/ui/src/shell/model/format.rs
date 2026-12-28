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
