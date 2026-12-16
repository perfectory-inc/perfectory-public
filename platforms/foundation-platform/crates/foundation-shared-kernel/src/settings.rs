//! A program's settings, each declared once as a clap argument the environment gives.
//!
//! `#[arg(long = "…", env = NAME, value_parser = non_blank)]`: clap parses it, and it is described from the
//! same declaration (root ADR-0410 R1, W126f).
//!
//! What a command needs is what `describe-requirements` answers ([`requirements`]) and what clap refuses a
//! run without, so the two cannot drift apart. 2026-11-21..24 the parcel registry's steps had moved into the
//! publisher, which reads the lakehouse writer keys, while its unit loaded no file that holds them: nothing
//! compared what the code reads with what the unit is given, and every run failed.
//!
//! clap has no environment-only argument: one without `long` or `short` is positional (clap_builder 4.6.7
//! `Arg::is_positional`), so every setting has a long name, its environment name without
//! `FOUNDATION_PLATFORM_` in kebab case.

/// The environment variable names more than one reader spells, one constant each, generated from
/// `config/environment-variable-naming.contract.json` `declared_names` (SSOT item 16).
pub mod names {
    include!(concat!(env!("OUT_DIR"), "/setting_names.rs"));
}

/// The shared beginnings a lane's names are made from (`<PREFIX>_WORK_ROOT`), from the same list's
/// `prefixes`.
pub mod prefixes {
    include!(concat!(env!("OUT_DIR"), "/setting_prefixes.rs"));
}

use std::collections::BTreeMap;

use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{Args, Command, FromArgMatches};

/// The value parser of every setting: the value trimmed, a blank one refused.
///
/// clap takes a variable's value as it is (`env::var_os`), so `NAME=` is a present, empty value. A unit
/// that sets a name to nothing fails at the start, before any work, instead of running as if it were
/// unset (W126f: the publisher's loaders had read blank as unset, and the host's env files held blanks).
///
/// # Errors
/// Returns the reason when the value is empty or only whitespace.
pub fn non_blank(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        Err("is blank: unset the variable or give it a value".to_owned())
    } else {
        Ok(value.to_owned())
    }
}

/// The value parser of a yes-or-no setting (`action = clap::ArgAction::Set`).
///
/// `true` or `1`, `false` or `0`, in any case, trimmed; anything else is refused, never read as no.
///
/// # Errors
/// Returns the reason when the value is blank or none of those.
pub fn switch(value: &str) -> Result<bool, String> {
    match non_blank(value)?.to_ascii_lowercase().as_str() {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => Err("is not true, false, 1 or 0".to_owned()),
    }
}

/// Settings `T` from the process environment alone: the loader of a caller its command does not give
/// them to yet.
///
/// # Errors
/// Returns clap's refusal when a setting is missing or unusable ([`refusal`] says it in one line).
pub fn from_env<T: Args + FromArgMatches>() -> Result<T, clap::Error> {
    parse(named(T::augment_args(Command::new("settings"))), Vec::new())
}

/// [`from_env`], its refusal one line ([`refusal`]) that `?` carries into the caller's error.
///
/// # Errors
/// Returns the refusal when a setting is missing or unusable.
pub fn load<T: Args + FromArgMatches>() -> Result<T, Refused> {
    from_env().map_err(|error| Refused(refusal(&error)))
}

/// One setting whose name is made at run time, declared as a derived one is.
///
/// The name is its id and its environment name, its long name the name without `FOUNDATION_PLATFORM_` in
/// kebab case, its value [`non_blank`]. A unit's or a lane's prefix and a shared suffix (`<PREFIX>_WORK_ROOT`) is a name a
/// derive cannot spell; add `.required(true)` or `.value_parser(switch)` as a derived one would.
#[must_use]
pub fn setting(name: &str) -> clap::Arg {
    let long = name
        .strip_prefix("FOUNDATION_PLATFORM_")
        .unwrap_or(name)
        .to_ascii_lowercase()
        .replace('_', "-");
    clap::Arg::new(name.to_owned())
        .long(long)
        .env(name.to_owned())
        .value_parser(non_blank)
        .action(clap::ArgAction::Set)
        .hide_env_values(true)
}

