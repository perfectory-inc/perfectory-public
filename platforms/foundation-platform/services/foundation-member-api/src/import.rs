//! The old Gongzzang's members, into the member store and Zitadel.
//!
//! One-off, run again at will before launch (one-off: 옛 공짱 회원 이전 완료), from the copy of the old database
//! restored for the run (`config/gongzzang-member-import.contract.json`).
//!
//! Each active old member becomes a Zitadel user whose id is the old user id's digits (so a second run finds the same
//! user, and the erasure run takes it as a subject), with the password and the confirmed e-mail of their old login (see
//! [`crate::import_logins`]), so they sign in as before and get no mail; an e-mail the old login never confirmed is
//! confirmed at the first sign-in. A user already there keeps the password they have. In the store they become a person with a sealed contact and the HMAC of their CI.
//! One person (one CI) is one member, their other accounts kept as merged into it; an e-mail is one member's, and another who gave it goes without (see [`settle`]).
//! Consents are not moved: the sign-up asks again. Their offices follow without verifying again (see
//! [`import_offices`]), the old listings they wrote become theirs (see [`crate::import_listings`]), and their document
//! photos come too (see [`crate::import_documents`]). A later run appends what changed, and records a leaving
//! (in the erasure ledger first, as `DELETE /v1/members/me` does) for a member the old service no longer holds as
//! active. Then every member is read back and compared with the copy. Only counts leave the command.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::{bail, ensure, Context};
use async_trait::async_trait;
use base64::Engine as _;
use catalog_application::verify_real_estate_broker::BrokerRegister;
use catalog_domain::real_estate_broker::{name_key, name_keys, BrokerVerifyQuery};
use chrono::{DateTime, Utc};
use foundation_shared_kernel::settings::non_blank;
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    business::{self, BusinessStatus, NtsRegistry, Registered, NTS_VALIDATE_URL},
    erasure::{self, ErasureLedger},
    import_logins::{OldLogin, Password},
    office::{ineligible, role},
    papers::{open::Opener, Papers, S3Papers},
    roster::PgRealEstateBrokerRoster,
    vault::{phone_digits, Vault},
    Queries,
};

/// The one definition of what the import reads and what it drops.
pub const CONTRACT: &str = include_str!("../../../config/gongzzang-member-import.contract.json");

/// One old member, as the copy holds them. No `Debug`: the values are personal.
pub struct OldMember {
    /// The old service's user id.
    pub user_id: Uuid,
    /// Whether the old service holds them as a member.
    pub active: bool,
    /// The name their identity verification returned, else the name they gave.
    pub name: Option<String>,
    /// Their e-mail, their sign-in.
    pub email: Option<String>,
    /// The phone their identity verification confirmed.
    pub phone: Option<String>,
    /// The CI their identity verification returned, and when.
    pub ci: Option<(String, DateTime<Utc>)>,
    /// When the old service last changed them: whose record is newest among one person's.
    pub last_active: Option<DateTime<Utc>>,
    /// Their old login.
    pub login: OldLogin,
}

/// The domain of the e-mail Zitadel is given for a member made without one (it requires one): reserved, never
/// delivered (RFC 2606), and unverified; the member confirms their own at their first sign-in.
pub const NO_EMAIL_DOMAIN: &str = "no-email.invalid";

/// Where an old member signs in: a Zitadel user.
#[async_trait]
pub trait Directory: Send + Sync {
    /// Makes the user `user_id` for `member` with `email`, or with none, unless it is there. `Ok(false)` when Zitadel
    /// holds the e-mail for another user or refuses it; never for no e-mail.
    async fn ensure(
        &self,
        user_id: &str,
        member: &OldMember,
        email: Option<&str>,
    ) -> anyhow::Result<bool>;
}

/// The Zitadel subject of the old user `user_id`: its 128 bits in decimal, digits as Zitadel's own ids are.
#[must_use]
pub fn subject(user_id: Uuid) -> String {
    user_id.as_u128().to_string()
}

/// A name as Zitadel's profile takes it: a family and a given name, neither empty (Korean names lead with the family).
fn profile_names(name: &str) -> (String, String) {
    let mut chars = name.chars();
    let family: String = chars.next().map(String::from).unwrap_or_default();
    let given: String = chars.collect::<String>().trim().to_owned();
    let given = if given.is_empty() {
        family.clone()
    } else {
        given
    };
    (family, given)
}

/// Zitadel's user service, reached as the task's own Zitadel (`ZITADEL_URL`) under the issuer's host.
pub struct ZitadelDirectory {
    api: crate::zitadel::Api,
    organization: String,
    source: String,
}

impl ZitadelDirectory {
    /// The directory at `url`, found by its issuer `issuer_host`, writing into `organization` with `token`, each user
    /// marked with the metadata `source`.
    ///
    /// # Errors
    /// The HTTP client cannot be built.
    pub fn new(
        url: String,
        issuer_host: String,
        token: String,
        organization: String,
        source: String,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            api: crate::zitadel::Api::new(url, issuer_host, token)?,
            organization,
            source,
        })
    }
}

