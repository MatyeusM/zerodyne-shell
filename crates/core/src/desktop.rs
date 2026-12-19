//! `.desktop` entry discovery for the application launcher, plus the
//! launcher's search scoring and launch-frequency persistence.
//!
//! The scoring/sorting rules replicate the QML launcher model
//! (`modules/launcher/Launcher.qml`) exactly so muscle memory and
//! frequency history carry over:
//!
//! * `combinedText = [name, genericName, ...keywords, comment]` joined
//!   (name first, so it naturally outranks).
//! * `matchScore`: substring at 0 -> `1000 - len`; substring later ->
//!   `500 - head`; else greedy subsequence `200 - firstHit - gaps`
//!   (clamped >= 0); any missed char -> -1; empty query -> 1.
//! * Sort: typed by (score desc, frequency desc, name asc); empty query
//!   by (frequency desc, name asc). Results capped at 10.
//! * Frequency map `id -> count` persisted as JSON; every launch
//!   increments before executing. The old shell kept it at
//!   `~/.cache/zerodyne/launcher.json`; we read that path as a fallback
//!   and write `~/.cache/zerodyne/launcher.json`.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq)]
pub struct DesktopEntry {
    pub id: String,
    pub name: String,
    pub generic_name: String,
    pub keywords: Vec<String>,
    pub comment: String,
    pub icon: String,
    pub exec: String,
    pub terminal: bool,
    pub no_display: bool,
    pub desktop_path: PathBuf,
}

impl DesktopEntry {
    /// Lowercased haystack for matching (name first by construction).
    pub fn combined_text(&self) -> String {
        let mut parts: Vec<&str> = vec![&self.name, &self.generic_name];
        parts.extend(self.keywords.iter().map(|k| k.as_str()));
        parts.push(&self.comment);
        parts.join(" ").to_lowercase()
    }
}

/// Score `query` (already lowercased) against `text` (lowercased).
/// -1 = no match. Mirrors `Launcher.qml:matchScore`.
pub fn match_score(text: &str, query: &str) -> i32 {
    if query.is_empty() {
        return 1;
    }
    if let Some(head) = text.find(query) {
        if head == 0 {
            return 1000 - text.len() as i32;
        }
        return 500 - head as i32;
    }
    // Greedy subsequence: first hit per query char, scanning forward.
    let mut first_hit: Option<usize> = None;
    let mut gaps: i32 = 0;
    let mut pos = 0usize;
    let text_chars: Vec<char> = text.chars().collect();
    for qc in query.chars() {
        let start = pos;
        let mut found: Option<usize> = None;
        while pos < text_chars.len() {
            if text_chars[pos] == qc {
                found = Some(pos);
                pos += 1;
                break;
            }
            pos += 1;
        }
        let Some(at) = found else {
            return -1;
        };
        if first_hit.is_none() {
            first_hit = Some(at);
        }
        gaps += (at - start) as i32;
    }
    let score = 200 - first_hit.unwrap_or(0) as i32 - gaps;
    score.max(0)
}

fn data_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(home) = std::env::var("XDG_DATA_HOME")
        && !home.is_empty()
    {
        dirs.push(PathBuf::from(home));
    } else if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        dirs.push(PathBuf::from(home).join(".local/share"));
    }
    let xdg_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    if xdg_dirs.is_empty() {
        dirs.push(PathBuf::from("/usr/local/share"));
        dirs.push(PathBuf::from("/usr/share"));
    } else {
        for part in xdg_dirs.split(':') {
            if !part.is_empty() {
                dirs.push(PathBuf::from(part));
            }
        }
    }
    dirs
}

