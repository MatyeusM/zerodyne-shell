use super::*;

impl Parser {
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
