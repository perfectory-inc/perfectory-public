use std::{collections::BTreeMap, sync::OnceLock};

use serde::Deserialize;

use foundation_shared_kernel::settings::non_blank;

const ENVIRONMENT_VARIABLE_NAMING_CONTRACT: &str =
    include_str!("../../../../config/environment-variable-naming.contract.json");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VWorldCredential {
    ApiKey,
    Domain,
    Username,
    Password,
}

const VWORLD_CREDENTIALS: [VWorldCredential; 4] = [
    VWorldCredential::ApiKey,
    VWorldCredential::Domain,
    VWorldCredential::Username,
    VWorldCredential::Password,
];

#[derive(Debug, Deserialize)]
struct EnvironmentVariableNamingContract {
    schema_version: u64,
    compatibility_migrations: CompatibilityMigrations,
}

#[derive(Debug, Deserialize)]
struct CompatibilityMigrations {
    #[serde(rename = "foundation-vworld-credentials")]
    foundation_vworld_credentials: VWorldCredentialMigration,
}

#[derive(Debug, Deserialize)]
struct VWorldCredentialMigration {
    precedence: String,
    credentials: VWorldCredentialNames,
}

#[derive(Debug, Deserialize)]
struct VWorldCredentialNames {
    api_key: CredentialNames,
    domain: CredentialNames,
    username: CredentialNames,
    password: CredentialNames,
}

#[derive(Debug, Deserialize)]
struct CredentialNames {
    canonical: String,
    deprecated_aliases: Vec<String>,
    sensitive: bool,
}

impl VWorldCredentialNames {
    fn get(&self, credential: VWorldCredential) -> &CredentialNames {
        match credential {
            VWorldCredential::ApiKey => &self.api_key,
            VWorldCredential::Domain => &self.domain,
            VWorldCredential::Username => &self.username,
            VWorldCredential::Password => &self.password,
        }
    }
}

fn vworld_migration() -> anyhow::Result<&'static VWorldCredentialMigration> {
    static CONTRACT: OnceLock<Result<EnvironmentVariableNamingContract, String>> = OnceLock::new();
    let contract = CONTRACT
        .get_or_init(|| {
            let contract: EnvironmentVariableNamingContract =
                serde_json::from_str(ENVIRONMENT_VARIABLE_NAMING_CONTRACT).map_err(|error| {
                    format!("invalid environment-variable naming contract: {error}")
                })?;
            if contract.schema_version != 1 {
                return Err(format!(
                    "environment-variable naming contract schema must be 1, got {}",
                    contract.schema_version
                ));
            }
            if contract
                .compatibility_migrations
                .foundation_vworld_credentials
                .precedence
                != "canonical-first"
            {
                return Err("VWorld credential precedence must be canonical-first".to_owned());
            }
            Ok(contract)
        })
        .as_ref()
        .map_err(|message| anyhow::anyhow!(message.clone()))?;
    Ok(&contract
        .compatibility_migrations
        .foundation_vworld_credentials)
}

