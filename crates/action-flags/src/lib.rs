//! Pacman-style action flags.
//!
//! A command line has exactly one *action* and any number of *modifier*
//! flags bound to it:
//!
//! * Long names are all-lowercase: `--install`, `--force`, `--json`.
//! * The action's short form is a single uppercase letter after one dash:
//!   `-I`. It always comes first in a bundled short token.
//! * Modifiers shorten to the first letter of their long name and bundle
//!   behind the action letter, in any order: `-Ijf` is `-I` with `--json`
//!   and `--force`, exactly like `-Ifj`.
//! * Everything that is not a flag is an operand of the action:
//!   `myprogram --install pizza --force --json` installs `pizza`,
//!   forcefully, replying in JSON. `myprogram -Ijf pizza` means the same.
//!
//! Long flags may appear in any order relative to the action and its
//! operands. A modifier that takes a value accepts `--output file`,
//! `--output=file`, `-o file` (value in the next argv slot), and
//! `-Iofile` / `-Io=file` (value attached to the bundled token).
//! `--` stops flag parsing; everything after it is an operand. A lone
//! `-` is an operand.
//!
//! `--help` / `-h` are recognised even when not registered, reported via
//! [`Parsed::help_requested`]; registering your own `help` flag (long
//! name or short `h`) takes over that behaviour.
//!
//! Zero dependencies: this crate is meant to be shared by unrelated CLIs.

use std::fmt;

/// The short letter conventionally derived from an action name: its
/// first letter, uppercased (`install` -> `'I'`).
pub fn action_short(name: &str) -> Option<char> {
    name.chars().next().map(|c| c.to_ascii_uppercase())
}

