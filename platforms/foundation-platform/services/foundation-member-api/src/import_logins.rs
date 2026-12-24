//! The old members' logins, from the copy of the old login server's (Keycloak's) database restored for the import.
//!
//! A password goes to Zitadel as the hash Keycloak kept, in the form Zitadel's verifiers read, so it opens as before;
//! Zitadel makes its own kind of it at the member's first sign-in. A hash is held by the run alone: no error, log line
//! or table names one.

use std::collections::BTreeMap;

use anyhow::{anyhow, Context};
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
    /// The e-mail the old login server confirmed, in lower case.
    pub confirmed_email: Option<String>,
    /// Their password, or why it does not come.
    pub password: Password,
}

/// An old password.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum Password {
    /// They had none: they signed in through another service, or never set one.
    #[default]
    None,
    /// Its hash, as Zitadel reads it.
    Hash(String),
    /// Of a kind Zitadel does not read: the algorithm's name.
    Unread(String),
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

/// An old login's user id, confirmed e-mail, and its password's `credential_data` and `secret_data`.
type LoginRow = (Uuid, Option<String>, Option<String>, Option<String>);

/// The logins of `realm` that open, by their user id, which is the old member's.
///
/// # Errors
/// The copy cannot be read, or a password is not kept as Keycloak keeps one.
pub async fn read_logins(
    logins: &PgPool,
    contract: &Value,
) -> anyhow::Result<BTreeMap<Uuid, OldLogin>> {
    let realm = contract["realms"]["members"]
        .as_str()
        .context("the import contract names no members' realm")?;
    let rows: Vec<LoginRow> = sqlx::query_as(
        "SELECT e.id::uuid, CASE WHEN e.email_verified THEN lower(nullif(btrim(e.email), '')) END, \
                c.credential_data, c.secret_data \
         FROM user_entity e JOIN realm r ON r.id = e.realm_id \
         LEFT JOIN credential c ON c.user_id = e.id AND c.type = 'password' \
         WHERE r.name = $1 AND e.enabled",
    )
    .bind(realm)
    .fetch_all(logins)
    .await
    .context("the old logins cannot be read")?;
    let mut found = BTreeMap::new();
    for (user_id, confirmed_email, credential_data, secret_data) in rows {
        let password = match (credential_data, secret_data) {
            (Some(cost), Some(secret)) => password(&cost, &secret)?,
            _ => Password::None,
        };
        found.insert(
            user_id,
            OldLogin {
                confirmed_email,
                password,
            },
        );
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{
        matchers::{body_partial_json, method, path},
        Mock, MockServer, ResponseTemplate,
    };

    use super::{password, OldLogin, Password};
    use crate::import::{Directory as _, OldMember, ZitadelDirectory};

    fn member() -> OldMember {
        OldMember {
            user_id: uuid::Uuid::from_u128(1),
            active: true,
            name: None,
            email: Some("Member@example.com".to_owned()),
            phone: None,
            ci: None,
            last_active: None,
            login: OldLogin {
                confirmed_email: Some("member@example.com".to_owned()),
                password: Password::Hash("$pbkdf2$1$AAAA$AAAA".to_owned()),
            },
        }
    }

    async fn directory(
        answer: ResponseTemplate,
        body: serde_json::Value,
    ) -> (MockServer, anyhow::Result<bool>) {
        let zitadel = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v2/users/human"))
            .and(body_partial_json(body))
            .respond_with(answer)
            .expect(1)
            .mount(&zitadel)
            .await;
        let url = zitadel.uri();
        let made = async {
            ZitadelDirectory::new(
                url,
                "accounts.example.com".to_owned(),
                "token".to_owned(),
                "organization".to_owned(),
                "import".to_owned(),
            )?
            .ensure("1", &member(), Some("Member@example.com"))
            .await
        }
        .await;
        (zitadel, made)
    }

    #[tokio::test]
    async fn a_member_is_made_with_their_password_and_the_email_they_confirmed(
    ) -> anyhow::Result<()> {
        let (_zitadel, made) = directory(
            ResponseTemplate::new(201),
            json!({
                "email": { "email": "Member@example.com", "isVerified": true },
                "hashedPassword": { "hash": "$pbkdf2$1$AAAA$AAAA", "changeRequired": false }
            }),
        )
        .await;
        assert!(made?);
        Ok(())
    }

    #[tokio::test]
    async fn a_password_the_login_server_does_not_take_stops_the_run() {
        // Not taken for a refused e-mail, which would make every member without their e-mail.
        let refused = json!({ "code": 3, "message": "Errors.Hash.NotSupported (CRYPT-2xK7d)" });
        let (_zitadel, made) =
            directory(ResponseTemplate::new(400).set_body_json(refused), json!({})).await;
        assert!(made.is_err());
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