#[async_trait]
impl Directory for ZitadelDirectory {
    async fn ensure(
        &self,
        user_id: &str,
        member: &OldMember,
        email: Option<&str>,
    ) -> anyhow::Result<bool> {
        let name = member.name.clone().unwrap_or_else(|| {
            email
                .and_then(|email| email.split('@').next())
                .unwrap_or("회원")
                .to_owned()
        });
        let (family, given) = profile_names(&name);
        // Without an e-mail the sign-in name is the id, and the e-mail one that goes nowhere.
        let (username, address) = email.map_or_else(
            || (user_id.to_owned(), format!("{user_id}@{NO_EMAIL_DOMAIN}")),
            |email| (email.to_owned(), email.to_owned()),
        );
        let encode = |value: &str| base64::engine::general_purpose::STANDARD.encode(value);
        let confirmed =
            email.is_some() && email.map(str::to_lowercase) == member.login.confirmed_email;
        let mut body = json!({
            "userId": user_id,
            "username": username,
            "organization": { "orgId": self.organization },
            "profile": { "givenName": given, "familyName": family, "displayName": name },
            "email": { "email": address },
            "metadata": [
                { "key": "source", "value": encode(&self.source) },
                { "key": "gongzzang_user", "value": encode(&member.user_id.to_string()) },
            ],
        });
        if confirmed {
            body["email"]["isVerified"] = json!(true);
        } else {
            // The code comes back to us and is dropped: no mail goes out until the member signs in.
            body["email"]["returnCode"] = json!({});
        }
        if let Password::Hash(hash) = &member.login.password {
            body["hashedPassword"] = json!({ "hash": hash, "changeRequired": false });
        }
        let response = self
            .api
            .request(reqwest::Method::POST, "/v2/users/human")
            .json(&body)
            .send()
            .await
            .context("Zitadel did not answer AddHumanUser")?;
        match response.status().as_u16() {
            200 | 201 => Ok(true),
            // The id or the e-mail is taken: ours from an earlier run when the id answers, else someone else's.
            409 => {
                let found = self
                    .api
                    .request(reqwest::Method::GET, &format!("/v2/users/{user_id}"))
                    .send()
                    .await
                    .context("Zitadel did not answer GetUserByID")?;
                match found.status().as_u16() {
                    200 => Ok(true),
                    404 if email.is_some() => Ok(false),
                    status => bail!("Zitadel refused GetUserByID: HTTP {status}"),
                }
            }
            400 => {
                // Every refusal of a hash is Zitadel's crypto package's, whose ids begin so (internal/crypto/passwap.go,
                // v4.23.2): a verifier or a limit of the login server's own settings, which the next member would meet too.
                ensure!(
                    !response.text().await?.contains("CRYPT-"),
                    "Zitadel does not take an old password's form: its verifiers or their limits (identity.tf)"
                );
                ensure!(email.is_some(), "Zitadel refused AddHumanUser: HTTP 400");
                Ok(false)
            }
            status => bail!("Zitadel refused AddHumanUser: HTTP {status}"),
        }
    }
}

/// The counts of a run.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Report {
    /// Members made this run.
    pub imported: u64,
    /// Members whose contact or CI this run appended to.
    pub changed: u64,
    /// Members the run found as they were.
    pub unchanged: u64,
    /// Members the old service no longer holds as active, whose leaving this run recorded.
    pub left: u64,
    /// Old users who are another's same person by their CI: not made, their record is the newest one's member.
    pub merged: u64,
    /// Members held without the e-mail the copy gives (another member's, or someone else's in Zitadel): they confirm
    /// one at their first sign-in.
    pub email_dropped: u64,
    /// Old members not made, by why.
    pub skipped: BTreeMap<String, u64>,
    /// Members read back and found as the copy holds them.
    pub compared: u64,
    /// Of the members made this run, those whose old password came with them.
    pub passwords: u64,
    /// Members held without a CI (the old service never verified them): they verify once at their next sign-in.
    pub no_ci: u64,
    /// Office memberships of brokers this run added, by the roster.
    pub brokerages: u64,
    /// Business memberships of 대표 this run added, by the tax office's standing.
    pub businesses: u64,
    /// Old document files this run kept, their numbers painted over.
    pub documents: u64,
    /// Of them, those that showed a whole resident registration number.
    pub numbers_painted: u64,
    /// Of them, those staff must paint themselves.
    pub waiting_for_staff: u64,
    /// What reading the imported business certificates came to.
    pub certificates: crate::certificate::ImportedReading,
    /// What giving the old listings their owners came to.
    pub listings: crate::import_listings::Owners,
}

/// The import's settings.
#[derive(clap::Args)]
pub struct ImportSettings {
    /// The restored copy of the old Gongzzang database (its members' database).
    #[arg(long = "source-database-url", env = "FOUNDATION_PLATFORM_MEMBER_IMPORT_SOURCE_DATABASE_URL", value_parser = non_blank)]
    pub source_database_url: String,
    /// The restored copy of the old login server's (Keycloak's) database.
    #[arg(long = "logins-database-url", env = "FOUNDATION_PLATFORM_MEMBER_IMPORT_LOGINS_DATABASE_URL", value_parser = non_blank)]
    pub logins_database_url: String,
    /// The member store, as the import's role.
    #[arg(long = "database-url", env = "FOUNDATION_PLATFORM_MEMBER_IMPORT_DATABASE_URL", value_parser = non_blank)]
    pub database_url: String,
    /// The task's own Zitadel.
    #[arg(long = "zitadel-url", env = "ZITADEL_URL", value_parser = non_blank)]
    pub zitadel_url: String,
    /// The issuer's host, by which Zitadel finds its instance.
    #[arg(long = "issuer-host", env = "ISSUER_HOST", value_parser = non_blank)]
    pub issuer_host: String,
    /// The import's machine user's token (its organization's user manager only).
    #[arg(long = "zitadel-token", env = "ZITADEL_TOKEN", value_parser = non_blank)]
    pub zitadel_token: String,
    /// The organization members sign in to.
    #[arg(long = "organization", env = "ZITADEL_ORGANIZATION", value_parser = non_blank)]
    pub organization: String,
    /// The KMS key that seals a contact.
    #[arg(long = "contact-key", env = foundation_shared_kernel::settings::names::MEMBER_API_CONTACT_KEY, value_parser = non_blank)]
    pub contact_key: String,
    /// Each member's data key, wrapped, outside every database backup (`s3://<bucket>/<prefix>/`).
    #[arg(long = "contact-keys", env = foundation_shared_kernel::settings::names::MEMBER_API_CONTACT_KEYS, value_parser = non_blank)]
    pub contact_keys: String,
    /// The members' papers (`s3://<bucket>/<prefix>/`).
    #[arg(long = "papers", env = foundation_shared_kernel::settings::names::MEMBER_API_PAPERS, value_parser = non_blank)]
    pub papers: String,
    /// The KMS key that makes a phone's and a CI's HMAC.
    #[arg(long = "lookup-key", env = foundation_shared_kernel::settings::names::MEMBER_API_LOOKUP_KEY, value_parser = non_blank)]
    pub lookup_key: String,
    /// The erasure ledger (`s3://<bucket>/<requests prefix>`).
    #[arg(long = "erasure-ledger", env = foundation_shared_kernel::settings::names::MEMBER_API_ERASURE_LEDGER, value_parser = non_blank)]
    pub erasure_ledger: String,
    /// The data.go.kr service key the tax office's standing of an old business is asked with.
    #[arg(long = "data-go-kr-service-key", env = "DATA_GO_KR_SERVICE_KEY", hide_env_values = true, value_parser = non_blank)]
    pub data_go_kr_service_key: String,
}

