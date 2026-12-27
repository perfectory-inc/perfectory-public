//! The old Gongzzang's members, into the member store and Zitadel.
//!
//! One-off, run again at will before launch (one-off: 옛 공짱 회원 이전 완료), from the copy of the old database
//! restored for the run (`config/gongzzang-member-import.contract.json`).
//!
//! Each active old member becomes, in the store, a person with a sealed contact, the HMAC of their CI and, sealed,
//! everything their verification returned; then a Zitadel user, which is a new number and holds nothing else of them but
//! the password of their old login (see [`crate::import_logins`]). So they sign in as before, by the e-mail the store
//! holds, and get no mail. A run that stopped between the two left a member without a sign-in: the next one makes it.
//! One person (one CI) is one member, their other accounts kept as merged into it; an e-mail is one member's, and another who gave it goes without (see [`settle`]).
//! Consents are not moved: the sign-up asks again. Their offices follow without verifying again (see
//! [`import_offices`]), the old listings they wrote become theirs (see [`crate::import_listings`]), and their document
//! photos come too (see [`crate::import_documents`]). A later run appends what changed, and records a leaving
//! (in the erasure ledger first, as `DELETE /v1/me` does) for a member the old service no longer holds as
//! active. Then every member is read back and compared with the copy. Only counts leave the command.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::{bail, ensure, Context};
use async_trait::async_trait;
use catalog_application::verify_real_estate_broker::BrokerRegister;
use catalog_domain::real_estate_broker::{name_key, name_keys, BrokerVerifyQuery};
use chrono::{DateTime, Utc};
use foundation_shared_kernel::settings::non_blank;
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    claim::office::roster_role,
    contact::SealedContact,
    erasure::{self, ErasureLedger},
    identity::SealedRecord,
    import_businesses::{business_office, Checks, COMPANY_OF_ANOTHER},
    import_documents::READER_DOWN,
    import_logins::{OldLogin, Password},
    membership::Role,
    nts::{NtsRegistry, NTS_VALIDATE_URL},
    organization::{self, is_head_office},
    papers::{open::Opener, reader::Textract, Papers, S3Papers},
    roster::PgRealEstateBrokerRoster,
    vault::{found_by, Vault},
    zitadel::{new_number, numbered_user},
    NewContact, Queries,
};

/// The one definition of what the import reads and what it drops.
pub const CONTRACT: &str = include_str!("../../../config/gongzzang-member-import.contract.json");

/// Whose verification an old member's is, as `member.identity_record` names it.
const AGENCY: &str = "gongzzang";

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
    /// Everything that verification returned, as JSON; none when it returned no name: the one they gave themselves is
    /// no verified name.
    pub given: Option<String>,
    /// When the old service last changed them: whose record is newest among one person's.
    pub last_active: Option<DateTime<Utc>>,
    /// Their old login.
    pub login: OldLogin,
}

/// Where an old member signs in: a Zitadel user.
#[async_trait]
pub trait Directory: Send + Sync {
    /// Makes the user `user_id` with the password `hash`, unless it is there: whether it did. One already there keeps
    /// the password it has.
    async fn ensure(&self, user_id: &str, hash: Option<&str>) -> anyhow::Result<bool>;
}

/// Zitadel's user service, reached as the task's own Zitadel (`ZITADEL_URL`) under the issuer's host.
pub struct ZitadelDirectory {
    api: crate::zitadel::Api,
    organization: String,
}

impl ZitadelDirectory {
    /// The directory at `url`, found by its issuer `issuer_host`, writing into `organization` with `token`.
    ///
    /// # Errors
    /// The HTTP client cannot be built.
    pub fn new(
        url: String,
        issuer_host: String,
        token: String,
        organization: String,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            api: crate::zitadel::Api::new(url, issuer_host, token)?,
            organization,
        })
    }
}