fn resolve_vworld_credential_with_warning<F, W>(
    credential: VWorldCredential,
    mut lookup: F,
    mut warning: W,
) -> anyhow::Result<Option<String>>
where
    F: FnMut(&str) -> anyhow::Result<Option<String>>,
    W: FnMut(&str, &str),
{
    let names = vworld_migration()?.credentials.get(credential);
    if let Some(value) = lookup(&names.canonical)? {
        return Ok(Some(value));
    }
    for alias in &names.deprecated_aliases {
        if let Some(value) = lookup(alias)? {
            warning(alias, &names.canonical);
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn map_value(values: &BTreeMap<String, String>, name: &str) -> anyhow::Result<Option<String>> {
    Ok(values.get(name).and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }))
}

fn resolve_vworld_credential_from_map_with_warning<W>(
    values: &BTreeMap<String, String>,
    credential: VWorldCredential,
    warning: W,
) -> anyhow::Result<Option<String>>
where
    W: FnMut(&str, &str),
{
    resolve_vworld_credential_with_warning(credential, |name| map_value(values, name), warning)
}

fn emit_deprecated_alias_warning(alias: &str, canonical: &str) {
    tracing::warn!(
        deprecated_environment_variable = alias,
        replacement_environment_variable = canonical,
        "deprecated VWorld environment variable alias supplied the value"
    );
}

/// The VWorld sign-in of a dataset download.
///
/// Each credential is a setting under its canonical name and under each deprecated alias of
/// `config/environment-variable-naming.contract.json`, made from the contract when clap asks (the names live
/// there alone); the canonical one wins, and an alias is warned by name.
#[derive(Clone, Debug, Default)]
pub struct VWorldLoginSettings {
    given: BTreeMap<String, String>,
}

/// The login credentials' names, each canonical name first and then its aliases, and whether it is an alias.
fn login_names() -> Vec<(String, bool)> {
    let Ok(migration) = vworld_migration() else {
        return Vec::new();
    };
    [VWorldCredential::Username, VWorldCredential::Password]
        .into_iter()
        .flat_map(|credential| {
            let names = migration.credentials.get(credential);
            std::iter::once((names.canonical.clone(), false)).chain(
                names
                    .deprecated_aliases
                    .iter()
                    .map(|alias| (alias.clone(), true)),
            )
        })
        .collect()
}

impl clap::FromArgMatches for VWorldLoginSettings {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        let given = login_names()
            .into_iter()
            .filter_map(|(name, _)| {
                let value = matches.try_get_one::<String>(&name).ok().flatten()?.clone();
                Some((name, value))
            })
            .collect();
        Ok(Self { given })
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

impl clap::Args for VWorldLoginSettings {
    fn augment_args(command: clap::Command) -> clap::Command {
        login_names()
            .into_iter()
            .fold(command, |command, (name, alias)| {
                // The canonical name without its prefix, an alias whole behind `alias-`: an alias that is the
                // canonical name without its prefix must not take the canonical long name.
                let long = if alias {
                    format!("alias-{}", name.to_ascii_lowercase().replace('_', "-"))
                } else {
                    name.strip_prefix("FOUNDATION_PLATFORM_")
                        .unwrap_or(&name)
                        .to_ascii_lowercase()
                        .replace('_', "-")
                };
                command.arg(
                    clap::Arg::new(name.clone())
                        .long(long)
                        .env(name)
                        .value_parser(non_blank)
                        .action(clap::ArgAction::Set)
                        .hide_env_values(true)
                        .hide(alias),
                )
            })
    }

    fn augment_args_for_update(command: clap::Command) -> clap::Command {
        Self::augment_args(command)
    }
}

impl VWorldLoginSettings {
    /// The username, canonical first.
    ///
    /// # Errors
    /// Fails when the naming contract does not parse.
    pub fn username(&self) -> anyhow::Result<Option<String>> {
        resolve_vworld_credential_from_map_with_warning(
            &self.given,
            VWorldCredential::Username,
            emit_deprecated_alias_warning,
        )
    }

    /// The password, canonical first.
    ///
    /// # Errors
    /// Fails when the naming contract does not parse.
    pub fn password(&self) -> anyhow::Result<Option<String>> {
        resolve_vworld_credential_from_map_with_warning(
            &self.given,
            VWorldCredential::Password,
            emit_deprecated_alias_warning,
        )
    }
}

pub fn normalize_vworld_credentials_in_map(
    values: &mut BTreeMap<String, String>,
) -> anyhow::Result<()> {
    normalize_vworld_credentials_in_map_with_warning(values, emit_deprecated_alias_warning)
}

fn normalize_vworld_credentials_in_map_with_warning<W>(
    values: &mut BTreeMap<String, String>,
    mut warning: W,
) -> anyhow::Result<()>
where
    W: FnMut(&str, &str),
{
    for credential in VWORLD_CREDENTIALS {
        let names = vworld_migration()?.credentials.get(credential);
        let resolved =
            resolve_vworld_credential_from_map_with_warning(values, credential, &mut warning)?;
        for alias in &names.deprecated_aliases {
            values.remove(alias);
        }
        if let Some(value) = resolved {
            values.insert(names.canonical.clone(), value);
        }
    }
    Ok(())
}

pub fn vworld_api_key_name() -> anyhow::Result<&'static str> {
    Ok(vworld_migration()?
        .credentials
        .get(VWorldCredential::ApiKey)
        .canonical
        .as_str())
}

pub fn vworld_username_name() -> anyhow::Result<&'static str> {
    Ok(vworld_migration()?
        .credentials
        .get(VWorldCredential::Username)
        .canonical
        .as_str())
}

pub fn vworld_password_name() -> anyhow::Result<&'static str> {
    Ok(vworld_migration()?
        .credentials
        .get(VWorldCredential::Password)
        .canonical
        .as_str())
}

pub fn sensitive_vworld_environment_names() -> anyhow::Result<Vec<&'static str>> {
    let credentials = &vworld_migration()?.credentials;
    let mut names = Vec::new();
    for credential in VWORLD_CREDENTIALS {
        let credential = credentials.get(credential);
        if credential.sensitive {
            names.push(credential.canonical.as_str());
            names.extend(credential.deprecated_aliases.iter().map(String::as_str));
        }
    }
    Ok(names)
}

pub fn sensitive_vworld_environment_name_in(value: &str) -> anyhow::Result<Option<&'static str>> {
    Ok(sensitive_vworld_environment_names()?
        .into_iter()
        .find(|name| value.contains(name)))
}

