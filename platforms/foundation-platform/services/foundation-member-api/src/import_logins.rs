//! The old members' logins, from the copy of the old login server's (Keycloak's) database restored for the import.
//!
//! A password goes to Zitadel as the hash Keycloak kept, in the form Zitadel's verifiers read, so it opens as before;
//! Zitadel makes its own kind of it at the member's first sign-in. A hash is held by the run alone: no error, log line
//! or table names one.

use std::collections::BTreeMap;

use anyhow::{anyhow, ensure, Context};
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine as _,
};
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

/// The longest hash Zitadel takes (`HashedPassword.hash`, zitadel/user/v2/password.proto).
const LONGEST_HASH: usize = 200;

/// An old member's login. No `Debug`: the values are personal.
#[derive(Clone, Default)]
pub struct OldLogin {
    /// Their password, or why it does not come.
    pub password: Password,
}

/// An old password.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum Password {
    /// The old login server holds no login of theirs.
    #[default]
    NoLogin,
    /// Their login is closed there.
    Disabled,
    /// They had none: they signed in through another service.
    SocialOnly,
    /// They had none, nor another service.
    NoWayIn,
    /// Its hash, as Zitadel reads it.
    Hash(String),
    /// Of a kind Zitadel does not read: the algorithm's name.
    Unread(String),
}

impl Password {
    /// What the report and the contract (`logins.without_password`) call it.
    fn kind(&self) -> String {
        match self {
            Self::NoLogin => "no_login".to_owned(),
            Self::Disabled => "disabled".to_owned(),
            Self::SocialOnly => "social_only".to_owned(),
            Self::NoWayIn => "no_way_in".to_owned(),
            Self::Hash(_) => "password".to_owned(),
            Self::Unread(algorithm) => format!("password:{algorithm}"),
        }
    }
}

/// How many of `members`, the ones who move, hold each kind of login.
///
/// # Errors
/// One comes without a password for a reason the contract does not take (`logins.without_password`): they would be made
/// with no way in, and nobody would know.
pub fn counted<'a>(
    members: impl Iterator<Item = &'a OldLogin>,
    contract: &Value,
) -> anyhow::Result<BTreeMap<String, u64>> {
    let mut counts = BTreeMap::new();
    for login in members {
        *counts.entry(login.password.kind()).or_default() += 1;
    }
    let taken = contract["logins"]["without_password"]
        .as_array()
        .context("the import contract does not say who may come without a password")?;
    ensure!(
        counts
            .keys()
            .all(|kind| kind == "password" || taken.iter().any(|taken| taken == kind)),
        "old members whose password does not come, for a reason the contract does not take: {counts:?}"
    );
    Ok(counts)
}

/// Keycloak's `credential_data` (`PasswordCredentialData`).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cost {
    algorithm: String,
    hash_iterations: u32,
    #[serde(default)]
    additional_parameters: BTreeMap<String, Vec<String>>,
}

/// Keycloak's `secret_data` (`PasswordSecretData`).
#[derive(Deserialize)]
struct Secret {
    value: String,
    salt: String,
}