/// The contract.
///
/// # Errors
/// The contract is not JSON.
pub fn contract() -> anyhow::Result<Value> {
    serde_json::from_str(CONTRACT)
        .context("config/gongzzang-member-import.contract.json is not JSON")
}

fn names(value: &Value) -> BTreeSet<String> {
    value
        .as_array()
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Fails unless each table the contract reads has exactly the columns it maps or drops: a column the old service
/// added is read by nobody and dropped by nobody until the contract says which.
///
/// # Errors
/// A column differs, or the copy cannot be read.
pub async fn check_columns(source: &PgPool, contract: &Value) -> anyhow::Result<()> {
    let tables = contract["tables"]
        .as_object()
        .context("the import contract names no tables")?;
    for (table, columns) in tables {
        let (schema, name) = table
            .split_once('.')
            .context("a contract table is not schema.table")?;
        let found: BTreeSet<String> = sqlx::query_scalar(
            "SELECT column_name::text FROM information_schema.columns WHERE table_schema = $1 AND table_name = $2",
        )
        .bind(schema)
        .bind(name)
        .fetch_all(source)
        .await?
        .into_iter()
        .collect();
        let declared: BTreeSet<String> = &names(&columns["mapped"]) | &names(&columns["dropped"]);
        ensure!(
            found == declared,
            "{table}: the copy has columns the contract does not name ({:?}) or lacks ones it does ({:?})",
            found.difference(&declared).collect::<Vec<_>>(),
            declared.difference(&found).collect::<Vec<_>>()
        );
    }
    Ok(())
}

/// An old user's id, whether active, name, email, phone, CI, when verified and when they last agreed to marketing.
type OldRow = (
    Uuid,
    bool,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
);

/// The old members, each with their newest verification. Fails on a terms type or a realm the contract does not
/// name.
///
/// # Errors
/// A terms type is not sorted, or the copy cannot be read.
pub async fn read_members(source: &PgPool, contract: &Value) -> anyhow::Result<Vec<OldMember>> {
    let known = names(&contract["terms_types"]["not_moved"]);
    let types: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT type FROM gz_core.terms_version ORDER BY 1")
            .fetch_all(source)
            .await?;
    let unknown: Vec<&String> = types.iter().filter(|kind| !known.contains(*kind)).collect();
    ensure!(
        unknown.is_empty(),
        "terms types the import contract does not sort: {unknown:?}"
    );
    // The old users table holds the staff (their own realm) beside the members: only the members' realm moves.
    let member_realm = contract["realms"]["members"]
        .as_str()
        .context("the import contract names no members' realm")?;
    let sorted = &names(&contract["realms"]["staff"]) | &BTreeSet::from([member_realm.to_owned()]);
    let realms: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT realm FROM gz_core.users WHERE realm IS NOT NULL ORDER BY 1",
    )
    .fetch_all(source)
    .await?;
    let unsorted: Vec<&String> = realms
        .iter()
        .filter(|realm| !sorted.contains(*realm))
        .collect();
    ensure!(
        unsorted.is_empty(),
        "realms the import contract does not sort: {unsorted:?}"
    );
    let rows: Vec<OldRow> =
        sqlx::query_as(
            "SELECT u.id, u.active, coalesce(nullif(btrim(v.verified_name), ''), \
                    nullif(btrim(coalesce(u.last_name, '') || coalesce(u.first_name, '')), '')), \
                    nullif(btrim(u.email_address), ''), nullif(btrim(v.phone_number), ''), nullif(btrim(v.ci), ''), \
                    v.verified_at, u.last_modified_at \
             FROM gz_core.users u \
             LEFT JOIN LATERAL (SELECT * FROM gz_core.user_pass_verification p WHERE p.user_id = u.id \
                                ORDER BY p.version DESC LIMIT 1) v ON true \
             WHERE u.realm = $1 \
             ORDER BY u.id",
        )
        .bind(member_realm)
        .fetch_all(source)
        .await?;
    Ok(rows
        .into_iter()
        .map(
            |(user_id, active, name, email, phone, ci, verified_at, last_active)| OldMember {
                user_id,
                active,
                name,
                email,
                phone: phone.filter(|phone| !phone_digits(phone).is_empty()),
                ci: ci.zip(verified_at),
                last_active,
                login: OldLogin::default(),
            },
        )
        .collect())
}

/// A contact's values as the store holds them, opened.
#[derive(PartialEq, Eq)]
struct Contact {
    name: Option<String>,
    email: Option<String>,
    phone: Option<String>,
}

impl Contact {
    fn of(member: &OldMember, email: Option<&str>) -> Self {
        Self {
            name: member.name.clone(),
            email: email.map(str::to_owned),
            phone: member.phone.clone(),
        }
    }
}

/// Settles who is whom before anything is written. Each person (one CI) is one member: the user already made, else
/// the most recently active, else the first by id; the others are merged into it, not made. Each e-mail is one
/// member's, chosen the same way; the others are made without it. The active members to make or follow, how many
/// merged, and the user ids whose e-mail goes.
fn settle<'a>(
    members: &'a [OldMember],
    made: &BTreeMap<Uuid, Uuid>,
) -> (Vec<&'a OldMember>, u64, BTreeSet<Uuid>) {
    let mut ranked: Vec<&OldMember> = members.iter().filter(|member| member.active).collect();
    ranked.sort_by_key(|member| {
        (
            !made.contains_key(&member.user_id),
            std::cmp::Reverse(member.last_active),
            member.user_id,
        )
    });
    let (mut people, mut merged) = (BTreeSet::new(), 0);
    let kept: Vec<&OldMember> = ranked
        .into_iter()
        .filter(|member| match &member.ci {
            Some((ci, _)) if !people.insert(ci.as_str()) => {
                merged += 1;
                false
            }
            _ => true,
        })
        .collect();
    let mut emails = BTreeSet::new();
    let dropped = kept
        .iter()
        .filter(|member| {
            member
                .email
                .as_deref()
                .is_some_and(|email| !emails.insert(email.to_lowercase()))
        })
        .map(|member| member.user_id)
        .collect();
    (kept, merged, dropped)
}