fn preferred_lang() -> Option<String> {
    for var in ["LANGUAGE", "LC_ALL", "LANG"] {
        if let Ok(value) = std::env::var(var)
            && !value.is_empty()
        {
            // LANGUAGE is a colon list; LC_ALL/LANG may carry `.UTF-8`.
            let first = value.split(':').next().unwrap_or("");
            let trimmed = first.split('.').next().unwrap_or(first);
            if !trimmed.is_empty() && trimmed != "C" && trimmed != "POSIX" {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn pick_localized<'a>(
    map: &'a std::collections::HashMap<String, String>,
    key: &str,
) -> Option<&'a str> {
    if let Some(lang) = preferred_lang() {
        if let Some(value) = map.get(&format!("{key}[{lang}]")) {
            return Some(value);
        }
        if let Some(part) = lang.split('_').next()
            && let Some(value) = map.get(&format!("{key}[{part}]"))
        {
            return Some(value);
        }
    }
    map.get(key).map(|s| s.as_str())
}

fn parse_desktop_file(path: &Path, id: String) -> Option<DesktopEntry> {
    let content = std::fs::read_to_string(path).ok()?;
    let mut map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut in_entry = false;
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            map.insert(key.trim().to_string(), value.trim().to_string());
        }
    }
    if map
        .get("Hidden")
        .is_some_and(|v| v.eq_ignore_ascii_case("true"))
    {
        return None;
    }
    if let Some(kind) = map.get("Type")
        && !kind.eq_ignore_ascii_case("Application")
    {
        return None;
    }
    let name = pick_localized(&map, "Name")?.trim().to_string();
    if name.is_empty() {
        return None;
    }
    let list = |key: &str| -> Vec<String> {
        pick_localized(&map, key)
            .map(|v| {
                v.split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    Some(DesktopEntry {
        id,
        name,
        generic_name: pick_localized(&map, "GenericName")
            .unwrap_or("")
            .trim()
            .to_string(),
        keywords: list("Keywords"),
        comment: pick_localized(&map, "Comment")
            .unwrap_or("")
            .trim()
            .to_string(),
        icon: map.get("Icon").cloned().unwrap_or_default(),
        exec: map.get("Exec").cloned().unwrap_or_default(),
        terminal: map
            .get("Terminal")
            .is_some_and(|v| v.eq_ignore_ascii_case("true")),
        no_display: map
            .get("NoDisplay")
            .is_some_and(|v| v.eq_ignore_ascii_case("true")),
        desktop_path: path.to_path_buf(),
    })
}

fn collect_from_dir(
    root: &Path,
    dir: &Path,
    seen: &mut HashSet<String>,
    out: &mut Vec<DesktopEntry>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_from_dir(root, &path, seen, out);
            continue;
        }
        if path.extension().is_none_or(|ext| ext != "desktop") {
            continue;
        }
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        // Freedesktop/Quickshell desktop ID: relative path with '/'
        // -> '-', without the ".desktop" suffix. Must match the
        // launcher frequency cache keys ("firefox", "dev.zed.Zed").
        let mut id = relative.display().to_string().replace('/', "-");
        if let Some(stripped) = id.strip_suffix(".desktop") {
            id = stripped.to_string();
        }
        if !seen.insert(id.clone()) {
            continue; // higher-precedence dir already claimed this id
        }
        if let Some(entry) = parse_desktop_file(&path, id) {
            out.push(entry);
        }
    }
}

/// All applications from the XDG data dirs in precedence order
/// (data home first; first definition of an id wins, `Hidden=`
/// masks lower-precedence definitions).
pub fn applications() -> Vec<DesktopEntry> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for base in data_dirs() {
        let apps = base.join("applications");
        if apps.is_dir() {
            collect_from_dir(&apps, &apps, &mut seen, &mut out);
        }
    }
    out
}

/// Search model over a fixed entry list with launch frequencies.
#[derive(Debug, Clone, Default)]
pub struct LauncherIndex {
    entries: Vec<DesktopEntry>,
    freq: BTreeMap<String, i64>,
}

impl LauncherIndex {
    pub const MAX_RESULTS: usize = 10;

    pub fn new(entries: Vec<DesktopEntry>, freq: BTreeMap<String, i64>) -> Self {
        Self { entries, freq }
    }

    pub fn record_launch(&mut self, id: &str) {
        *self.freq.entry(id.to_string()).or_insert(0) += 1;
    }

    pub fn freq(&self) -> &BTreeMap<String, i64> {
        &self.freq
    }