/// The password Keycloak keeps as `credential_data` and `secret_data`, as passwap (Zitadel's verifiers) writes it.
///
/// # Errors
/// They are not what Keycloak writes. The error names no value: serde's own would.
fn password(credential_data: &str, secret_data: &str) -> anyhow::Result<Password> {
    let unread = || anyhow!("an old password is not kept as Keycloak keeps one");
    let cost: Cost = serde_json::from_str(credential_data).map_err(|_| unread())?;
    let secret: Secret = serde_json::from_str(secret_data).map_err(|_| unread())?;
    let plain = |text: &str| -> anyhow::Result<String> {
        Ok(STANDARD_NO_PAD.encode(STANDARD.decode(text).map_err(|_| unread())?))
    };
    let (salt, value) = (plain(&secret.salt)?, plain(&secret.value)?);
    let parameter = |name: &str| {
        cost.additional_parameters
            .get(name)
            .and_then(|values| values.first())
            .map(String::as_str)
    };
    let rounds = cost.hash_iterations;
    let hash = match cost.algorithm.as_str() {
        // passlib's form: `.` where base64 has `+`.
        "pbkdf2" | "pbkdf2-sha256" | "pbkdf2-sha512" => Some(format!(
            "${}${rounds}${}${}",
            cost.algorithm,
            salt.replace('+', "."),
            value.replace('+', ".")
        )),
        "argon2" => match (
            parameter("type"),
            parameter("version"),
            parameter("memory").and_then(|memory| memory.parse::<u32>().ok()),
            parameter("parallelism").and_then(|threads| threads.parse::<u8>().ok()),
        ) {
            (Some(kind @ ("id" | "i")), Some("1.3"), Some(memory), Some(threads)) => Some(format!(
                "$argon2{kind}$v=19$m={memory},t={rounds},p={threads}${salt}${value}"
            )),
            _ => None,
        },
        _ => None,
    };
    Ok(hash
        .filter(|hash| hash.len() <= LONGEST_HASH)
        .map_or(Password::Unread(cost.algorithm), Password::Hash))
}

/// An old login's user id, whether it opens and has a social link, and its password's `credential_data` and
/// `secret_data`.
type LoginRow = (Uuid, bool, bool, Option<String>, Option<String>);