async fn seal(
    vault: &dyn Vault,
    member_id: Uuid,
    column: &str,
    contact_id: Uuid,
    value: Option<&String>,
) -> anyhow::Result<Option<Vec<u8>>> {
    match value {
        Some(value) => Ok(Some(
            vault.seal(member_id, column, contact_id, value).await?,
        )),
        None => Ok(None),
    }
}

async fn open(
    vault: &dyn Vault,
    member_id: Uuid,
    column: &str,
    contact_id: Uuid,
    sealed: Option<Vec<u8>>,
) -> anyhow::Result<Option<String>> {
    match sealed {
        Some(sealed) => Ok(Some(
            vault.open(member_id, column, contact_id, &sealed).await?,
        )),
        None => Ok(None),
    }
}

/// Appends version `version` of `contact_id` for `member_id` with `contact`'s values.
async fn write_contact(
    tx: &mut PgConnection,
    vault: &dyn Vault,
    member_id: Uuid,
    contact_id: Uuid,
    version: i32,
    contact: &Contact,
) -> anyhow::Result<()> {
    let lookup = match &contact.phone {
        Some(phone) => Some(vault.lookup(phone).await?),
        None => None,
    };
    sqlx::query(
        "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone, phone_lookup) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(contact_id)
    .bind(version)
    .bind(member_id)
    .bind(seal(vault, member_id, "name", contact_id, contact.name.as_ref()).await?)
    .bind(seal(vault, member_id, "email", contact_id, contact.email.as_ref()).await?)
    .bind(seal(vault, member_id, "phone", contact_id, contact.phone.as_ref()).await?)
    .bind(lookup)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// The member's current contact: its id, version and values.
/// A contact's id, version and sealed name, email and phone.
type ContactRow = (Uuid, i32, Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>);

async fn current_contact(
    tx: &mut PgConnection,
    vault: &dyn Vault,
    member_id: Uuid,
) -> anyhow::Result<Option<(Uuid, i32, Contact)>> {
    let row: Option<ContactRow> = sqlx::query_as(
        "SELECT c.contact_id, c.version, c.name, c.email, c.phone FROM member.member_current v \
         JOIN member.contact_current c ON c.contact_id = v.contact_id WHERE v.member_id = $1",
    )
    .bind(member_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((contact_id, version, name, email, phone)) = row else {
        return Ok(None);
    };
    let contact = Contact {
        name: open(vault, member_id, "name", contact_id, name).await?,
        email: open(vault, member_id, "email", contact_id, email).await?,
        phone: open(vault, member_id, "phone", contact_id, phone).await?,
    };
    Ok(Some((contact_id, version, contact)))
}

/// Writes the CI's HMAC the member lacks; whether it wrote it.
async fn write_verification(
    tx: &mut PgConnection,
    vault: &dyn Vault,
    member_id: Uuid,
    member: &OldMember,
) -> anyhow::Result<bool> {
    let Some((ci, verified_at)) = &member.ci else {
        return Ok(false);
    };
    Ok(sqlx::query(
            "INSERT INTO member.identity_verification (member_id, ci_hmac, verified_at) VALUES ($1, $2, $3) \
             ON CONFLICT (member_id) DO NOTHING",
        )
        .bind(member_id)
        .bind(vault.identity(ci).await?)
        .bind(verified_at)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        > 0)
}

/// Whether a member already holds `member`'s CI (one who left and is not erased yet, say).
async fn held(pool: &PgPool, vault: &dyn Vault, member: &OldMember) -> anyhow::Result<bool> {
    let Some((ci, _)) = &member.ci else {
        return Ok(false);
    };
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.identity_verification WHERE ci_hmac = $1)",
    )
    .bind(vault.identity(ci).await?)
    .fetch_one(pool)
    .await?)
}

