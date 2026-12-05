//! Command-line argument parsing.
//!
//! Resik uses GNU-style options (-h, --help, --only=uv,pip). Option names are
//! lowercase and case-sensitive. Usage errors are returned as `UsageError`.

use std::fmt;

/// A command-line usage error (exit code 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError(pub String);

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionKey {
    Help,
    Version,
    DryRun,
    All,
    Only,
    NonInteractive,
    ReportPath,
    Force,
}

pub struct OptionSpec {
    pub key: OptionKey,
    pub long: &'static str,
    /// Empty when the option has no short form.
    pub short: &'static str,
    /// Empty for flags.
    pub value_name: &'static str,
    pub description: &'static str,
}

/// The single source of truth for Resik's options, in help-text order.
pub const OPTION_SPECS: &[OptionSpec] = &[
    OptionSpec { key: OptionKey::Help, long: "--help", short: "-h", value_name: "", description: "Show this help." },
    OptionSpec {
        key: OptionKey::Version,
        long: "--version",
        short: "-v",
        value_name: "",
        description: "Show the Resik version.",
    },
    OptionSpec {
        key: OptionKey::DryRun,
        long: "--dry-run",
        short: "-n",
        value_name: "",
        description: "Analyze targets without changing anything.",
    },
    OptionSpec {
        key: OptionKey::All,
        long: "--all",
        short: "-a",
        value_name: "",
        description: "Select all targets except the High-risk deletions (skips the picker).",
    },
    OptionSpec {
        key: OptionKey::Only,
        long: "--only",
        short: "-o",
        value_name: "<ids>",
        description: "Select specific target IDs, comma-separated (skips the picker).",
    },
    OptionSpec {
        key: OptionKey::NonInteractive,
        long: "--non-interactive",
        short: "",
        value_name: "",
        description: "Never prompt; needs --all or --only, and --force to clean.",
    },
    OptionSpec {
        key: OptionKey::ReportPath,
        long: "--report-path",
        short: "",
        value_name: "<path>",
        description: "Write a JSON report (not available yet).",
    },
    OptionSpec {
        key: OptionKey::Force,
        long: "--force",
        short: "-f",
        value_name: "",
        description: "Skip the cleanup confirmation prompt (never safety checks).",
    },
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub help: bool,
    pub version: bool,
    pub dry_run: bool,
    pub all: bool,
    /// `None` when not given.
    pub only: Option<String>,
    pub non_interactive: bool,
    pub report_path: Option<String>,
    pub force: bool,
}

/// Suggests the correct spelling for near misses such as -dryrun or --Help.
fn suggestion(token: &str) -> Option<&'static str> {
    let normalized = token.trim_start_matches('-').replace('-', "").to_lowercase();
    for spec in OPTION_SPECS {
        if spec.long.trim_start_matches('-').replace('-', "") == normalized {
            return Some(spec.long);
        }
        if !spec.short.is_empty() && spec.short.trim_start_matches('-') == normalized {
            return Some(spec.short);
        }
    }
    None
}

