use super::*;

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