    /// Visible matches for `query`, best first, capped at MAX_RESULTS.
    pub fn results(&self, query: &str) -> Vec<DesktopEntry> {
        let query_lower = query.to_lowercase();
        let mut scored: Vec<(i32, DesktopEntry)> = Vec::new();
        for entry in &self.entries {
            if entry.no_display {
                continue;
            }
            let score = match_score(&entry.combined_text(), &query_lower);
            if score >= 0 {
                scored.push((score, entry.clone()));
            }
        }
        let freq = &self.freq;
        let by_name =
            |a: &DesktopEntry, b: &DesktopEntry| a.name.to_lowercase().cmp(&b.name.to_lowercase());
        if query_lower.is_empty() {
            scored.sort_by(|(_, a), (_, b)| {
                freq.get(&b.id)
                    .copied()
                    .unwrap_or(0)
                    .cmp(&freq.get(&a.id).copied().unwrap_or(0))
                    .then_with(|| by_name(a, b))
            });
        } else {
            scored.sort_by(|(sa, a), (sb, b)| {
                sb.cmp(sa)
                    .then_with(|| {
                        freq.get(&b.id)
                            .copied()
                            .unwrap_or(0)
                            .cmp(&freq.get(&a.id).copied().unwrap_or(0))
                    })
                    .then_with(|| by_name(a, b))
            });
        }
        scored.truncate(Self::MAX_RESULTS);
        scored.into_iter().map(|(_, entry)| entry).collect()
    }
}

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

fn resolve_icon_in(name: &str, roots: &[PathBuf]) -> Option<PathBuf> {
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

/// Split an `Exec=` value honouring desktop-entry quoting: double
/// quotes group, backslash escapes the next character.
pub fn split_exec(exec: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut chars = exec.chars();
    let mut has_current = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                has_current = true;
            }
            '\\' if quoted => {
                if let Some(next) = chars.next() {
                    // Inside quotes only \" \\ \` \$ are real escapes;
                    // any other escaped char keeps its backslash.
                    if matches!(next, '"' | '\\' | '`' | '$') {
                        current.push(next);
                    } else {
                        current.push('\\');
                        current.push(next);
                    }
                    has_current = true;
                }
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                    has_current = true;
                }
            }
            c if c.is_whitespace() && !quoted => {
                if has_current {
                    tokens.push(std::mem::take(&mut current));
                    has_current = false;
                }
            }
            c => {
                current.push(c);
                has_current = true;
            }
        }
    }
    if has_current {
        tokens.push(current);
    }
    tokens
}

/// Expand field codes (`%f %F %u %U` drop — launcher passes no files;
/// `%i` icon args; `%c` name; `%k` desktop path; `%%` literal `%`).
pub fn expand_exec(entry: &DesktopEntry) -> Vec<String> {
    let mut argv: Vec<String> = Vec::new();
    for token in split_exec(&entry.exec) {
        if token == "%i" {
            if !entry.icon.is_empty() {
                argv.push("--icon".to_string());
                argv.push(entry.icon.clone());
            }
            continue;
        }
        if token == "%f" || token == "%F" || token == "%u" || token == "%U" {
            continue;
        }
        let expanded = token
            .replace("%%", "\u{1}")
            .replace("%f", "")
            .replace("%F", "")
            .replace("%u", "")
            .replace("%U", "")
            .replace("%c", &entry.name)
            .replace("%k", &entry.desktop_path.display().to_string())
            .replace('%', "")
            .replace('\u{1}', "%");
        if !expanded.is_empty() {
            argv.push(expanded);
        }
    }
    argv
}