/// The short letter conventionally derived from a modifier name: its
/// first letter, lowercased (`force` -> `'f'`).
pub fn modifier_short(name: &str) -> Option<char> {
    name.chars().next().map(|c| c.to_ascii_lowercase())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActionDef {
    name: String,
    short: char,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ModifierDef {
    name: String,
    short: char,
    takes_value: bool,
}

/// A parser definition: one program name, its actions and modifiers.
#[derive(Debug, Clone, Default)]
pub struct Parser {
    prog: String,
    usage: Option<String>,
    actions: Vec<ActionDef>,
    modifiers: Vec<ModifierDef>,
}

impl Parser {
    pub fn new(prog: impl Into<String>) -> Self {
        Parser {
            prog: prog.into(),
            ..Parser::default()
        }
    }

    /// Custom usage text printed by applications on error/help.
    pub fn usage(&mut self, text: impl Into<String>) -> &mut Self {
        self.usage = Some(text.into());
        self
    }

    /// Register an action with an explicit short letter (`'I'`).
    pub fn action(&mut self, name: &str, short: char) -> &mut Self {
        self.actions.push(ActionDef {
            name: name.to_string(),
            short,
        });
        self
    }

    /// Register an action deriving its short letter from the name.
    pub fn action_auto(&mut self, name: &str) -> &mut Self {
        let short = action_short(name).unwrap_or('?');
        self.action(name, short)
    }

    /// Register a boolean modifier with an explicit short (`'f'`).
    pub fn modifier(&mut self, name: &str, short: char) -> &mut Self {
        self.modifiers.push(ModifierDef {
            name: name.to_string(),
            short,
            takes_value: false,
        });
        self
    }

    /// Register a boolean modifier deriving its short from the name.
    pub fn modifier_auto(&mut self, name: &str) -> &mut Self {
        let short = modifier_short(name).unwrap_or('?');
        self.modifier(name, short)
    }

    /// Register a value-taking modifier with an explicit short (`'o'`).
    pub fn modifier_with_value(&mut self, name: &str, short: char) -> &mut Self {
        self.modifiers.push(ModifierDef {
            name: name.to_string(),
            short,
            takes_value: true,
        });
        self
    }

    /// Register a value-taking modifier deriving its short from the name.
    pub fn modifier_with_value_auto(&mut self, name: &str) -> &mut Self {
        let short = modifier_short(name).unwrap_or('?');
        self.modifier_with_value(name, short)
    }

    pub fn prog(&self) -> &str {
        &self.prog
    }

    /// The custom usage text, or one generated from the registrations.
    pub fn usage_text(&self) -> String {
        if let Some(text) = &self.usage {
            return text.clone();
        }
        let mut out = format!("Usage: {}", self.prog);
        for action in &self.actions {
            out.push_str(&format!(" [-{}|--{}]", action.short, action.name));
        }
        out.push_str(" [flags...] [operands...]");
        for action in &self.actions {
            out.push_str(&format!("\n  -{}, --{}", action.short, action.name));
        }
        for modifier in &self.modifiers {
            let value = if modifier.takes_value { " <value>" } else { "" };
            out.push_str(&format!(
                "  -{}, --{}{}",
                modifier.short, modifier.name, value
            ));
            out.push('\n');
        }
        out
    }

    fn validate(&self) -> Result<(), Error> {
        let check_name = |name: &str| -> Result<(), Error> {
            let mut chars = name.chars();
            let valid = matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
            if !valid {
                return Err(Error::Registration(format!(
                    "flag names must be non-empty, start with a lowercase letter, and contain only lowercase letters, digits, '-' or '_': {name:?}"
                )));
            }
            Ok(())
        };
        for action in &self.actions {
            check_name(&action.name)?;
            if !action.short.is_ascii_uppercase() {
                return Err(Error::Registration(format!(
                    "action --{} short must be a single uppercase letter, got {:?}",
                    action.name, action.short
                )));
            }
        }
        for modifier in &self.modifiers {
            check_name(&modifier.name)?;
            if !modifier.short.is_ascii_lowercase() {
                return Err(Error::Registration(format!(
                    "modifier --{} short must be a single lowercase letter, got {:?}",
                    modifier.name, modifier.short
                )));
            }
        }
        let mut names: Vec<&str> = Vec::new();
        for name in self
            .actions
            .iter()
            .map(|a| a.name.as_str())
            .chain(self.modifiers.iter().map(|m| m.name.as_str()))
        {
            if names.contains(&name) {
                return Err(Error::Registration(format!("duplicate flag --{name}")));
            }
            names.push(name);
        }
        let mut shorts: Vec<char> = Vec::new();
        for short in self
            .actions
            .iter()
            .map(|a| a.short)
            .chain(self.modifiers.iter().map(|m| m.short))
        {
            if shorts.contains(&short) {
                return Err(Error::Registration(format!(
                    "duplicate short flag -{short}"
                )));
            }
            shorts.push(short);
        }
        Ok(())
    }

    fn action_by_name(&self, name: &str) -> Option<&ActionDef> {
        self.actions.iter().find(|a| a.name == name)
    }

    fn action_by_short(&self, short: char) -> Option<&ActionDef> {
        self.actions.iter().find(|a| a.short == short)
    }

    fn modifier_by_name(&self, name: &str) -> Option<&ModifierDef> {
        self.modifiers.iter().find(|m| m.name == name)
    }

    fn modifier_by_short(&self, short: char) -> Option<&ModifierDef> {
        self.modifiers.iter().find(|m| m.short == short)
    }

    /// Whether `--help`/`-h` should be treated as the implicit help flag.
    fn implicit_help(&self) -> bool {
        self.action_by_name("help").is_none()
            && self.modifier_by_name("help").is_none()
            && self.modifier_by_short('h').is_none()
    }

    /// Parse `args` (excluding argv[0]) against the registrations.
    pub fn parse<S: AsRef<str>>(&self, args: &[S]) -> Result<Parsed, Error> {
        self.validate()?;
        let args: Vec<String> = args.iter().map(|a| a.as_ref().to_string()).collect();
        let mut parsed = Parsed {
            action: None,
            present: Vec::new(),
            operands: Vec::new(),
        };
        let mut flags_done = false;
        let mut i = 0;
        while i < args.len() {
            let arg = args[i].clone();
            i += 1;
            if flags_done || arg == "-" || !arg.starts_with('-') {
                parsed.operands.push(arg);
                continue;
            }
            if arg == "--" {
                flags_done = true;
                continue;
            }
            if let Some(long) = arg.strip_prefix("--") {
                self.parse_long(long, &args, &mut i, &mut parsed)?;
            } else {
                self.parse_short(&arg[1..], &args, &mut i, &mut parsed)?;
            }
        }
        Ok(parsed)
    }

    /// Parse the process arguments (skipping argv[0]).
    pub fn parse_env(&self) -> Result<Parsed, Error> {
        let args: Vec<String> = std::env::args_os()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        self.parse(&args)
    }

    fn parse_long(
        &self,
        long: &str,
        args: &[String],
        i: &mut usize,
        parsed: &mut Parsed,
    ) -> Result<(), Error> {
        let (name, attached) = match long.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (long, None),
        };
        if let Some(action) = self.action_by_name(name) {
            if attached.is_some() {
                return Err(Error::UnexpectedValue(format!("--{}", action.name)));
            }
            parsed.set_action(&action.name)?;
            return Ok(());
        }
        if name == "help" && self.implicit_help() {
            if attached.is_some() {
                return Err(Error::UnexpectedValue("--help".to_string()));
            }
            parsed.record("help", None);
            return Ok(());
        }
        let Some(modifier) = self.modifier_by_name(name) else {
            return Err(Error::UnknownFlag(format!("--{name}")));
        };
        let modifier = modifier.clone();
        if !modifier.takes_value {
            if attached.is_some() {
                return Err(Error::UnexpectedValue(format!("--{}", modifier.name)));
            }
            parsed.record(&modifier.name, None);
            return Ok(());
        }
        let value = match attached {
            Some(value) => value,
            None => take_value(args, i, &format!("--{}", modifier.name))?,
        };
        parsed.record(&modifier.name, Some(value));
        Ok(())
    }

    fn parse_short(
        &self,
        token: &str,
        args: &[String],
        i: &mut usize,
        parsed: &mut Parsed,
    ) -> Result<(), Error> {
        let mut chars = token.char_indices();
        let Some((_, first)) = chars.next() else {
            return Ok(());
        };
        let rest_start = first.len_utf8();
        // `-h...`: implicit help, or a registered `h` modifier, may lead
        // a token without an action letter; everything else must start
        // with the action's uppercase letter.
        let help_leads =
            first == 'h' && (self.implicit_help() || self.modifier_by_short('h').is_some());
        if help_leads {
            // The leading `h` itself is the implicit help flag (or a
            // registered `h` modifier); the rest of the token bundles
            // further modifiers behind it.
            if self.implicit_help() {
                parsed.record("help", None);
            } else if let Some(modifier) = self.modifier_by_short('h') {
                let name = modifier.name.clone();
                parsed.record(&name, None);
            }
        }
        if !help_leads {
            if !first.is_ascii_uppercase() {
                if first.is_ascii_lowercase() {
                    return Err(Error::MissingActionLetter(first));
                }
                return Err(Error::UnknownShort(first));
            }
            let Some(action) = self.action_by_short(first) else {
                return Err(Error::UnknownShort(first));
            };
            parsed.set_action(&action.name)?;
        }
        let mut index = rest_start;
        let mut prev_was_action = !help_leads;
        while index < token.len() {
            let ch = token[index..].chars().next().unwrap();
            index += ch.len_utf8();
            let _ = prev_was_action;
            prev_was_action = false;
            if ch == 'h' && self.implicit_help() {
                parsed.record("help", None);
                continue;
            }
            let Some(modifier) = self.modifier_by_short(ch) else {
                return Err(Error::UnknownShort(ch));
            };
            let modifier = modifier.clone();
            if !modifier.takes_value {
                parsed.record(&modifier.name, None);
                continue;
            }
            // A value-taking modifier swallows the rest of the token
            // (with an optional `=`), or the next argv slot.
            let rest = &token[index..];
            if !rest.is_empty() {
                let value = rest.strip_prefix('=').unwrap_or(rest).to_string();
                parsed.record(&modifier.name, Some(value));
                return Ok(());
            }
            let value = take_value(args, i, &format!("--{}", modifier.name))?;
            parsed.record(&modifier.name, Some(value));
            return Ok(());
        }
        Ok(())
    }
}

/// Take the next argv slot as a flag value: it must exist and must not
/// itself look like a flag (use `--flag=-x` for dash-led values).
fn take_value(args: &[String], i: &mut usize, flag: &str) -> Result<String, Error> {
    match args.get(*i) {
        Some(value) if value == "-" || !value.starts_with('-') || value.len() == 1 => {
            let value = value.clone();
            *i += 1;
            Ok(value)
        }
        _ => Err(Error::MissingValue(flag.to_string())),
    }
}

/// The result of a successful parse.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parsed {
    action: Option<String>,
    /// (modifier name, occurrence values) in first-seen order; boolean
    /// modifiers record one `None` per occurrence.
    present: Vec<(String, Vec<Option<String>>)>,
    operands: Vec<String>,
}