#[async_trait]
impl Directory for ZitadelDirectory {
    async fn ensure(&self, user_id: &str, hash: Option<&str>) -> anyhow::Result<bool> {
        let mut body = numbered_user(user_id, &self.organization);
        if let Some(hash) = hash {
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
            // Taken: ours from an earlier run, when the id answers.
            409 => {
                let found = self
                    .api
                    .request(reqwest::Method::GET, &format!("/v2/users/{user_id}"))
                    .send()
                    .await
                    .context("Zitadel did not answer GetUserByID")?;
                match found.status().as_u16() {
                    200 => Ok(false),
                    status => bail!("Zitadel refused GetUserByID: HTTP {status}"),
                }
            }
            400 => {
                // Every refusal of a hash is Zitadel's crypto package's, whose ids begin so (internal/crypto/passwap.go,
                // v4.23.2): a verifier or a limit of the login server's own settings.
                ensure!(
                    !response.text().await?.contains("CRYPT-"),
                    "Zitadel does not take an old password's form: its verifiers or their limits (identity.tf)"
                );
                bail!("Zitadel refused AddHumanUser: HTTP 400")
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
    /// Members held without the e-mail the copy gives (another member's): they
    /// confirm one here.
    pub email_dropped: u64,
    /// Old members not made, by why.
    pub skipped: BTreeMap<String, u64>,
    /// Members read back and found as the copy holds them.
    pub compared: u64,
    /// The members the copy gives, by the login they had (`import_logins::counted`).
    pub logins: BTreeMap<String, u64>,
    /// Of the sign-ins made this run, those whose old password came with them.
    pub passwords: u64,
    /// Members held without a CI (the old service never verified them): they verify once at their next sign-in.
    pub no_ci: u64,
    /// Office memberships of brokers this run added, by the roster.
    pub brokerages: u64,
    /// Business memberships of 대표 this run added, by the tax office's standing.
    pub businesses: u64,
    /// People not put in a business that is others' already (`skipped` counts the businesses): they claim it themselves.
    pub company_of_another: u64,
    /// Old document files this run kept, their numbers painted over.
    pub documents: u64,
    /// Of them, those that showed a whole resident registration number.
    pub numbers_painted: u64,
    /// Of them, those staff must paint themselves.
    pub waiting_for_staff: u64,
    /// What reading the imported business certificates came to.
    pub certificates: crate::import_documents::ImportedReading,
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

/// An old user's id, whether active, name, email, phone, CI, when verified, all it returned and when last changed.
type OldRow = (
    Uuid,
    bool,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<DateTime<Utc>>,
    Option<String>,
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
                    v.verified_at, CASE WHEN nullif(btrim(v.verified_name), '') IS NOT NULL THEN jsonb_build_object( \
                        'ci', v.ci, 'di', v.di, 'name', v.verified_name, 'phone_number', v.phone_number, \
                        'mobile_carrier', v.mobile_carrier, 'birth_date', v.birth_date, 'gender', v.gender, \
                        'nationality', v.nationality, 'nice_response_no', v.nice_response_no)::text END, \
                    u.last_modified_at \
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
            |(user_id, active, name, email, phone, ci, verified_at, given, last_active)| {
                OldMember {
                    user_id,
                    active,
                    name,
                    email,
                    phone: phone.filter(|phone| !found_by(phone).is_empty()),
                    ci: ci.zip(verified_at),
                    given,
                    last_active,
                    login: OldLogin::default(),
                }
            },
        )
        .collect())
}

/// The contact `member` has here, with `email`.
fn contact_of(member: &OldMember, email: Option<&str>) -> NewContact {
    let text = |value: &str| value.trim().to_owned();
    NewContact {
        name: member.name.as_deref().map(text),
        email: email.map(text),
        phone: member.phone.as_deref().map(text),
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

/// A contact's id and version, sealed name, email and phone, whether its email cannot be looked up yet, whether the
/// import wrote it, and whether a verification's record is kept of its member.
type ContactRow = (
    Uuid,
    i32,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    bool,
    bool,
    bool,
);

/// A member's contact as the import finds it.
struct CurrentContact {
    contact_id: Uuid,
    version: i32,
    values: NewContact,
    /// Its email cannot be looked up yet.
    unfound: bool,
    /// The import wrote it. Else the member verified or changed it here since, and it is theirs, not the copy's.
    by_import: bool,
    /// A verification's record is kept of the member, so their name counts as verified.
    recorded: bool,
}

impl CurrentContact {
    /// The contact `member` is to have, with `email`. An email once dropped stays so: the member sets their own. A verified name gives way only to one the copy holds a verification of.
    fn wanted(&self, member: &OldMember, email: Option<&str>) -> NewContact {
        let mut wanted = contact_of(member, email.filter(|_| self.values.email.is_some()));
        if self.recorded && member.given.is_none() {
            wanted.name.clone_from(&self.values.name);
        }
        wanted
    }
}

/// The member's current contact.
async fn current_contact(
    tx: &mut PgConnection,
    vault: &dyn Vault,
    member_id: Uuid,
) -> anyhow::Result<Option<CurrentContact>> {
    let row: Option<ContactRow> = sqlx::query_as(
        "SELECT c.contact_id, c.version, c.name, c.email, c.phone, c.email IS NOT NULL AND c.email_lookup IS NULL, \
                c.by_import, EXISTS (SELECT FROM member.identity_record r WHERE r.member_id = v.member_id) \
         FROM member.member_current v \
         JOIN member.contact_current c ON c.contact_id = v.contact_id WHERE v.member_id = $1",
    )
    .bind(member_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((contact_id, version, name, email, phone, unfound, by_import, recorded)) = row else {
        return Ok(None);
    };
    let values = NewContact {
        name: open(vault, member_id, "name", contact_id, name).await?,
        email: open(vault, member_id, "email", contact_id, email).await?,
        phone: open(vault, member_id, "phone", contact_id, phone).await?,
    };
    Ok(Some(CurrentContact {
        contact_id,
        version,
        values,
        unfound,
        by_import,
        recorded,
    }))
}

/// Writes the CI's HMAC and the sealed whole of the verification the member lacks; whether it wrote either.
async fn write_verification(
    tx: &mut PgConnection,
    vault: &dyn Vault,
    member_id: Uuid,
    member: &OldMember,
) -> anyhow::Result<bool> {
    let Some((ci, verified_at)) = &member.ci else {
        return Ok(false);
    };
    let mut wrote = sqlx::query(
        "INSERT INTO member.identity_verification (member_id, ci_hmac, verified_at) VALUES ($1, $2, $3) \
         ON CONFLICT (member_id) DO NOTHING",
    )
    .bind(member_id)
    .bind(vault.identity(ci).await?)
    .bind(verified_at)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if let Some(given) = &member.given {
        let kept: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM member.identity_record WHERE member_id = $1 AND agency = $2)",
        )
        .bind(member_id)
        .bind(AGENCY)
        .fetch_one(&mut *tx)
        .await?;
        if !kept {
            let given = SealedRecord::of(vault, member_id, AGENCY, given).await?;
            given.append(&mut *tx).await?;
            wrote = true;
        }
    }
    Ok(wrote)
}

/// Whether a member other than `member_id` holds the e-mail `address`.
async fn anothers(
    pool: &PgPool,
    vault: &dyn Vault,
    address: &str,
    member_id: Option<&Uuid>,
) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.member WHERE sign_in_email = $1 AND member_id IS DISTINCT FROM $2)",
    )
    .bind(vault.lookup(address).await?)
    .bind(member_id)
    .fetch_one(pool)
    .await?)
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

