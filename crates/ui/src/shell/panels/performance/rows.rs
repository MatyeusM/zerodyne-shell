use super::*;

pub(super) fn paint_cpu_row(
    app: &ShellApp,
    painter: &Painter,
    x: f32,
    y: f32,
    bar_x: f32,
    bar_w: f32,
    perf: &PerformanceView,
) {
    let palette = app.tokens.palette;
    let title = if perf.cpu_name.is_empty() {
        "CPU".to_string()
    } else {
        perf.cpu_name.clone()
    };
    let subtitle = if !perf.connected() {
        "--".to_string()
    } else {
        let mut parts: Vec<String> = Vec::new();
        if let Some(temp) = perf.cpu_temp_c {
            parts.push(format!("{}°C", temp.round() as i64));
        }
        if perf.cpu_cores > 0 {
            parts.push(format!("{} C", perf.cpu_cores));
        }
        if parts.is_empty() {
            "--".to_string()
        } else {
            parts.join(" · ")
        }
    };
    row_labels(painter, x, y, &title, &subtitle, palette);
    let pct = perf.cpu_percent;
    let overlay = if perf.connected() {
        format!("{}%", pct.round() as i64)
    } else {
        "--".to_string()
    };
    paint_bar(
        painter,
        Rect::from_min_size(pos2(bar_x, y), vec2(bar_w, ROW_H)),
        &[(pct / 100.0, severity_color(pct, palette))],
        &overlay,
        pct,
        palette,
    );
}

pub(super) fn paint_ram_row(
    app: &ShellApp,
    painter: &Painter,
    x: f32,
    y: f32,
    bar_x: f32,
    bar_w: f32,
    perf: &PerformanceView,
) {
    let palette = app.tokens.palette;
    let kb_to_gb = |kb: u64| model::fixed1(kb as f64 / 1_048_576.0);
    let subtitle = if !perf.connected() {
        "--".to_string()
    } else if perf.swap_total_kb > 0 {
        format!(
            "Swap {} GB · {} GB",
            kb_to_gb(perf.swap_total_kb),
            kb_to_gb(perf.mem_total_kb)
        )
    } else {
        format!("{} GB", kb_to_gb(perf.mem_total_kb))
    };
    row_labels(painter, x, y, "RAM", &subtitle, palette);

    let total = (perf.mem_total_kb + perf.swap_total_kb) as f64;
    let used_ram = perf.mem_total_kb.saturating_sub(perf.mem_avail_kb) as f64;
    let used_swap = perf.swap_total_kb.saturating_sub(perf.swap_free_kb) as f64;
    let solid = if total > 0.0 {
        (used_ram + used_swap) / total
    } else {
        0.0
    };
    let ghost = if total > 0.0 {
        perf.swap_free_kb as f64 / total
    } else {
        0.0
    };
    let sev = severity_color(perf.mem_percent, palette);
    let ghost_color = crate::color::with_alpha(sev, super::GHOST_ALPHA);
    let overlay = if perf.connected() {
        format!(
            "{} / {} GB",
            kb_to_gb((used_ram + used_swap) as u64),
            kb_to_gb(perf.mem_total_kb + perf.swap_total_kb)
        )
    } else {
        "--".to_string()
    };
    paint_bar(
        painter,
        Rect::from_min_size(pos2(bar_x, y), vec2(bar_w, ROW_H)),
        &[(solid, sev), (ghost, ghost_color)],
        &overlay,
        perf.mem_percent,
        palette,
    );
}

pub(super) fn paint_gpu_row(
    app: &ShellApp,
    painter: &Painter,
    x: f32,
    y: f32,
    bar_x: f32,
    bar_w: f32,
    gpu: &GpuView,
) {
    let palette = app.tokens.palette;
    let title = if gpu.name.is_empty() {
        "GPU".to_string()
    } else {
        gpu.name.clone()
    };
    let subtitle = if !gpu.connected() {
        "--".to_string()
    } else {
        format!(
            "{}% · {}°C · {}W",
            gpu.util_pct.round() as i64,
            gpu.temp_c.round() as i64,
            gpu.power_w.round() as i64
        )
    };
    row_labels(painter, x, y, &title, &subtitle, palette);
    let overlay = if gpu.connected() {
        model::gb_text(gpu.vram_used_mb, gpu.vram_total_mb)
    } else {
        "--".to_string()
    };
    paint_bar(
        painter,
        Rect::from_min_size(pos2(bar_x, y), vec2(bar_w, ROW_H)),
        &[(gpu.vram_pct / 100.0, severity_color(gpu.vram_pct, palette))],
        &overlay,
        gpu.vram_pct,
        palette,
    );
}
