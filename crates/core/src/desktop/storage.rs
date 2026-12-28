use super::*;

fn cache_dir() -> PathBuf {
    if let Ok(home) = std::env::var("XDG_CACHE_HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home).join("zerodyne");
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".cache").join("zerodyne")
}

fn freq_path() -> PathBuf {
    cache_dir().join("launcher.json")
}

fn legacy_freq_path() -> PathBuf {
    // The QML shell hard-coded $HOME/.cache (it ignored
    // XDG_CACHE_HOME), so the legacy fallback must not consult it.
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home)
        .join(".cache")
        .join("zerodyne")
        .join("launcher.json")
}

/// Resolve a themed icon name (`Icon=firefox`) to a file: hicolor
/// theme (scalable first, then descending sizes) under the XDG data
/// dirs, then `pixmaps/`. Absolute/relative paths with a `/` are
/// used as-is when they exist. Returns the first hit.
pub fn resolve_icon(name: &str) -> Option<PathBuf> {
    let mut roots = data_dirs();
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        roots.push(PathBuf::from(&home).join(".icons"));
        roots.push(PathBuf::from(home).join(".local/share"));
    }
    resolve_icon_in(name, &roots)
}

pub(super) fn resolve_icon_in(name: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    if name.contains('/') {
        let path = PathBuf::from(name);
        if path.is_file() {
            return Some(path);
        }
        // Fall through: maybe just a file name with directories.
    }
    let file_name = Path::new(name).file_name()?.to_str()?;
    let stem = file_name
        .strip_suffix(".png")
        .or_else(|| file_name.strip_suffix(".svg"))
        .unwrap_or(file_name);
    const SIZES: [&str; 9] = [
        "scalable", "512x512", "256x256", "128x128", "64x64", "48x48", "32x32", "24x24", "16x16",
    ];
    for root in roots {
        let hicolor = root.join("icons").join("hicolor");
        for size in SIZES {
            for ext in ["png", "svg"] {
                let candidate = hicolor
                    .join(size)
                    .join("apps")
                    .join(format!("{stem}.{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        for ext in ["png", "svg", "xpm"] {
            let candidate = root.join("pixmaps").join(format!("{stem}.{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Load launch frequencies: new path first, legacy QML-shell path as
/// fallback so history survives the switch. Only finite positive
/// numbers count, floored to integers.
pub fn load_freq() -> BTreeMap<String, i64> {
    for path in [freq_path(), legacy_freq_path()] {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let Some(object) = value.as_object() else {
            continue;
        };
        let mut freq = BTreeMap::new();
        for (id, count) in object {
            if let Some(n) = count.as_f64()
                && n.is_finite()
                && n > 0.0
            {
                freq.insert(id.clone(), n.floor() as i64);
            }
        }
        return freq;
    }
    BTreeMap::new()
}

/// Persist frequencies atomically (`launcher.json` + trailing newline,
/// matching the QML writer). Callers debounce (500ms in QML).
pub fn save_freq(freq: &BTreeMap<String, i64>) -> io::Result<()> {
    let dir = cache_dir();
    std::fs::create_dir_all(&dir)?;
    let json = serde_json::to_string(freq).unwrap_or_else(|_| "{}".to_string());
    let tmp = dir.join("launcher.json.tmp");
    std::fs::write(&tmp, format!("{json}\n"))?;
    std::fs::rename(&tmp, freq_path())
}