pub(crate) async fn audit(
    tx: &mut PgConnection,
    member_id: Uuid,
    operation: &str,
    after: &Value,
) -> sqlx::Result<()> {
    let event_id = Uuid::now_v7();
    sqlx::query(
        "SELECT member.audit($1, now(), 'member_import', $2, 'member.import', $3, 'system', NULL, 'import', \
         NULL, false, NULL, 'member', $4, NULL, $5, NULL, NULL, NULL, 'succeeded', NULL, NULL)",
    )
    .bind(event_id)
    .bind(event_id.to_string())
    .bind(operation)
    .bind(member_id.to_string())
    .bind(after)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Makes `member` with the Zitadel subject `sub` and `email`: the member, its import marker, its first contact and
/// version, its CI, and the audit row.
async fn create(
    tx: &mut PgConnection,
    vault: &dyn Vault,
    member: &OldMember,
    email: Option<&str>,
    sub: &str,
) -> anyhow::Result<()> {
    let (member_id, contact_id) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
        .bind(member_id)
        .bind(sub)
        .execute(&mut *tx)
        .await
        .context("a member could not be made")?;
    sqlx::query(
        "INSERT INTO member.gongzzang_import (gongzzang_user_id, member_id) VALUES ($1, $2)",
    )
    .bind(member.user_id)
    .bind(member_id)
    .execute(&mut *tx)
    .await?;
    write_contact(
        tx,
        vault,
        member_id,
        contact_id,
        1,
        &Contact::of(member, email),
    )
    .await?;
    sqlx::query("INSERT INTO member.member_version (member_id, version, kind, contact_id) VALUES ($1, 1, 'person', $2)")
            .bind(member_id)
            .bind(contact_id)
            .execute(&mut *tx)
            .await?;
    write_verification(tx, vault, member_id, member).await?;
    audit(tx, member_id, "create", &json!({ "imported": true })).await?;
    Ok(())
}

/// Imports `members`: makes the new ones, appends what changed, records the leavings, and reads each back.
///
/// # Errors
/// Zitadel, the vault, the ledger or the store fails, or a member reads back otherwise than the copy holds them.
pub async fn import(
    pool: &PgPool,
    vault: &dyn Vault,
    directory: &dyn Directory,
    ledger: &dyn ErasureLedger,
    members: &[OldMember],
) -> anyhow::Result<Report> {
    let mut report = Report::default();
    let made = made_members(pool).await?;
    let left = left_members(pool).await?;
    let (kept, merged, mut emailless) = settle(members, &made);
    report.merged = merged;
    for member in kept {
        // A member who left is erased or being erased: nothing of them is written again, not even their Zitadel user.
        if left.contains(&member.user_id) {
            *report.skipped.entry("left".to_owned()).or_default() += 1;
            continue;
        }
        // A person a member already holds by their CI is not made twice.
        if !made.contains_key(&member.user_id) && held(pool, vault, member).await? {
            report.merged += 1;
            continue;
        }
        let sub = subject(member.user_id);
        let mut email = member
            .email
            .as_deref()
            .filter(|_| !emailless.contains(&member.user_id));
        if !directory.ensure(&sub, member, email).await? {
            // Zitadel holds the e-mail for someone else, or refuses it: the member is made without it.
            emailless.insert(member.user_id);
            email = None;
            ensure!(
                directory.ensure(&sub, member, None).await?,
                "Zitadel refused user {sub} without an e-mail"
            );
        }
        let mut tx = pool.begin().await?;
        let changed = if let Some(&member_id) = made.get(&member.user_id) {
            let mut changed = false;
            if let Some((contact_id, version, contact)) =
                current_contact(&mut tx, vault, member_id).await?
            {
                // An e-mail once dropped stays so: the member confirms their own at sign-in.
                let wanted = Contact::of(member, email.filter(|_| contact.email.is_some()));
                if contact != wanted {
                    write_contact(&mut tx, vault, member_id, contact_id, version + 1, &wanted)
                        .await?;
                    changed = true;
                }
            }
            changed |= write_verification(&mut tx, vault, member_id, member).await?;
            if changed {
                audit(&mut tx, member_id, "modify", &json!({ "changed": true })).await?;
                report.changed += 1;
            } else {
                report.unchanged += 1;
            }
            changed
        } else {
            create(&mut tx, vault, member, email, &sub).await?;
            report.imported += 1;
            match &member.login.password {
                Password::Hash(_) => report.passwords += 1,
                Password::None => {}
                Password::Unread(kind) => skip(&mut report, &format!("password:{kind}")),
            }
            true
        };
        tx.commit().await?;
        tracing::debug!(changed, "an old member imported");
    }
    keep_merged(pool, vault, members).await?;
    let staying = staying_members(pool, members).await?;
    for &member_id in made.values() {
        if staying.contains(&member_id) {
            continue;
        }
        let mut tx = pool.begin().await?;
        // One who left and came back here is theirs to decide, not the old service's again.
        let left_once: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM member.member_version WHERE member_id = $1 AND left_at IS NOT NULL)",
        )
        .bind(member_id)
        .fetch_one(&mut *tx)
        .await?;
        if !left_once {
            if let Some(version) = erasure::leave_in(&mut tx, ledger, member_id).await? {
                audit(
                    &mut tx,
                    member_id,
                    "modify",
                    &json!({ "version": version, "left": true }),
                )
                .await?;
            }
            report.left += 1;
        }
        tx.commit().await?;
    }
    (report.compared, report.email_dropped, report.no_ci) = compare(pool, vault, members).await?;
    Ok(report)
}

/// Keeps each active account the run did not make, of a person who is a member by their CI, as merged into them.
async fn keep_merged(
    pool: &PgPool,
    vault: &dyn Vault,
    members: &[OldMember],
) -> anyhow::Result<()> {
    let made = made_members(pool).await?;
    for member in members {
        let Some((ci, _)) = &member.ci else { continue };
        if !member.active || made.contains_key(&member.user_id) {
            continue;
        }
        sqlx::query(
            "INSERT INTO member.gongzzang_import (gongzzang_user_id, member_id, merged) \
             SELECT $1, v.member_id, true FROM member.identity_verification v \
             JOIN member.member_current c USING (member_id) WHERE v.ci_hmac = $2 AND c.left_at IS NULL \
             ON CONFLICT DO NOTHING",
        )
        .bind(member.user_id)
        .bind(vault.identity(ci).await?)
        .execute(pool)
        .await?;
    }
    Ok(())
}

/// The members of whose old accounts, merged ones too, the old service holds one as active: the others leave.
async fn staying_members(pool: &PgPool, members: &[OldMember]) -> sqlx::Result<BTreeSet<Uuid>> {
    let active: Vec<Uuid> = members
        .iter()
        .filter(|member| member.active)
        .map(|member| member.user_id)
        .collect();
    Ok(sqlx::query_scalar(
        "SELECT member_id FROM member.gongzzang_import WHERE gongzzang_user_id = ANY($1)",
    )
    .bind(active)
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect())
}

/// The members the import made, by the old user id each was made for.
pub(crate) async fn made_members(pool: &PgPool) -> sqlx::Result<BTreeMap<Uuid, Uuid>> {
    Ok(sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT gongzzang_user_id, member_id FROM member.gongzzang_import WHERE NOT merged",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect())
}

/// The old user ids of the members the import made who left since.
pub(crate) async fn left_members(pool: &PgPool) -> sqlx::Result<BTreeSet<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT g.gongzzang_user_id FROM member.gongzzang_import g \
         JOIN member.member_current c USING (member_id) WHERE NOT g.merged AND c.left_at IS NOT NULL",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect())
}