impl Parsed {
    fn set_action(&mut self, name: &str) -> Result<(), Error> {
        if let Some(existing) = &self.action {
            return Err(Error::MultipleActions {
                first: existing.clone(),
                second: name.to_string(),
            });
        }
        self.action = Some(name.to_string());
        Ok(())
    }

    fn record(&mut self, name: &str, value: Option<String>) {
        if let Some((_, values)) = self.present.iter_mut().find(|(n, _)| n == name) {
            values.push(value);
        } else {
            self.present.push((name.to_string(), vec![value]));
        }
    }

    /// The action's long name, if one was given.
    pub fn action(&self) -> Option<&str> {
        self.action.as_deref()
    }

    /// The action's long name, or an error when none was given.
    pub fn require_action(&self) -> Result<&str, Error> {
        self.action.as_deref().ok_or(Error::NoAction)
    }

    pub fn is_action(&self, name: &str) -> bool {
        self.action.as_deref() == Some(name)
    }

    /// Whether a modifier (or the implicit `--help`) was present.
    pub fn flag(&self, name: &str) -> bool {
        self.present.iter().any(|(n, _)| n == name)
    }

    /// `--help`/`-h` given, via the implicit flag or a registered one.
    pub fn help_requested(&self) -> bool {
        self.flag("help")
    }

