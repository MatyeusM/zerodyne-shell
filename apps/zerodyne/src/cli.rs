//! Command line, pacman-style via `action-flags`:
//!
//! ```text
//! zerodyne                     run the shell
//! zerodyne -A | --app-launcher toggle the application launcher
//! zerodyne -L | --lock         lock the session
//! zerodyne -P | --power-menu   toggle the power menu
//! zerodyne -W | --wallpaper    re-bake the wallpaper colour
//! zerodyne -Q | --quit         stop the running shell
//! ```
//!
//! Modifiers bundle behind the action letter (`-Rv`, `-f` =
//! `--force`: restart the shell if one is already running).
//! Control actions talk to the running shell over its IPC socket;
//! if no shell is running they start one detached first. There are
//! no status/exec bridge commands any more: the shell hosts the
//! core in-process, so nothing needs zerodyne-as-a-service.

use crate::client;
use crate::host;
use action_flags::Parser;

pub fn build_parser() -> Parser {
    let mut parser = Parser::new("zerodyne");
    parser
        .usage(
            "Usage: zerodyne [action] [flags...] [operands...]\n\
             \n\
             With no action, runs the shell.\n\
             \n\
             Actions (short letter always first, modifiers bundle behind it):\n\
             \x20 -R, --run            run the shell (default with no action)\n\
             \x20 -A, --app-launcher   toggle the application launcher\n\
             \x20 -L, --lock           lock the session\n\
             \x20 -P, --power-menu     toggle the power menu\n\
             \x20 -W, --wallpaper      re-bake wallpaper colour\n\
             \x20 -Q, --quit           stop the running shell\n\
             \n\
             Modifiers:\n\
             \x20 -f, --force          restart the shell if already running\n\
             \x20 -v, --verbose        verbose diagnostics\n\
             \x20 -h, --help           this text",
        )
        .action("run", 'R')
        .action("app-launcher", 'A')
        .action("lock", 'L')
        .action("power-menu", 'P')
        .action("wallpaper", 'W')
        .action("quit", 'Q')
        .modifier("force", 'f')
        .modifier("verbose", 'v');
    parser
}

pub fn main() -> i32 {
    let parser = build_parser();
    let parsed = match parser.parse_env() {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("zerodyne: {error}");
            eprintln!("{}", parser.usage_text());
            return 2;
        }
    };
    if parsed.help_requested() {
        println!("{}", parser.usage_text());
        return 0;
    }
    let verbose = parsed.flag("verbose");
    match parsed.action() {
        None | Some("run") => host::run(parsed.flag("force"), verbose),
        Some("quit") => match client::quit() {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("zerodyne: {error}");
                1
            }
        },
        Some(action) => {
            // app-launcher | lock | power-menu | wallpaper
            match client::ensure_shell_and_control(action, verbose) {
                Ok(message) => {
                    if !message.is_empty() {
                        println!("{message}");
                    }
                    0
                }
                Err(error) => {
                    eprintln!("zerodyne: {error}");
                    1
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_invocations_parse() {
        let parser = build_parser();
        let parsed = parser.parse(&["-Rv"]).unwrap();
        assert!(parsed.is_action("run") && parsed.flag("verbose"));

        let parsed = parser.parse(&["-A"]).unwrap();
        assert!(parsed.is_action("app-launcher"));

        let parsed = parser.parse(&["--force", "--lock"]).unwrap();
        assert!(parsed.is_action("lock") && parsed.flag("force"));

        // No more bridge commands: -S is not an action any more.
        assert!(parser.parse(&["-S"]).is_err());
    }
}