/// Reads every member the import made back and compares it with the copy: how many matched, and how many of them are
/// held without the copy's e-mail, and how many without a CI. Fails on the first that does not match, naming no value.
async fn compare(
    pool: &PgPool,
    vault: &dyn Vault,
    members: &[OldMember],
) -> anyhow::Result<(u64, u64, u64)> {
    let made = made_members(pool).await?;
    let left = left_members(pool).await?;
    let (mut compared, mut emailless, mut no_ci) = (0, 0, 0);
    let mut conn = pool.acquire().await?;
    for member in members.iter().filter(|member| member.active) {
        let Some(&member_id) = made.get(&member.user_id) else {
            continue;
        };
        if left.contains(&member.user_id) {
            continue;
        }
        let (_, _, contact) = current_contact(&mut conn, vault, member_id)
            .await?
            .with_context(|| format!("member {member_id} has no contact"))?;
        // Held with the copy's e-mail, or with none where it was dropped.
        let email = member.email.as_deref().filter(|_| contact.email.is_some());
        ensure!(
            contact == Contact::of(member, email),
            "member {member_id}'s contact reads back otherwise than the copy"
        );
        if email.is_none() && member.email.is_some() {
            emailless += 1;
        }
        if member.ci.is_none() {
            no_ci += 1;
        }
        if let Some((ci, _)) = &member.ci {
            let stored: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT ci_hmac FROM member.identity_verification WHERE member_id = $1",
            )
            .bind(member_id)
            .fetch_optional(&mut *conn)
            .await?;
            ensure!(
                stored == Some(vault.identity(ci).await?),
                "member {member_id}'s CI reads back otherwise than the copy"
            );
        }
        compared += 1;
    }
    Ok((compared, emailless, no_ci))
}

/// An old broker's place in an old office.
///
/// The office's registration number (중개사무소 등록번호) and the name their newest identity verification returned,
/// which is compared and never kept. No `Debug`: the name is personal.
pub struct OldBroker {
    /// The old service's user id.
    pub user_id: Uuid,
    /// The old office's registration number.
    pub registration_no: Option<String>,
    /// The name their newest identity verification returned.
    pub verified_name: Option<String>,
}

/// An old business the user registered.
///
/// Its number and 대표 as they gave them, whether the old service held it verified and open, and the name the user's
/// newest identity verification returned (compared, never kept).
pub struct OldBusiness {
    /// The old service's user id, of who registered it.
    pub user_id: Uuid,
    /// The business registration number as given.
    pub business_no: Option<String>,
    /// The 대표's name as given.
    pub representative_name: Option<String>,
    /// The name their newest identity verification returned.
    pub verified_name: Option<String>,
    /// The old service held the registration verified, and the business neither closed nor withdrawn.
    pub held: bool,
}

/// An old business as the copy holds it: who registered it, its number, its 대표, their verified name, whether held.
type OldBusinessRow = (Uuid, Option<String>, Option<String>, Option<String>, bool);

/// The old memberships the import reads.
#[derive(Default)]
pub struct OldOffices {
    /// Every old broker's place in an office.
    pub brokers: Vec<OldBroker>,
    /// Every business an old user registered.
    pub businesses: Vec<OldBusiness>,
}

/// The name the newest identity verification of the user in the column `$user` returned.
macro_rules! verified_name_of {
    ($user:literal) => {
        concat!(
            "(SELECT nullif(btrim(p.verified_name), '') FROM gz_core.user_pass_verification p WHERE p.user_id = ",
            $user,
            " ORDER BY p.version DESC LIMIT 1)"
        )
    };
}

/// The old brokers' places and the old businesses, as [`OldOffices`].
///
/// # Errors
/// The copy cannot be read.
pub async fn read_offices(source: &PgPool) -> anyhow::Result<OldOffices> {
    let brokers: Vec<(Uuid, Option<String>, Option<String>)> = sqlx::query_as(concat!(
        "SELECT m.user_id, nullif(btrim(o.broker_registration_number), ''), ",
        verified_name_of!("m.user_id"),
        " FROM gz_core.broker_office_member m JOIN gz_core.broker_office o ON o.id = m.broker_office_id \
         ORDER BY m.user_id, o.id"
    ))
    .fetch_all(source)
    .await?;
    let businesses: Vec<OldBusinessRow> = sqlx::query_as(concat!(
        "SELECT o.user_id, nullif(btrim(o.business_registration_number), ''), o.representative_name, ",
        verified_name_of!("o.user_id"),
        ", coalesce(o.business_registration_verified AND o.active, false) \
                    AND o.closed_at IS NULL AND o.withdrawn_at IS NULL \
             FROM gz_core.business_office o ORDER BY o.user_id, o.id"
    ))
    .fetch_all(source)
    .await?;
    Ok(OldOffices {
        brokers: brokers
            .into_iter()
            .map(|(user_id, registration_no, verified_name)| OldBroker {
                user_id,
                registration_no,
                verified_name,
            })
            .collect(),
        businesses: businesses
            .into_iter()
            .map(
                |(user_id, business_no, representative_name, verified_name, held)| OldBusiness {
                    user_id,
                    business_no,
                    representative_name,
                    verified_name,
                    held,
                },
            )
            .collect(),
    })
}

/// A business registration number's ten digits, or `None` when it has not ten.
pub(crate) fn business_digits(number: &str) -> Option<String> {
    let digits: String = number.chars().filter(char::is_ascii_digit).collect();
    (digits.len() == 10
        && number
            .chars()
            .all(|c| c.is_ascii_digit() || c == '-' || c.is_whitespace()))
    .then_some(digits)
}

pub(crate) fn skip(report: &mut Report, why: &str) {
    *report.skipped.entry(why.to_owned()).or_default() += 1;
}

/// Puts the members the import made, and who have not left, in their old offices without verifying again.
///
/// Owner 2026-12-21: a broker where the roster finds the name their old identity verification returned under the old
/// office's registration number, in the role the roster gives (a 중개보조원 too, as an invite code's join), when the
/// roster holds the office 영업중; a business's 대표 when the old service held the
/// business verified and open, their verified name is its 대표's and the tax office holds it open. Who was both is
/// left to staff. A member already active there is left as they are; anyone else is counted skipped by why, and
/// verifies as a new member does.
///
/// # Errors
/// The roster or the store cannot be read or written.
pub async fn import_offices(
    pool: &PgPool,
    roster: &dyn BrokerRegister,
    registry: &dyn BusinessStatus,
    offices: &OldOffices,
    report: &mut Report,
) -> anyhow::Result<()> {
    let made = made_members(pool).await?;
    let left = left_members(pool).await?;
    // Who was both a broker and a business owner is left to staff: which place is theirs is a judgement.
    let brokers: BTreeSet<Uuid> = offices
        .brokers
        .iter()
        .map(|broker| broker.user_id)
        .collect();
    let both: BTreeSet<Uuid> = offices
        .businesses
        .iter()
        .map(|business| business.user_id)
        .filter(|user_id| brokers.contains(user_id))
        .collect();
    let member = |user_id: &Uuid, report: &mut Report, kind: &str| {
        let found = made
            .get(user_id)
            .filter(|_| !left.contains(user_id))
            .copied();
        if found.is_none() {
            skip(report, &format!("{kind}:not_a_member"));
        } else if both.contains(user_id) {
            skip(report, &format!("{kind}:broker_and_business"));
            return None;
        }
        found
    };
    for broker in &offices.brokers {
        if let Some(member_id) = member(&broker.user_id, report, "broker") {
            match broker_office(pool, roster, member_id, broker).await? {
                Ok(()) => report.brokerages += 1,
                Err(why) => skip(report, why),
            }
        }
    }
    for old in &offices.businesses {
        if let Some(member_id) = member(&old.user_id, report, "business") {
            match business_office(pool, registry, member_id, old).await? {
                Ok(()) => report.businesses += 1,
                Err(why) => skip(report, why),
            }
        }
    }
    Ok(())
}