pub fn redact_sensitive_vworld_environment_names(value: &str) -> String {
    let Ok(names) = sensitive_vworld_environment_names() else {
        tracing::error!(
            "environment-variable naming contract is invalid; redacting the complete error"
        );
        return "[redacted: invalid environment-variable naming contract]".to_owned();
    };
    names.into_iter().fold(value.to_owned(), |redacted, name| {
        redacted.replace(name, "[redacted]")
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use clap::Args as _;

    use super::{
        normalize_vworld_credentials_in_map_with_warning,
        resolve_vworld_credential_from_map_with_warning, vworld_migration, VWorldCredential,
        VWorldLoginSettings,
    };

    #[test]
    fn the_login_settings_declare_the_contracts_names_canonical_first() {
        let credentials = &vworld_migration().expect("contract").credentials;
        let mut contract = Vec::new();
        for credential in [VWorldCredential::Username, VWorldCredential::Password] {
            let names = credentials.get(credential);
            contract.push(names.canonical.clone());
            contract.extend(names.deprecated_aliases.iter().cloned());
        }
        let declared: Vec<String> = VWorldLoginSettings::augment_args(clap::Command::new("login"))
            .get_arguments()
            .filter_map(|arg| Some(arg.get_env()?.to_str()?.to_owned()))
            .collect();
        assert_eq!(declared, contract);
    }

    #[test]
    fn an_alias_signs_in_when_the_canonical_name_is_unset() {
        let pairs = BTreeMap::from([
            ("VWORLD_USERNAME".to_owned(), "synthetic-user".to_owned()),
            (
                "FOUNDATION_PLATFORM_VWORLD_PASSWORD".to_owned(),
                "synthetic-pass".to_owned(),
            ),
        ]);
        let login: VWorldLoginSettings =
            foundation_shared_kernel::settings::from_pairs(&pairs).expect("settings");
        assert_eq!(
            login.username().expect("contract").as_deref(),
            Some("synthetic-user")
        );
        assert_eq!(
            login.password().expect("contract").as_deref(),
            Some("synthetic-pass")
        );
    }

    #[test]
    fn canonical_value_wins_without_reading_a_deprecated_alias() {
        let values = BTreeMap::from([
            (
                "FOUNDATION_PLATFORM_VWORLD_API_KEY".to_owned(),
                "canonical-key".to_owned(),
            ),
            ("VWORLD_API_KEY".to_owned(), "legacy-key".to_owned()),
        ]);
        let mut warnings = Vec::new();

        let resolved = resolve_vworld_credential_from_map_with_warning(
            &values,
            VWorldCredential::ApiKey,
            |legacy, canonical| warnings.push((legacy.to_owned(), canonical.to_owned())),
        )
        .expect("canonical VWorld credential must resolve");

        assert_eq!(resolved.as_deref(), Some("canonical-key"));
        assert!(warnings.is_empty());
    }

    #[test]
    fn deprecated_alias_is_accepted_and_names_only_are_warned() {
        let values = BTreeMap::from([("VWORLD_DOMAIN".to_owned(), "example.test".to_owned())]);
        let mut warnings = Vec::new();

        let resolved = resolve_vworld_credential_from_map_with_warning(
            &values,
            VWorldCredential::Domain,
            |legacy, canonical| warnings.push((legacy.to_owned(), canonical.to_owned())),
        )
        .expect("legacy VWorld credential must resolve during the compatibility window");

        assert_eq!(resolved.as_deref(), Some("example.test"));
        assert_eq!(
            warnings,
            vec![(
                "VWORLD_DOMAIN".to_owned(),
                "FOUNDATION_PLATFORM_VWORLD_DOMAIN".to_owned()
            )]
        );
    }

    #[test]
    fn map_normalization_replaces_all_username_aliases_with_one_canonical_key() {
        let mut values = BTreeMap::from([
            (
                "FOUNDATION_PLATFORM_VWORLD_DATASET_USERNAME".to_owned(),
                "dataset-user".to_owned(),
            ),
            ("VWORLD_USERNAME".to_owned(), "legacy-user".to_owned()),
        ]);
        let mut warnings = Vec::new();

        normalize_vworld_credentials_in_map_with_warning(&mut values, |legacy, canonical| {
            warnings.push((legacy.to_owned(), canonical.to_owned()));
        })
        .expect("VWorld aliases must normalize");

        assert_eq!(
            values
                .get("FOUNDATION_PLATFORM_VWORLD_USERNAME")
                .map(String::as_str),
            Some("dataset-user")
        );
        assert!(!values.contains_key("FOUNDATION_PLATFORM_VWORLD_DATASET_USERNAME"));
        assert!(!values.contains_key("VWORLD_USERNAME"));
        assert_eq!(
            warnings,
            vec![(
                "FOUNDATION_PLATFORM_VWORLD_DATASET_USERNAME".to_owned(),
                "FOUNDATION_PLATFORM_VWORLD_USERNAME".to_owned()
            )]
        );
    }
}