/// The logins of the members' realm (`logins.realm_name`), by their user id, which is the old member's.
///
/// # Errors
/// The copy cannot be read, or a password is not kept as Keycloak keeps one.
pub async fn read_logins(
    logins: &PgPool,
    contract: &Value,
) -> anyhow::Result<BTreeMap<Uuid, OldLogin>> {
    let realm = contract["logins"]["realm_name"]
        .as_str()
        .context("the import contract names no members' realm of the old login server")?;
    let rows: Vec<LoginRow> = sqlx::query_as(
        "SELECT e.id::uuid, e.enabled, EXISTS (SELECT FROM federated_identity f WHERE f.user_id = e.id), \
             c.credential_data, c.secret_data \
         FROM user_entity e JOIN realm r ON r.id = e.realm_id \
         LEFT JOIN credential c ON c.user_id = e.id AND c.type = 'password' \
         WHERE r.name = $1",
    )
    .bind(realm)
    .fetch_all(logins)
    .await
    .context("the old logins cannot be read")?;
    let mut found = BTreeMap::new();
    for (user_id, enabled, social, credential_data, secret_data) in rows {
        let password = match (credential_data, secret_data) {
            _ if !enabled => Password::Disabled,
            (Some(cost), Some(secret)) => password(&cost, &secret)?,
            _ if social => Password::SocialOnly,
            _ => Password::NoWayIn,
        };
        found.insert(user_id, OldLogin { password });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{
        matchers::{body_json, method, path},
        Mock, MockServer, ResponseTemplate,
    };

    use super::{counted, password, OldLogin, Password};
    use crate::import::{Directory as _, ZitadelDirectory};

    const HASH: &str = "$pbkdf2$1$AAAA$AAAA";

    /// Whether a member with [`HASH`] is made, by a login server that gives `answer` to `body` and to nothing else.
    async fn made(answer: ResponseTemplate, body: serde_json::Value) -> anyhow::Result<bool> {
        let zitadel = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v2/users/human"))
            .and(body_json(body))
            .respond_with(answer)
            .expect(1)
            .mount(&zitadel)
            .await;
        ZitadelDirectory::new(
            zitadel.uri(),
            "accounts.example.com".to_owned(),
            "token".to_owned(),
            "organization".to_owned(),
        )?
        .ensure("1", Some(HASH))
        .await
    }

    /// All the login server may be told: a name, an e-mail or an old id here would stay in its events for good.
    fn told() -> serde_json::Value {
        json!({
            "userId": "1",
            "username": "1",
            "organization": { "orgId": "organization" },
            "profile": { "givenName": "회원", "familyName": "회원", "displayName": "회원" },
            "email": { "email": "1@no-email.invalid", "returnCode": {} },
            "hashedPassword": { "hash": HASH, "changeRequired": false },
        })
    }

    #[tokio::test]
    async fn the_login_server_is_told_a_number_and_the_old_password_and_nothing_of_the_person(
    ) -> anyhow::Result<()> {
        assert!(made(ResponseTemplate::new(201), told()).await?);
        Ok(())
    }

    #[tokio::test]
    async fn a_password_the_login_server_does_not_take_stops_the_run_and_says_why() {
        let refused = json!({ "code": 3, "message": "Errors.Hash.NotSupported (CRYPT-2xK7d)" });
        let answer = ResponseTemplate::new(400).set_body_json(refused);
        assert!(made(answer, told()).await.is_err_and(|error| {
            let said = format!("{error:#}");
            said.contains("identity.tf") && !said.contains(HASH)
        }));
    }

    #[test]
    fn a_member_without_a_password_stops_the_import_unless_the_contract_takes_the_reason(
    ) -> anyhow::Result<()> {
        let contract = json!({ "logins": { "without_password": ["social_only"] } });
        let count = |passwords: Vec<Password>| {
            let logins: Vec<OldLogin> = passwords
                .into_iter()
                .map(|password| OldLogin { password })
                .collect();
            counted(logins.iter(), &contract)
        };
        let held = || vec![Password::Hash(HASH.to_owned()), Password::SocialOnly];
        assert_eq!(
            count(held())?,
            [("password".to_owned(), 1), ("social_only".to_owned(), 1)].into()
        );
        for lost in [
            Password::NoLogin,
            Password::Disabled,
            Password::NoWayIn,
            Password::Unread("scrypt".to_owned()),
        ] {
            let kind = lost.kind();
            let mut members = held();
            members.push(lost);
            assert!(count(members).is_err_and(|error| {
                let said = error.to_string();
                said.contains(&kind) && !said.contains(HASH)
            }));
        }
        Ok(())
    }

    #[test]
    fn a_keycloak_password_is_written_as_zitadel_reads_it() -> anyhow::Result<()> {
        // Salt and hash of the bytes fb ef be ...: `+` and `/` and the padding are where the forms differ.
        let secret = r#"{"value":"++++//8=","salt":"++8=","additionalParameters":{}}"#;
        let pbkdf2 =
            r#"{"hashIterations":210000,"algorithm":"pbkdf2-sha512","additionalParameters":{}}"#;
        assert!(
            password(pbkdf2, secret)?
                == Password::Hash("$pbkdf2-sha512$210000$..8$....//8".to_owned())
        );
        let argon2 = r#"{"hashIterations":5,"algorithm":"argon2","additionalParameters":{"hashLength":["32"],
            "memory":["7168"],"type":["id"],"version":["1.3"],"parallelism":["1"]}}"#;
        assert!(
            password(argon2, secret)?
                == Password::Hash("$argon2id$v=19$m=7168,t=5,p=1$++8$++++//8".to_owned())
        );
        Ok(())
    }

    #[test]
    fn a_kind_zitadel_does_not_read_is_named_and_no_error_says_a_value() -> anyhow::Result<()> {
        let secret = r#"{"value":"AAAA","salt":"AAAA"}"#;
        assert!(
            password(r#"{"hashIterations":1,"algorithm":"scrypt"}"#, secret)?
                == Password::Unread("scrypt".to_owned())
        );
        for broken in [
            r#"{"value":5150,"salt":"AAAA"}"#,
            r#"{"value":"5150!","salt":"AAAA"}"#,
        ] {
            let Err(error) = password(r#"{"hashIterations":1,"algorithm":"pbkdf2"}"#, broken)
            else {
                anyhow::bail!("a hash that is none was taken");
            };
            assert!(!format!("{error:#}").contains("5150"));
        }
        Ok(())
    }
}