/// [`setting`]s from the process environment alone, refused as [`load`] refuses.
///
/// # Errors
/// Returns the refusal when a setting is missing or unusable.
pub fn load_args(args: impl IntoIterator<Item = clap::Arg>) -> Result<Given, Refused> {
    named(Command::new("settings").args(args))
        .no_binary_name(true)
        .try_get_matches_from(std::iter::empty::<String>())
        .map(Given)
        .map_err(|error| Refused(refusal(&error)))
}

/// One setting read alone, as [`load_args`] reads it: for a function that reads one name and has no
/// command or settings struct to declare it on.
///
/// # Errors
/// Returns the refusal when the value is unusable (blank, not UTF-8).
pub fn one(name: &str) -> Result<Option<String>, Refused> {
    Ok(load_args([setting(name)])?.optional(name))
}

/// One required setting read alone, refused by name when unset.
///
/// # Errors
/// Returns the refusal when the value is missing or unusable (blank, not UTF-8).
pub fn required(name: &str) -> Result<String, Refused> {
    load_args([setting(name).required(true)])?.required(name)
}

/// One yes-or-no setting ([`switch`]) read alone, when it is set.
///
/// # Errors
/// Returns the refusal when the value is not one [`switch`] takes.
pub fn one_switch(name: &str) -> Result<Option<bool>, Refused> {
    Ok(load_args([setting(name).value_parser(switch)])?.switch(name))
}

/// One setting read alone and parsed as `T` (a count, a size, an id), when it is set.
///
/// # Errors
/// Returns the refusal, naming the setting and never its value, when the value is unusable or `T`
/// refuses it.
pub fn one_parsed<T>(name: &str) -> Result<Option<T>, Refused>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    one(name)?
        .map(|value| {
            value
                .parse()
                .map_err(|error| Refused(format!("invalid value for {name}: {error}")))
        })
        .transpose()
}

/// What [`load_args`] read, each value under its setting's name.
#[derive(Clone, Debug)]
pub struct Given(clap::ArgMatches);

impl Given {
    /// The value of `name`, when it is set.
    #[must_use]
    pub fn optional(&self, name: &str) -> Option<String> {
        self.0.try_get_one::<String>(name).ok().flatten().cloned()
    }

    /// The value of `name`. A setting declared `.required(true)` is refused by [`load_args`] already; one
    /// that is required only on some path is refused here, by name.
    ///
    /// # Errors
    /// Returns the refusal when `name` is not set.
    pub fn required(&self, name: &str) -> Result<String, Refused> {
        self.optional(name)
            .ok_or_else(|| Refused(format!("missing required setting: {name}")))
    }

    /// The value of a [`switch`] setting, when it is set.
    #[must_use]
    pub fn switch(&self, name: &str) -> Option<bool> {
        self.0.try_get_one::<bool>(name).ok().flatten().copied()
    }
}

/// The PostgreSQL address a command connects to, under the name sqlx and every unit give it.
#[derive(Args, Clone, Debug)]
pub struct Database {
    /// The connection string, never printed.
    #[arg(long = "database-url", env = "DATABASE_URL", value_parser = non_blank, hide_env_values = true)]
    pub url: String,
}

/// Settings clap refused, in one line that names them and never a value.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct Refused(pub String);