    /// How often a modifier occurred.
    pub fn occurrences(&self, name: &str) -> usize {
        self.present
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, values)| values.len())
            .unwrap_or(0)
    }

    /// The last value given to a value-taking modifier.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.present
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, values)| values.iter().rev().find_map(|v| v.as_deref()))
    }

    /// Every value given to a value-taking modifier, in order.
    pub fn values(&self, name: &str) -> Vec<&str> {
        self.present
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, values)| values.iter().filter_map(|v| v.as_deref()).collect())
            .unwrap_or_default()
    }

    /// The action's operands, in the order they appeared.
    pub fn operands(&self) -> &[String] {
        &self.operands
    }
}

/// Parse failures. Display messages name the offending flag; printing
/// the program name and usage text is the application's job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Registration problem found before parsing (duplicate/odd flags).
    Registration(String),
    /// No action letter leads a short token (`-jf` without `-I`).
    MissingActionLetter(char),
    /// Short letter not registered for its role.
    UnknownShort(char),
    /// Long name not registered.
    UnknownFlag(String),
    /// A second action was given.
    MultipleActions { first: String, second: String },
    /// No action given where one is required ([`Parsed::require_action`]).
    NoAction,
    /// A value-taking flag had no value available.
    MissingValue(String),
    /// A boolean/action flag was handed `=value`.
    UnexpectedValue(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Registration(message) => write!(f, "{message}"),
            Error::MissingActionLetter(short) => write!(
                f,
                "short flag -{short} must follow an action letter (e.g. -I{short})"
            ),
            Error::UnknownShort(short) => write!(f, "unknown short flag -{short}"),
            Error::UnknownFlag(name) => write!(f, "unknown flag {name}"),
            Error::MultipleActions { first, second } => {
                write!(f, "only one action may be given (--{first} and --{second})")
            }
            Error::NoAction => write!(f, "no action given"),
            Error::MissingValue(flag) => write!(f, "{flag} requires a value"),
            Error::UnexpectedValue(flag) => write!(f, "{flag} does not take a value"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    fn example_parser() -> Parser {
        let mut parser = Parser::new("myprogram");
        parser.action("install", 'I');
        parser.action_auto("remove");
        parser.modifier("force", 'f');
        parser.modifier_auto("json");
        parser.modifier_with_value("output", 'o');
        parser
    }

    fn parse(args: &[&str]) -> Parsed {
        example_parser().parse(args).expect("parse should succeed")
    }

    #[test]
    fn long_form_orders_freely() {
        let parsed = parse(&["--install", "pizza", "--force", "--json"]);
        assert!(parsed.is_action("install"));
        assert_eq!(parsed.operands(), ["pizza"]);
        assert!(parsed.flag("force"));
        assert!(parsed.flag("json"));
    }

    #[test]
    fn short_bundle_matches_long_form() {
        for args in [&["-Ijf", "pizza"][..], &["-Ifj", "pizza"][..]] {
            let parsed = parse(args);
            assert!(parsed.is_action("install"));
            assert_eq!(parsed.operands(), ["pizza"]);
            assert!(parsed.flag("force"));
            assert!(parsed.flag("json"));
        }
    }

    #[test]
    fn modifiers_may_precede_the_long_action() {
        let parsed = parse(&["--json", "--force", "--install", "pizza"]);
        assert!(parsed.is_action("install"));
        assert!(parsed.flag("force") && parsed.flag("json"));
    }

    #[test]
    fn operands_keep_order_around_flags() {
        let parsed = parse(&["--install", "a", "--force", "b"]);
        assert_eq!(parsed.operands(), ["a", "b"]);
    }

    #[test]
    fn value_modifier_all_forms() {
        for args in [
            &["--install", "--output", "out"][..],
            &["--install", "--output=out"][..],
            &["-Io", "out"][..],
            &["-Ioout"][..],
            &["-Io=out"][..],
            &["-Ijo", "out"][..],
        ] {
            let parsed = parse(args);
            assert_eq!(parsed.value("output"), Some("out"), "args: {args:?}");
        }
    }

    #[test]
    fn repeated_value_modifier_collects() {
        let parsed = parse(&["--install", "--output", "a", "--output=b"]);
        assert_eq!(parsed.values("output"), ["a", "b"]);
        assert_eq!(parsed.value("output"), Some("b"));
        assert_eq!(parsed.occurrences("output"), 2);
    }

    #[test]
    fn double_dash_and_lone_dash_are_operands() {
        let parsed = parse(&["--install", "--", "--force", "-"]);
        assert_eq!(parsed.operands(), ["--force", "-"]);
        assert!(!parsed.flag("force"));
    }

    #[test]
    fn auto_shorts_derive_from_names() {
        let parsed = parse(&["-Rjf"]);
        assert!(parsed.is_action("remove"));
        assert!(parsed.flag("force") && parsed.flag("json"));
    }

    #[test]
    fn implicit_help() {
        for args in [&["--help"][..], &["-h"][..], &["-Ih"][..]] {
            assert!(parse(args).help_requested(), "args: {args:?}");
        }
    }

    #[test]
    fn errors_are_specific() {
        let parser = example_parser();
        assert_eq!(
            parser.parse(&["--bogus"]),
            Err(Error::UnknownFlag("--bogus".to_string()))
        );
        assert_eq!(parser.parse(&["-Z"]), Err(Error::UnknownShort('Z')));
        assert_eq!(parser.parse(&["-Ix"]), Err(Error::UnknownShort('x')));
        assert_eq!(parser.parse(&["-jf"]), Err(Error::MissingActionLetter('j')));
        assert_eq!(
            parser.parse(&["--install", "--remove"]),
            Err(Error::MultipleActions {
                first: "install".into(),
                second: "remove".into(),
            })
        );
        assert_eq!(
            parser.parse(&["--install", "--output"]),
            Err(Error::MissingValue("--output".to_string()))
        );
        assert_eq!(
            parser.parse(&["--install", "--output", "--force"]),
            Err(Error::MissingValue("--output".to_string()))
        );
        assert_eq!(
            parser.parse(&["--install=x"]),
            Err(Error::UnexpectedValue("--install".to_string()))
        );
        assert_eq!(
            parser.parse(&["--force=yes"]),
            Err(Error::UnexpectedValue("--force".to_string()))
        );
        assert_eq!(parse(&[]).require_action(), Err(Error::NoAction));
    }

    #[test]
    fn registration_validation() {
        let mut parser = Parser::new("x");
        parser.action("install", 'I').action_auto("install");
        assert!(matches!(
            parser.parse(&["--install"]),
            Err(Error::Registration(_))
        ));

        let mut parser = Parser::new("x");
        parser.action("Install", 'I');
        assert!(matches!(
            parser.parse(&["--Install"]),
            Err(Error::Registration(_))
        ));

        let mut parser = Parser::new("x");
        parser.modifier("force", 'F');
        assert!(matches!(
            parser.parse(&["--force"]),
            Err(Error::Registration(_))
        ));
    }

    #[test]
    fn registered_help_overrides_implicit() {
        let mut parser = Parser::new("x");
        parser.action_auto("install");
        parser.modifier("help", 'h');
        let parsed = parser.parse(&["-Ih"]).expect("parse");
        assert!(parsed.flag("help"));
        assert!(parsed.help_requested());
    }
}