/// Puts `member_id` in the office where the roster finds `broker`, or why not.
async fn broker_office(
    pool: &PgPool,
    roster: &dyn BrokerRegister,
    member_id: Uuid,
    broker: &OldBroker,
) -> anyhow::Result<Result<(), &'static str>> {
    let Some(name) = broker.verified_name.as_deref() else {
        return Ok(Err("broker:no_identity"));
    };
    let Ok(query) = BrokerVerifyQuery::parse(name, None, broker.registration_no.as_deref()) else {
        return Ok(Err("broker:invalid_number"));
    };
    let found = roster
        .find(&query)
        .await
        .map_err(|error| anyhow::anyhow!(error.0))?;
    let Some((found, sigungu_code)) =
        found.and_then(|found| found.sigungu_code.clone().map(|code| (found, code)))
    else {
        return Ok(Err("broker:no_match"));
    };
    if ineligible(&found).is_some() {
        return Ok(Err("broker:office_not_open"));
    }
    let role = role(&found);
    let mut tx = pool.begin().await?;
    sqlx::query(
            "INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no) VALUES ($1, $2, $3) \
             ON CONFLICT (sigungu_code, registration_no) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(&sigungu_code)
        .bind(&found.registration_no)
        .execute(&mut *tx)
        .await?;
    let brokerage_id: Uuid = sqlx::query_scalar(
            "SELECT brokerage_id FROM member.brokerage WHERE sigungu_code = $1 AND registration_no = $2",
        )
        .bind(&sigungu_code)
        .bind(&found.registration_no)
        .fetch_one(&mut *tx)
        .await?;
    let now: Option<(i32, bool)> = sqlx::query_as(
            "SELECT version, active FROM member.brokerage_membership_current WHERE brokerage_id = $1 AND member_id = $2",
        )
        .bind(brokerage_id)
        .bind(member_id)
        .fetch_optional(&mut *tx)
        .await?;
    if now.is_some_and(|(_, active)| active) {
        return Ok(Err("broker:already_held"));
    }
    sqlx::query(
            "INSERT INTO member.brokerage_membership_version \
             (brokerage_id, member_id, version, role, active, pending, verified_by, verified_roster_member_id) \
             VALUES ($1, $2, $3, $4, true, false, 'gongzzang-import', $5)",
        )
        .bind(brokerage_id)
        .bind(member_id)
        .bind(now.map_or(1, |(version, _)| version + 1))
        .bind(role)
        .bind(found.roster_member_id)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        member_id,
        "create",
        &json!({ "brokerage_id": brokerage_id, "role": role }),
    )
    .await?;
    tx.commit().await?;
    Ok(Ok(()))
}

/// Puts `member_id` in `old` as its 대표 when the tax office holds it open, or why not.
async fn business_office(
    pool: &PgPool,
    registry: &dyn BusinessStatus,
    member_id: Uuid,
    old: &OldBusiness,
) -> anyhow::Result<Result<(), &'static str>> {
    if !old.held {
        return Ok(Err("business:not_verified_before"));
    }
    let representatives = old
        .representative_name
        .as_deref()
        .map(name_keys)
        .unwrap_or_default();
    let Some(verified) = old.verified_name.as_deref().and_then(name_key) else {
        return Ok(Err("business:no_identity"));
    };
    if representatives.is_empty() {
        return Ok(Err("business:no_identity"));
    }
    // A 공동대표 field names several: the person is one of them.
    if !representatives.contains(&verified) {
        return Ok(Err("business:not_representative"));
    }
    let Some(business_no) = old.business_no.as_deref().and_then(business_digits) else {
        return Ok(Err("business:invalid_number"));
    };
    let standing: Option<(i32, bool)> = sqlx::query_as(
            "SELECT s.version, s.active FROM member.business_membership_current s \
             JOIN member.business b USING (business_id) WHERE b.business_no = $1 AND s.member_id = $2",
        )
        .bind(&business_no)
        .bind(member_id)
        .fetch_optional(pool)
        .await?;
    if standing.is_some_and(|(_, active)| active) {
        return Ok(Err("business:already_held"));
    }
    match registry.status(&business_no).await {
        Ok(Registered::Open) => {}
        Ok(Registered::Suspended) => {
            return Ok(Err("business:suspended"));
        }
        Ok(Registered::Closed) => {
            return Ok(Err("business:closed"));
        }
        Ok(Registered::NoMatch) => {
            return Ok(Err("business:unregistered"));
        }
        Err(error) => {
            tracing::warn!(%error, "the tax office could not be asked of an old business");
            return Ok(Err("business:tax_office_unavailable"));
        }
    }
    let mut tx = pool.begin().await?;
    let business_id = business::business(&mut tx, &business_no).await?;
    sqlx::query(
            "INSERT INTO member.business_membership_version (business_id, member_id, version, active, verified_by) \
             VALUES ($1, $2, $3, true, 'gongzzang-import')",
        )
        .bind(business_id)
        .bind(member_id)
        .bind(standing.map_or(1, |(version, _)| version + 1))
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        member_id,
        "create",
        &json!({ "business_id": business_id }),
    )
    .await?;
    tx.commit().await?;
    Ok(Ok(()))
}