/// Settings `T` from `pairs`, each value under its environment name, and nothing from the process
/// environment: a test's settings, or a caller's that holds them in a map.
///
/// # Errors
/// Returns clap's refusal when a setting is missing or unusable.
pub fn from_pairs<T: Args + FromArgMatches>(
    pairs: &BTreeMap<String, String>,
) -> Result<T, clap::Error> {
    let command = named(T::augment_args(Command::new("settings")));
    let words = command
        .get_arguments()
        .filter_map(|arg| {
            let value = pairs.get(arg.get_env()?.to_str()?)?;
            Some(format!("--{}={value}", arg.get_long()?))
        })
        .collect();
    parse(command.mut_args(|arg| arg.env(None::<&'static str>)), words)
}

fn parse<T: FromArgMatches>(command: Command, words: Vec<String>) -> Result<T, clap::Error> {
    T::from_arg_matches(&command.no_binary_name(true).try_get_matches_from(words)?)
}

/// `command` with each setting's value shown as its environment name, in `--help` and in every refusal
/// (`--lakehouse-bucket <FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET>`), its subcommands' too.
#[must_use]
pub fn named(command: Command) -> Command {
    command
        .mut_args(|arg| {
            let name = arg
                .get_env()
                .and_then(|name| name.to_str())
                .map(str::to_owned);
            match name {
                Some(name) => arg.value_name(name),
                None => arg,
            }
        })
        .mut_subcommands(named)
}

/// A refusal in one line: what is wrong and the settings it names, never a value.
#[must_use]
pub fn refusal(error: &clap::Error) -> String {
    let named = match error.get(ContextKind::InvalidArg) {
        Some(ContextValue::String(arg)) => arg.clone(),
        Some(ContextValue::Strings(args)) => args.join(", "),
        _ => String::new(),
    };
    format!("{}: {named}", error.kind())
}

/// What `command` needs from the environment, one line each.
///
/// `required NAME`; `one-of NAME NAME` for a required group, any of whose names will do; `optional NAME` for
/// a name read when set (also one that is required only beside another). Each name once, a required one never
/// also optional.
#[must_use]
pub fn requirements(command: &Command) -> Vec<String> {
    let env_of = |id: &clap::Id| {
        command
            .get_arguments()
            .find(|arg| arg.get_id() == id)
            .and_then(|arg| arg.get_env())
            .and_then(|name| name.to_str())
    };
    let mut lines = Vec::new();
    let mut grouped = Vec::new();
    for group in command.get_groups().filter(|group| group.is_required_set()) {
        let names: Vec<&str> = group.get_args().filter_map(env_of).collect();
        grouped.extend(names.iter().copied());
        let line = format!("one-of {}", names.join(" "));
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    let declared: Vec<(&str, bool)> = command
        .get_arguments()
        .filter_map(|arg| Some((arg.get_env()?.to_str()?, arg.is_required_set())))
        .filter(|(name, _)| !grouped.contains(name))
        .collect();
    for (name, required) in &declared {
        let required = *required || declared.iter().any(|(other, is)| other == name && *is);
        let line = format!("{} {name}", if required { "required" } else { "optional" });
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines
}

/// The settings `command` and its subcommands declare whose value the process environment holds and
/// clap refuses, each as `NAME: reason` without its value; a missing one is not looked for.
///
/// The deploy asks this of the new release against each environment file of the host before it switches
/// (`check-settings`), so a blank or unusable value fails the deploy and not the running service.
#[must_use]
pub fn unusable(command: &Command) -> Vec<String> {
    let mut found = Vec::new();
    collect_unusable(&named(command.clone()), &mut found);
    found.sort();
    found.dedup();
    found
}

fn collect_unusable(command: &Command, found: &mut Vec<String>) {
    for sub in command.get_subcommands() {
        collect_unusable(sub, found);
    }
    for arg in command.get_arguments() {
        let Some(name) = arg.get_env().and_then(|name| name.to_str()) else {
            continue;
        };
        // The setting alone, read from the environment as its command reads it: nothing else is
        // required, and an unset one is not an error.
        let alone = Command::new("check").no_binary_name(true).arg(
            clap::Arg::new("value")
                .long("value")
                .env(name.to_owned())
                .value_parser(arg.get_value_parser().clone())
                .action(clap::ArgAction::Set),
        );
        if let Err(error) = alone.try_get_matches_from(std::iter::empty::<String>()) {
            let reason = match (error.kind(), std::error::Error::source(&error)) {
                (ErrorKind::InvalidUtf8, _) => "is not UTF-8".to_owned(),
                (_, Some(source)) => source.to_string(),
                (kind, None) => kind.to_string(),
            };
            found.push(format!("{name}: {reason}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Args, Debug, Eq, PartialEq)]
    #[group(id = "synthetic_place", required = true, multiple = true)]
    struct Place {
        #[arg(long = "synthetic-endpoint", env = "SYNTHETIC_ENDPOINT", value_parser = non_blank)]
        endpoint: Option<String>,
        #[arg(long = "synthetic-account", env = "SYNTHETIC_ACCOUNT", value_parser = non_blank)]
        account: Option<String>,
    }

    #[derive(Args, Debug, Eq, PartialEq)]
    struct Synthetic {
        #[command(flatten)]
        place: Place,
        #[arg(long = "synthetic-bucket", env = "SYNTHETIC_BUCKET", value_parser = non_blank)]
        bucket: String,
        #[arg(long = "synthetic-region", env = "SYNTHETIC_REGION", value_parser = non_blank)]
        region: Option<String>,
    }

    fn pairs(given: &[(&str, &str)]) -> BTreeMap<String, String> {
        given
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_value_is_trimmed_and_a_blank_one_refused() -> Result<(), String> {
        assert_eq!(non_blank("  value "), Ok("value".to_owned()));
        assert!(non_blank("   ").is_err());
        let blank = from_pairs::<Synthetic>(&pairs(&[
            ("SYNTHETIC_ENDPOINT", "https://synthetic.invalid"),
            ("SYNTHETIC_BUCKET", "bucket"),
            ("SYNTHETIC_REGION", " "),
        ]));
        let Err(error) = blank else {
            return Err("a blank optional setting is refused".to_owned());
        };
        assert_eq!(error.kind(), ErrorKind::ValueValidation);
        assert_eq!(
            refusal(&error),
            "invalid value for one of the arguments: --synthetic-region <SYNTHETIC_REGION>"
        );
        Ok(())
    }

    #[test]
    fn pairs_load_by_environment_name_and_a_missing_one_is_named() -> Result<(), String> {
        let loaded = from_pairs::<Synthetic>(&pairs(&[
            ("SYNTHETIC_ACCOUNT", "synthetic"),
            ("SYNTHETIC_BUCKET", " bucket "),
        ]))
        .map_err(|error| error.to_string())?;
        assert_eq!(loaded.place.account.as_deref(), Some("synthetic"));
        assert_eq!(loaded.bucket, "bucket");
        assert_eq!(loaded.region, None);
        let Err(error) = from_pairs::<Synthetic>(&pairs(&[("SYNTHETIC_BUCKET", "bucket")])) else {
            return Err("one of the place's names is required".to_owned());
        };
        assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);
        let said = refusal(&error);
        assert!(
            said.contains("<SYNTHETIC_ENDPOINT>") && said.contains("<SYNTHETIC_ACCOUNT>"),
            "{said}"
        );
        Ok(())
    }

    #[test]
    fn requirements_say_each_name_once_from_the_declaration() {
        let command = Synthetic::augment_args(Command::new("synthetic"));
        assert_eq!(
            requirements(&command),
            [
                "one-of SYNTHETIC_ENDPOINT SYNTHETIC_ACCOUNT",
                "required SYNTHETIC_BUCKET",
                "optional SYNTHETIC_REGION",
            ]
        );
    }

    #[test]
    fn a_held_value_clap_refuses_is_named_without_the_value() {
        let command = Command::new("program").subcommand(
            Command::new("one").arg(
                clap::Arg::new("synthetic")
                    .long("synthetic")
                    .env("PATH")
                    .value_parser(|_: &str| Err::<String, _>("refused".to_owned())),
            ),
        );
        assert_eq!(unusable(&command), ["PATH: refused"]);
    }
    #[test]
    fn a_setting_named_at_run_time_is_read_and_a_missing_one_refused_by_name() {
        let given = load_args([setting("PATH").required(true)]);
        assert!(given.is_ok_and(|given| given.required("PATH").is_ok()));
        let missing = "FOUNDATION_PLATFORM_SYNTHETIC_99999_UNSET";
        let refused = load_args([setting(missing).required(true)]);
        assert!(refused.is_err_and(|Refused(reason)| reason.contains(missing)));
        assert_eq!(one(missing), Ok(None));
        assert!(required(missing).is_err_and(|Refused(reason)| reason.contains(missing)));
        assert_eq!(one_switch(missing), Ok(None));
        assert_eq!(one_parsed::<u64>(missing), Ok(None));
        assert!(one_parsed::<u64>("PATH").is_err_and(|Refused(reason)| reason.contains("PATH")));
    }
}