fn shell_join(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| {
            if arg.is_empty() {
                "''".to_string()
            } else if arg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_=.,:/@+".contains(c))
            {
                arg.clone()
            } else {
                format!("'{}'", arg.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn terminal_wrap(argv: Vec<String>) -> Vec<String> {
    let term_setting = std::env::var("TERMINAL").unwrap_or_default();
    let mut term: Vec<String> = if term_setting.trim().is_empty() {
        ["ghostty", "foot", "alacritty", "kitty", "wezterm", "xterm"]
            .iter()
            .find(|name| crate::caps::available(name))
            .map(|name| vec![name.to_string()])
            .unwrap_or_else(|| vec!["xterm".to_string()])
    } else {
        term_setting
            .split_whitespace()
            .map(str::to_string)
            .collect()
    };
    if term.first().is_some_and(|t| t == "alacritty") {
        term.push("-e".to_string());
    }
    term.push("sh".to_string());
    term.push("-c".to_string());
    term.push(shell_join(&argv));
    term
}

/// Launch `entry` detached (own session, stdio to /dev/null, like the
/// QML `DesktopEntry.execute()` fire-and-forget semantics).
pub fn launch(entry: &DesktopEntry) -> io::Result<()> {
    let expanded = expand_exec(entry);
    if expanded.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "desktop entry has no Exec",
        ));
    }
    let argv: Vec<String> = if entry.terminal {
        terminal_wrap(expanded)
    } else {
        expanded
    };
    let (program, args) = argv.split_first().expect("non-empty argv");
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Detach into a new session so the app outlives the launcher.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_prefix_beats_substring_beats_subsequence() {
        assert_eq!(match_score("firefox browser", ""), 1);
        let prefix = match_score("firefox", "fire");
        let substring = match_score("the firefox", "fire");
        assert!(prefix > substring && substring > 0);
        assert!(match_score("firefox", "ffx") >= 0);
        assert_eq!(match_score("firefox", "zzz"), -1);
    }

    #[test]
    fn split_exec_honours_quotes() {
        assert_eq!(
            split_exec(r#"app --flag "two words" plain"#),
            ["app", "--flag", "two words", "plain"]
        );
        assert_eq!(split_exec(r#"app "a\"b""#), ["app", "a\"b"]);
    }

    #[test]
    fn expand_drops_file_codes_and_pct() {
        let entry = DesktopEntry {
            id: "x".into(),
            name: "My App".into(),
            generic_name: String::new(),
            keywords: Vec::new(),
            comment: String::new(),
            icon: "myicon".into(),
            exec: "run %i %c 100%% %f".into(),
            terminal: false,
            no_display: false,
            desktop_path: PathBuf::from("/x.desktop"),
        };
        assert_eq!(
            expand_exec(&entry),
            ["run", "--icon", "myicon", "My App", "100%"]
        );
    }

    #[test]
    fn collected_ids_strip_desktop_suffix() {
        let root = std::env::temp_dir().join(format!("zy-ids-{}", std::process::id()));
        let apps = root.join("applications");
        let sub = apps.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let entry =
            |name: &str| format!("[Desktop Entry]\nType=Application\nName={name}\nExec=run\n");
        std::fs::write(apps.join("dev.zed.Zed.desktop"), entry("Zed")).unwrap();
        std::fs::write(sub.join("bar.desktop"), entry("Bar")).unwrap();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        collect_from_dir(&apps, &apps, &mut seen, &mut out);
        let mut ids: Vec<&str> = out.iter().map(|e| e.id.as_str()).collect();
        ids.sort();
        // Cache keys in ~/.cache/zerodyne/launcher.json are these
        // suffix-stripped IDs ("firefox", "dev.zed.Zed", ...).
        assert_eq!(ids, ["dev.zed.Zed", "sub-bar"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_query_ranks_by_frequency() {
        let mk = |id: &str, name: &str| DesktopEntry {
            id: id.into(),
            name: name.into(),
            generic_name: String::new(),
            keywords: Vec::new(),
            comment: String::new(),
            icon: String::new(),
            exec: "run".into(),
            terminal: false,
            no_display: false,
            desktop_path: PathBuf::new(),
        };
        let mut freq = BTreeMap::new();
        freq.insert("b".to_string(), 5);
        let index = LauncherIndex::new(vec![mk("a", "Alpha"), mk("b", "Beta")], freq);
        let results = index.results("");
        assert_eq!(results[0].id, "b");
        assert_eq!(results.len(), 2);
        let typed = index.results("zzz-nomatch");
        assert!(typed.is_empty());
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;

    #[test]
    fn resolve_prefers_scalable_then_sizes() {
        let root = std::env::temp_dir().join(format!("z2-icons-{}", std::process::id()));
        let apps = root.join("icons/hicolor/48x48/apps");
        let scalable = root.join("icons/hicolor/scalable/apps");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(&scalable).unwrap();
        std::fs::write(apps.join("firefox.png"), b"x").unwrap();
        std::fs::write(scalable.join("firefox.svg"), b"x").unwrap();
        assert_eq!(
            resolve_icon_in("firefox", std::slice::from_ref(&root)),
            Some(scalable.join("firefox.svg"))
        );
        std::fs::remove_file(scalable.join("firefox.svg")).unwrap();
        assert_eq!(
            resolve_icon_in("firefox.png", std::slice::from_ref(&root)),
            Some(apps.join("firefox.png"))
        );
        assert_eq!(
            resolve_icon_in("nope-icon-xyz", std::slice::from_ref(&root)),
            None
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