/// Runs `import-gongzzang`: checks the copy against the contract, reads it, imports the members, then their offices.
///
/// # Errors
/// The contract, the copy, Zitadel, the vault, the ledger or the store fails; see [`import`].
pub async fn run(settings: &ImportSettings) -> anyhow::Result<Report> {
    let contract = contract()?;
    let source = PgPoolOptions::new()
        .max_connections(1)
        .connect(&settings.source_database_url)
        .await
        .context("the restored copy does not connect")?;
    check_columns(&source, &contract).await?;
    let mut members = read_members(&source, &contract).await?;
    let offices = read_offices(&source).await?;
    let documents = crate::import_documents::read_documents(&source).await?;
    let listings = crate::import_listings::read_listings(&source).await?;
    source.close().await;
    let copy = PgPoolOptions::new()
        .max_connections(1)
        .connect(&settings.logins_database_url)
        .await
        .context("the restored copy of the old logins does not connect")?;
    let mut logins = crate::import_logins::read_logins(&copy, &contract).await?;
    copy.close().await;
    for member in &mut members {
        member.login = logins.remove(&member.user_id).unwrap_or_default();
    }
    let pool = PgPoolOptions::new()
        // A one-off task's share of the connection budget (database.connection_budget one_off).
        .max_connections(1)
        .connect(&settings.database_url)
        .await
        .context("the member store does not connect")?;
    let vault = crate::vault::KmsVault::new(
        settings.contact_key.clone(),
        settings.lookup_key.clone(),
        &settings.contact_keys,
    )
    .await?;
    let directory = ZitadelDirectory::new(
        settings.zitadel_url.clone(),
        settings.issuer_host.clone(),
        settings.zitadel_token.clone(),
        settings.organization.clone(),
        contract["zitadel"]["metadata_source"]
            .as_str()
            .context("the import contract names no zitadel.metadata_source")?
            .to_owned(),
    )?;
    let ledger = erasure::S3Ledger::new(&settings.erasure_ledger).await?;
    let mut report = import(&pool, &vault, &directory, &ledger, &members).await?;
    let roster = PgRealEstateBrokerRoster::new(pool.clone());
    let registry = NtsRegistry::new(NTS_VALIDATE_URL, settings.data_go_kr_service_key.clone())?;
    import_offices(&pool, &roster, &registry, &offices, &mut report).await?;
    report.listings = crate::import_listings::import_listings(&pool, &members, &listings).await?;
    let folders = crate::import_documents::DocumentFolders::of(&contract)?;
    let papers = Papers {
        store: Arc::new(S3Papers::new(&settings.papers).await?),
        opener: Opener::own()?,
        reader: Arc::new(crate::certificate::Textract::new().await),
    };
    let tools = crate::import_documents::Tools {
        papers: &papers,
        vault: &vault,
        registry: &registry,
        pages: Queries::from_contract(&crate::schema()?)?.document_pages,
    };
    crate::import_documents::import_documents(
        &pool,
        &tools,
        &crate::import_documents::S3OldFiles::new(&folders.url).await?,
        &folders,
        &documents,
        &mut report,
    )
    .await?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    fn old(n: u128, ci: &str, email: &str, day: u32) -> super::OldMember {
        super::OldMember {
            user_id: Uuid::from_u128(n),
            active: true,
            name: None,
            email: Some(email.to_owned()),
            phone: None,
            ci: Some((ci.to_owned(), chrono::DateTime::UNIX_EPOCH)),
            last_active: chrono::DateTime::from_timestamp(i64::from(day) * 86_400, 0),
            login: super::OldLogin::default(),
        }
    }

    #[test]
    fn a_business_number_has_ten_digits() {
        assert_eq!(
            super::business_digits("999-99-00001").as_deref(),
            Some("9999900001")
        );
        assert_eq!(
            super::business_digits(" 9999900001 ").as_deref(),
            Some("9999900001")
        );
        assert_eq!(super::business_digits("99999"), None);
        assert_eq!(super::business_digits("999-99-0000x1"), None);
    }

    #[test]
    fn one_person_is_one_member_and_an_email_one_members() {
        let members = [
            old(1, "a", "x@example.com", 1),
            old(2, "a", "y@example.com", 2),
            old(3, "b", "X@example.com", 3),
        ];
        // Nothing made yet: the newest of person a (2) is kept, and 3 is newer than 2 for the e-mail of 1 only.
        let (kept, merged, dropped) = super::settle(&members, &std::collections::BTreeMap::new());
        let ids: Vec<u128> = kept.iter().map(|member| member.user_id.as_u128()).collect();
        assert_eq!((ids, merged), (vec![3, 2], 1));
        assert!(
            dropped.is_empty(),
            "1 is merged, so its e-mail is no one else's"
        );
        // Once 1 is made it stays person a's member, and its e-mail stays its own.
        let made = std::collections::BTreeMap::from([(Uuid::from_u128(1), Uuid::nil())]);
        let (kept, merged, dropped) = super::settle(&members, &made);
        let ids: Vec<u128> = kept.iter().map(|member| member.user_id.as_u128()).collect();
        assert_eq!((ids, merged), (vec![1, 3], 1));
        assert_eq!(
            dropped,
            std::collections::BTreeSet::from([Uuid::from_u128(3)])
        );
    }

    #[test]
    fn a_subject_is_the_old_id_in_digits() {
        let id = Uuid::from_u128(12_345);
        assert_eq!(super::subject(id), "12345");
        assert!(super::subject(Uuid::now_v7())
            .bytes()
            .all(|byte| byte.is_ascii_digit()));
    }

    #[test]
    fn a_korean_name_leads_with_its_family_name() {
        assert_eq!(
            super::profile_names("홍길동"),
            ("홍".to_owned(), "길동".to_owned())
        );
        assert_eq!(
            super::profile_names("홍"),
            ("홍".to_owned(), "홍".to_owned())
        );
    }

    #[test]
    fn the_contract_sorts_every_column_it_reads() -> anyhow::Result<()> {
        let contract = super::contract()?;
        let tables = contract["tables"]
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("tables"))?;
        for (table, columns) in tables {
            let mapped = super::names(&columns["mapped"]);
            assert!(!mapped.is_empty(), "{table} maps nothing");
            assert!(
                mapped.is_disjoint(&super::names(&columns["dropped"])),
                "{table} maps and drops one column"
            );
        }
        Ok(())
    }
}