/// Parses raw command-line arguments. Value options accept "--only uv,pip",
/// "--only=uv,pip", and "-o uv,pip". Short options cannot be bundled.
pub fn parse(arguments: &[String]) -> Result<Options, UsageError> {
    let mut options = Options::default();
    let mut index = 0;
    while index < arguments.len() {
        let token = &arguments[index];
        index += 1;

        if !token.starts_with('-') || token == "-" || token == "--" {
            return Err(UsageError(format!("Unexpected argument '{token}'. See: resik --help")));
        }

        let (name, inline_value) = match token.find('=') {
            Some(at) if token.starts_with("--") => (&token[..at], Some(token[at + 1..].to_string())),
            _ => (token.as_str(), None),
        };

        let Some(spec) = OPTION_SPECS.iter().find(|s| s.long == name || (!s.short.is_empty() && s.short == name))
        else {
            let mut message = format!("Unknown option '{name}'.");
            if let Some(suggested) = suggestion(name) {
                message.push_str(&format!(" Did you mean {suggested}?"));
            }
            return Err(UsageError(format!("{message} See: resik --help")));
        };

        if spec.value_name.is_empty() {
            if inline_value.is_some() {
                return Err(UsageError(format!("{} does not take a value.", spec.long)));
            }
            match spec.key {
                OptionKey::Help => options.help = true,
                OptionKey::Version => options.version = true,
                OptionKey::DryRun => options.dry_run = true,
                OptionKey::All => options.all = true,
                OptionKey::NonInteractive => options.non_interactive = true,
                OptionKey::Force => options.force = true,
                OptionKey::Only | OptionKey::ReportPath => unreachable!("value options have a value name"),
            }
            continue;
        }

        let slot = match spec.key {
            OptionKey::Only => &mut options.only,
            OptionKey::ReportPath => &mut options.report_path,
            _ => unreachable!("only value options have a value name"),
        };
        if slot.is_some() {
            return Err(UsageError(format!("{} was given more than once.", spec.long)));
        }
        let value = if let Some(value) = inline_value {
            value
        } else if index < arguments.len() && !arguments[index].starts_with('-') {
            index += 1;
            arguments[index - 1].clone()
        } else {
            return Err(UsageError(format!("{} requires a value: {} {}", spec.long, spec.long, spec.value_name)));
        };
        if value.is_empty() {
            return Err(UsageError(format!("{} requires a non-empty value.", spec.long)));
        }
        *slot = Some(value);
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Options, UsageError> {
        parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    fn err(args: &[&str]) -> String {
        p(args).unwrap_err().0
    }

    #[test]
    fn no_arguments_gives_defaults() {
        assert_eq!(p(&[]).unwrap(), Options::default());
    }

    #[test]
    fn long_and_short_flags() {
        let o = p(&["--dry-run", "-a", "-f", "--non-interactive"]).unwrap();
        assert!(o.dry_run && o.all && o.force && o.non_interactive);
        assert!(p(&["-h"]).unwrap().help);
        assert!(p(&["--version"]).unwrap().version);
        assert!(p(&["-v"]).unwrap().version);
    }

    #[test]
    fn value_forms() {
        for args in [&["--only", "uv,pip"][..], &["--only=uv,pip"], &["-o", "uv,pip"]] {
            assert_eq!(p(args).unwrap().only.as_deref(), Some("uv,pip"));
        }
        assert_eq!(p(&["--report-path", r".\r.json"]).unwrap().report_path.as_deref(), Some(r".\r.json"));
    }

    #[test]
    fn errors() {
        assert_eq!(err(&["uv"]), "Unexpected argument 'uv'. See: resik --help");
        assert_eq!(err(&["--"]), "Unexpected argument '--'. See: resik --help");
        assert_eq!(err(&["-"]), "Unexpected argument '-'. See: resik --help");
        assert_eq!(err(&["--bogus"]), "Unknown option '--bogus'. See: resik --help");
        assert_eq!(err(&["-dryrun"]), "Unknown option '-dryrun'. Did you mean --dry-run? See: resik --help");
        assert_eq!(err(&["--Help"]), "Unknown option '--Help'. Did you mean --help? See: resik --help");
        assert_eq!(err(&["-H"]), "Unknown option '-H'. Did you mean -h? See: resik --help");
        assert_eq!(err(&["-na"]), "Unknown option '-na'. See: resik --help");
        assert_eq!(err(&["--all=yes"]), "--all does not take a value.");
        assert_eq!(err(&["--only"]), "--only requires a value: --only <ids>");
        assert_eq!(err(&["--only", "--all"]), "--only requires a value: --only <ids>");
        assert_eq!(err(&["--only="]), "--only requires a non-empty value.");
        assert_eq!(err(&["--only", "uv", "-o", "pip"]), "--only was given more than once.");
    }

    #[test]
    fn short_option_with_equals_is_unknown() {
        assert_eq!(err(&["-o=uv"]), "Unknown option '-o=uv'. See: resik --help");
    }

    #[test]
    fn every_option_is_lowercase() {
        for spec in OPTION_SPECS {
            assert_eq!(spec.long, spec.long.to_lowercase());
            assert_eq!(spec.short, spec.short.to_lowercase());
        }
    }
}