/// Makes `member` with `email`: the member with the number they sign in as, its import marker, its first contact and
/// version, its CI, and the audit row.
async fn create(
    tx: &mut PgConnection,
    vault: &dyn Vault,
    member: &OldMember,
    email: Option<&str>,
) -> anyhow::Result<()> {
    let (member_id, contact_id) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
        .bind(member_id)
        .bind(new_number())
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
    SealedContact::of(vault, member_id, contact_id, &contact_of(member, email))
        .await?
        .append(tx, 1)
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

/// Makes the sign-in of `member`, whom the store holds: Zitadel hears a number only once the store has it, so a run that
/// stops leaves no user nobody knows.
async fn make_sign_in(
    pool: &PgPool,
    directory: &dyn Directory,
    member: &OldMember,
    report: &mut Report,
) -> anyhow::Result<()> {
    let sub: String = sqlx::query_scalar(
        "SELECT zitadel_sub FROM member.member JOIN member.gongzzang_import USING (member_id) \
         WHERE gongzzang_user_id = $1",
    )
    .bind(member.user_id)
    .fetch_one(pool)
    .await?;
    let hash = match &member.login.password {
        Password::Hash(hash) => Some(hash.as_str()),
        _ => None,
    };
    if directory.ensure(&sub, hash).await? {
        match &member.login.password {
            Password::Hash(_) => report.passwords += 1,
            Password::Unread(kind) => skip(report, &format!("password:{kind}")),
            _ => {}
        }
    }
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
    let (kept, merged, emailless) = settle(members, &made);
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
        let mut email = member
            .email
            .as_deref()
            .filter(|_| !emailless.contains(&member.user_id));
        if let Some(address) = email {
            // A member proved here since that it is theirs: it is no one else's.
            if anothers(pool, vault, address, made.get(&member.user_id)).await? {
                email = None;
            }
        }
        let mut tx = pool.begin().await?;
        let changed = if let Some(&member_id) = made.get(&member.user_id) {
            let mut changed = false;
            let current = current_contact(&mut tx, vault, member_id).await?;
            if let Some(current) = current.filter(|current| current.by_import) {
                let wanted = current.wanted(member, email);
                if current.unfound || current.values != wanted {
                    SealedContact::of(vault, member_id, current.contact_id, &wanted)
                        .await?
                        .append(&mut tx, current.version + 1)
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
            create(&mut tx, vault, member, email).await?;
            report.imported += 1;
            true
        };
        tx.commit().await?;
        make_sign_in(pool, directory, member, &mut report).await?;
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
        let current = current_contact(&mut conn, vault, member_id)
            .await?
            .with_context(|| format!("member {member_id} has no contact"))?;
        // Held with the copy's e-mail, or with none where it was dropped.
        let email = member
            .email
            .as_deref()
            .filter(|_| current.values.email.is_some());
        ensure!(
            !current.by_import || current.values == current.wanted(member, email),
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

/// The members not put in a business that is others', and its numbers they had.
pub type LeftOut = BTreeMap<Uuid, BTreeSet<String>>;

/// Puts the members the import made, and who have not left, in their old offices without verifying again.
///
/// Owner 2026-12-21: a broker where the roster finds the name their old identity verification returned under the old
/// office's registration number, in the role the roster gives (a 중개보조원 too, as an invite code's join), when the
/// roster holds the office 영업중; a business's 대표 when the old service held the
/// business verified and open, their verified name is its 대표's and the tax office holds it open
/// ([`crate::import_businesses`]), once the certificates were read. Who was both is
/// left to staff. A member already active there is left as they are; anyone else is counted skipped by why, and
/// verifies as a new member does.
///
/// Returns whom it left out of a business of others', and by which numbers: their listings are not that business's.
///
/// # Errors
/// The roster or the store cannot be read or written.
pub async fn import_offices(
    pool: &PgPool,
    roster: &dyn BrokerRegister,
    checks: Checks<'_>,
    offices: &OldOffices,
    report: &mut Report,
) -> anyhow::Result<LeftOut> {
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
    // A corporation's head office before its branches: whose 대표 a branch's must be is known by it.
    let mut businesses: Vec<&OldBusiness> = offices.businesses.iter().collect();
    businesses.sort_by_key(|old| {
        let number = old.business_no.as_deref().and_then(business_digits);
        !number.is_some_and(|number| is_head_office(&number))
    });
    let mut left_out = LeftOut::new();
    for old in businesses {
        if let Some(member_id) = member(&old.user_id, report, "business") {
            let put = match representative(old) {
                Ok(name) => {
                    let certificates = &mut report.certificates;
                    business_office(pool, checks, member_id, (old, name), certificates).await?
                }
                Err(why) => Err(why),
            };
            match put {
                Ok(()) => report.businesses += 1,
                Err(why) => {
                    if why == COMPANY_OF_ANOTHER {
                        let number = old.business_no.as_deref().and_then(business_digits);
                        left_out.entry(member_id).or_default().extend(number);
                    }
                    skip(report, why);
                }
            }
        }
    }
    report.company_of_another = left_out.len() as u64;
    Ok(left_out)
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
    // Only one the roster holds 영업중: a stopped or closed one is staff's to look at.
    if found.office_status_name.as_deref() != Some("영업중") {
        return Ok(Err("broker:office_not_open"));
    }
    let mut tx = pool.begin().await?;
    let organization_id =
        organization::store::office(&mut tx, &sigungu_code, &found.registration_no).await?;
    let (role, person) = (roster_role(&found), found.roster_member_id);
    if !put_in(&mut tx, member_id, organization_id, role, person).await? {
        return Ok(Err("broker:already_held"));
    }
    tx.commit().await?;
    Ok(Ok(()))
}

/// Puts `member_id` in `organization_id` as `role` (`person` the roster's row of them), with its audit event, unless they
/// are in an organization already.
pub(crate) async fn put_in(
    tx: &mut PgConnection,
    member_id: Uuid,
    organization_id: Uuid,
    role: Role,
    person: Option<i64>,
) -> sqlx::Result<bool> {
    let added = sqlx::query(
        "INSERT INTO member.membership_version \
                (organization_id, member_id, version, role, active, verified_through, roster_person_id) \
         SELECT $1, $2, coalesce(max(version), 0) + 1, $3, true, 'import', $4 \
         FROM member.membership_version WHERE organization_id = $1 AND member_id = $2 \
         HAVING NOT EXISTS (SELECT FROM member.membership_current WHERE member_id = $2)",
    )
    .bind(organization_id)
    .bind(member_id)
    .bind(role)
    .bind(person)
    .execute(&mut *tx)
    .await?;
    if added.rows_affected() == 0 {
        return Ok(false);
    }
    let after = json!({ "organization_id": organization_id, "role": role });
    audit(tx, member_id, "create", &after).await?;
    Ok(true)
}

/// The name of `old`'s 대표 the member verified under in the old service, or why they are not put in it.
fn representative(old: &OldBusiness) -> Result<&str, &'static str> {
    if !old.held {
        return Err("business:not_verified_before");
    }
    let representatives = old
        .representative_name
        .as_deref()
        .map(name_keys)
        .unwrap_or_default();
    let name = old.verified_name.as_deref().unwrap_or_default();
    let verified = name_key(name).filter(|_| !representatives.is_empty());
    let verified = verified.ok_or("business:no_identity")?;
    // A 공동대표 field names several: the person is one of them.
    if !representatives.contains(&verified) {
        return Err("business:not_representative");
    }
    Ok(name)
}

/// Runs `import-gongzzang`: checks the copy against the contract, reads it and imports what it has.
///
/// The members, their papers, their offices and then their listings. With the reader down it stops at the papers, and the
/// next run does the rest.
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
    let moving = members.iter().filter(|member| member.active);
    let logins = crate::import_logins::counted(moving.map(|member| &member.login), &contract)?;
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
    )?;
    let ledger = erasure::S3Ledger::new(&settings.erasure_ledger).await?;
    let mut report = import(&pool, &vault, &directory, &ledger, &members).await?;
    report.logins = logins;
    let folders = crate::import_documents::DocumentFolders::of(&contract)?;
    let queries = Queries::from_contract(&crate::schema()?)?;
    let papers = Papers {
        store: Arc::new(S3Papers::new(&settings.papers).await?),
        opener: Opener::own()?,
        reader: Arc::new(Textract::new().await),
        confidence_floor: queries.certificate_confidence_floor,
    };
    let tools = crate::import_documents::Tools {
        papers: &papers,
        vault: &vault,
        pages: queries.document_pages,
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
    if report.skipped.contains_key(READER_DOWN) {
        return Ok(report);
    }
    let roster = PgRealEstateBrokerRoster::new(pool.clone());
    let registry = NtsRegistry::new(NTS_VALIDATE_URL, settings.data_go_kr_service_key.clone())?;
    let checks = Checks {
        standing: &registry,
        registry: &registry,
        vault: &vault,
    };
    let left_out = import_offices(&pool, &roster, checks, &offices, &mut report).await?;
    report.listings =
        crate::import_listings::import_listings(&pool, &members, &left_out, &listings).await?;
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
            given: None,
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
