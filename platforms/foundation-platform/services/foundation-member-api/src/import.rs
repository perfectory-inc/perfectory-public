//! The old Gongzzang's members, into the member store and Zitadel.
//!
//! One-off, run again at will before launch (one-off: 옛 공짱 회원 이전 완료), from the copy of the old database
//! restored for the run (`config/gongzzang-member-import.contract.json`).
//!
//! Each active old member becomes a Zitadel user whose id is the old user id's digits (so a second run finds the same
//! user, and the erasure run takes it as a subject), with no password and an unverified e-mail whose code is not sent:
//! the first sign-in verifies it. In the store they become a person with a sealed contact, the HMAC of their CI and
//! their marketing consent as the old service recorded it. A later run appends what changed, and records a leaving
//! (in the erasure ledger first, as `DELETE /v1/members/me` does) for a member the old service no longer holds as
//! active. Then every member is read back and compared with the copy. Only counts leave the command.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, ensure, Context};
use async_trait::async_trait;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use foundation_shared_kernel::settings::non_blank;
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    erasure::{self, ErasureLedger},
    vault::{phone_digits, Vault},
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
    /// When they last agreed to a marketing terms version.
    pub marketing: Option<DateTime<Utc>>,
}

/// Where an old member signs in: a Zitadel user.
#[async_trait]
pub trait Directory: Send + Sync {
    /// Makes the user `user_id` for `member` unless it is there. `Ok(false)` when Zitadel holds the e-mail for
    /// another user, or refuses it.
    async fn ensure(&self, user_id: &str, member: &OldMember, email: &str) -> anyhow::Result<bool>;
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
    client: reqwest::Client,
    url: String,
    issuer_host: String,
    token: String,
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
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()?;
        Ok(Self {
            client,
            url,
            issuer_host,
            token,
            organization,
            source,
        })
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.url))
            .bearer_auth(&self.token)
            .header("Host", &self.issuer_host)
            .header("X-Forwarded-Proto", "https")
    }
}

#[async_trait]
impl Directory for ZitadelDirectory {
    async fn ensure(&self, user_id: &str, member: &OldMember, email: &str) -> anyhow::Result<bool> {
        let name = member
            .name
            .clone()
            .unwrap_or_else(|| email.split('@').next().unwrap_or(email).to_owned());
        let (family, given) = profile_names(&name);
        let encode = |value: &str| base64::engine::general_purpose::STANDARD.encode(value);
        let body = json!({
            "userId": user_id,
            "username": email,
            "organization": { "orgId": self.organization },
            "profile": { "givenName": given, "familyName": family, "displayName": name },
            // The code comes back to us and is dropped: no mail goes out until the member signs in.
            "email": { "email": email, "returnCode": {} },
            "metadata": [
                { "key": "source", "value": encode(&self.source) },
                { "key": "gongzzang_user", "value": encode(&member.user_id.to_string()) },
            ],
        });
        let response = self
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
                    .request(reqwest::Method::GET, &format!("/v2/users/{user_id}"))
                    .send()
                    .await
                    .context("Zitadel did not answer GetUserByID")?;
                match found.status().as_u16() {
                    200 => Ok(true),
                    404 => Ok(false),
                    status => bail!("Zitadel refused GetUserByID: HTTP {status}"),
                }
            }
            400 => Ok(false),
            status => bail!("Zitadel refused AddHumanUser: HTTP {status}"),
        }
    }
}

/// The counts of a run.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Report {
    /// Members made this run.
    pub imported: u64,
    /// Members whose contact, CI or consent this run appended to.
    pub changed: u64,
    /// Members the run found as they were.
    pub unchanged: u64,
    /// Members the old service no longer holds as active, whose leaving this run recorded.
    pub left: u64,
    /// Old members not made, by why.
    pub skipped: BTreeMap<String, u64>,
    /// Members read back and found as the copy holds them.
    pub compared: u64,
}

/// The import's settings.
#[derive(clap::Args)]
pub struct ImportSettings {
    /// The restored copy of the old Gongzzang database (its members' database).
    #[arg(long = "source-database-url", env = "FOUNDATION_PLATFORM_MEMBER_IMPORT_SOURCE_DATABASE_URL", value_parser = non_blank)]
    pub source_database_url: String,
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
    /// The KMS key that makes a phone's and a CI's HMAC.
    #[arg(long = "lookup-key", env = foundation_shared_kernel::settings::names::MEMBER_API_LOOKUP_KEY, value_parser = non_blank)]
    pub lookup_key: String,
    /// The erasure ledger (`s3://<bucket>/<requests prefix>`).
    #[arg(long = "erasure-ledger", env = foundation_shared_kernel::settings::names::MEMBER_API_ERASURE_LEDGER, value_parser = non_blank)]
    pub erasure_ledger: String,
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

/// The old members, each with their newest verification and their newest marketing agreement. Fails on a terms
/// type the contract does not sort into moved or not.
///
/// # Errors
/// A terms type is not sorted, or the copy cannot be read.
pub async fn read_members(source: &PgPool, contract: &Value) -> anyhow::Result<Vec<OldMember>> {
    let marketing = names(&contract["terms_types"]["marketing"]);
    let known = &marketing | &names(&contract["terms_types"]["not_moved"]);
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
                    v.verified_at, m.agreed_at \
             FROM gz_core.users u \
             LEFT JOIN LATERAL (SELECT * FROM gz_core.user_pass_verification p WHERE p.user_id = u.id \
                                ORDER BY p.version DESC LIMIT 1) v ON true \
             LEFT JOIN LATERAL (SELECT max(a.agreed_at) AS agreed_at FROM gz_core.user_terms_agreement a \
                                JOIN gz_core.terms_version t ON t.id = a.terms_version_id \
                                WHERE a.user_id = u.id AND t.type = ANY($1)) m ON true \
             WHERE u.realm = $2 \
             ORDER BY u.id",
        )
        .bind(marketing.into_iter().collect::<Vec<_>>())
        .bind(member_realm)
        .fetch_all(source)
        .await?;
    Ok(rows
        .into_iter()
        .map(
            |(user_id, active, name, email, phone, ci, verified_at, marketing)| OldMember {
                user_id,
                active,
                name,
                email,
                phone: phone.filter(|phone| !phone_digits(phone).is_empty()),
                ci: ci.zip(verified_at),
                marketing,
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
    fn of(member: &OldMember) -> Self {
        Self {
            name: member.name.clone(),
            email: member.email.clone(),
            phone: member.phone.clone(),
        }
    }
}

async fn seal(
    vault: &dyn Vault,
    column: &str,
    contact_id: Uuid,
    value: Option<&String>,
) -> anyhow::Result<Option<Vec<u8>>> {
    match value {
        Some(value) => Ok(Some(vault.seal(column, contact_id, value).await?)),
        None => Ok(None),
    }
}

async fn open(
    vault: &dyn Vault,
    column: &str,
    contact_id: Uuid,
    sealed: Option<Vec<u8>>,
) -> anyhow::Result<Option<String>> {
    match sealed {
        Some(sealed) => Ok(Some(vault.open(column, contact_id, &sealed).await?)),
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
    .bind(seal(vault, "name", contact_id, contact.name.as_ref()).await?)
    .bind(seal(vault, "email", contact_id, contact.email.as_ref()).await?)
    .bind(seal(vault, "phone", contact_id, contact.phone.as_ref()).await?)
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
        name: open(vault, "name", contact_id, name).await?,
        email: open(vault, "email", contact_id, email).await?,
        phone: open(vault, "phone", contact_id, phone).await?,
    };
    Ok(Some((contact_id, version, contact)))
}

/// Writes the CI's HMAC and the marketing consent the member lacks; whether it wrote one.
async fn write_verification_and_consent(
    tx: &mut PgConnection,
    vault: &dyn Vault,
    member_id: Uuid,
    member: &OldMember,
    marketing_terms: &str,
) -> anyhow::Result<bool> {
    let mut wrote = false;
    if let Some((ci, verified_at)) = &member.ci {
        wrote |= sqlx::query(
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
    }
    if let Some(agreed_at) = member.marketing {
        let recorded: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM member.consent WHERE member_id = $1 AND terms_id = $2 AND recorded_at = $3)",
        )
        .bind(member_id)
        .bind(marketing_terms)
        .bind(agreed_at)
        .fetch_one(&mut *tx)
        .await?;
        if !recorded {
            sqlx::query(
                "INSERT INTO member.consent (consent_id, member_id, terms_id, given, recorded_at) VALUES ($1, $2, $3, true, $4)",
            )
            .bind(Uuid::now_v7())
            .bind(member_id)
            .bind(marketing_terms)
            .bind(agreed_at)
            .execute(&mut *tx)
            .await?;
            wrote = true;
        }
    }
    Ok(wrote)
}

async fn audit(
    tx: &mut PgConnection,
    member_id: Uuid,
    operation: &str,
    after: &Value,
) -> sqlx::Result<()> {
    let event_id = Uuid::now_v7();
    sqlx::query(
        "SELECT audit.append($1, now(), 'member_import', $2, 'member.import', $3, 'system', NULL, 'import', \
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

/// Makes `member` with the Zitadel subject `sub`: the member, its import marker, its first contact and version, its CI
/// and consent, and the audit row.
async fn create(
    tx: &mut PgConnection,
    vault: &dyn Vault,
    member: &OldMember,
    sub: &str,
    marketing_terms: &str,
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
    write_contact(tx, vault, member_id, contact_id, 1, &Contact::of(member)).await?;
    sqlx::query("INSERT INTO member.member_version (member_id, version, kind, contact_id) VALUES ($1, 1, 'person', $2)")
            .bind(member_id)
            .bind(contact_id)
            .execute(&mut *tx)
            .await?;
    write_verification_and_consent(tx, vault, member_id, member, marketing_terms).await?;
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
    marketing_terms: &str,
) -> anyhow::Result<Report> {
    let mut report = Report::default();
    let made: BTreeMap<Uuid, Uuid> = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT gongzzang_user_id, member_id FROM member.gongzzang_import",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect();
    let active: BTreeSet<Uuid> = members
        .iter()
        .filter(|member| member.active)
        .map(|member| member.user_id)
        .collect();
    let left = left_members(pool).await?;
    for member in members.iter().filter(|member| member.active) {
        // A member who left is erased or being erased: nothing of them is written again, not even their Zitadel user.
        if left.contains(&member.user_id) {
            *report.skipped.entry("left".to_owned()).or_default() += 1;
            continue;
        }
        let Some(email) = member.email.as_deref() else {
            *report.skipped.entry("no_email".to_owned()).or_default() += 1;
            continue;
        };
        let sub = subject(member.user_id);
        if !directory.ensure(&sub, member, email).await? {
            *report
                .skipped
                .entry("email_taken_or_refused".to_owned())
                .or_default() += 1;
            continue;
        }
        let mut tx = pool.begin().await?;
        let changed = if let Some(&member_id) = made.get(&member.user_id) {
            let wanted = Contact::of(member);
            let mut changed = false;
            if let Some((contact_id, version, contact)) =
                current_contact(&mut tx, vault, member_id).await?
            {
                if contact != wanted {
                    write_contact(&mut tx, vault, member_id, contact_id, version + 1, &wanted)
                        .await?;
                    changed = true;
                }
            }
            changed |=
                write_verification_and_consent(&mut tx, vault, member_id, member, marketing_terms)
                    .await?;
            if changed {
                audit(&mut tx, member_id, "modify", &json!({ "changed": true })).await?;
                report.changed += 1;
            } else {
                report.unchanged += 1;
            }
            changed
        } else {
            create(&mut tx, vault, member, &sub, marketing_terms).await?;
            report.imported += 1;
            true
        };
        tx.commit().await?;
        tracing::debug!(changed, "an old member imported");
    }
    for (user_id, &member_id) in &made {
        if active.contains(user_id) {
            continue;
        }
        let mut tx = pool.begin().await?;
        let left: Option<bool> = sqlx::query_scalar(
            "SELECT left_at IS NOT NULL FROM member.member_current WHERE member_id = $1",
        )
        .bind(member_id)
        .fetch_optional(&mut *tx)
        .await?;
        if left == Some(false) {
            ledger.request(member_id).await?;
            if let Some(version) = erasure::append_leaving(&mut tx, member_id).await? {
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
    report.compared = compare(pool, vault, members, marketing_terms).await?;
    Ok(report)
}

/// The old user ids of the members the import made who left since.
async fn left_members(pool: &PgPool) -> sqlx::Result<BTreeSet<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT g.gongzzang_user_id FROM member.gongzzang_import g \
         JOIN member.member_current c USING (member_id) WHERE c.left_at IS NOT NULL",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect())
}

/// Reads every member the import made back and compares it with the copy; how many matched. Fails on the first
/// that does not, naming no value.
async fn compare(
    pool: &PgPool,
    vault: &dyn Vault,
    members: &[OldMember],
    marketing_terms: &str,
) -> anyhow::Result<u64> {
    let made: BTreeMap<Uuid, Uuid> = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT gongzzang_user_id, member_id FROM member.gongzzang_import",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect();
    let left = left_members(pool).await?;
    let mut compared = 0;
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
        ensure!(
            contact == Contact::of(member),
            "member {member_id}'s contact reads back otherwise than the copy"
        );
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
        if let Some(agreed_at) = member.marketing {
            let recorded: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT FROM member.consent WHERE member_id = $1 AND terms_id = $2 AND recorded_at = $3 AND given)",
            )
            .bind(member_id)
            .bind(marketing_terms)
            .bind(agreed_at)
            .fetch_one(&mut *conn)
            .await?;
            ensure!(
                recorded,
                "member {member_id}'s marketing consent reads back otherwise than the copy"
            );
        }
        compared += 1;
    }
    Ok(compared)
}

/// Runs `import-gongzzang`: checks the copy against the contract, reads it, imports.
///
/// # Errors
/// The contract, the copy, Zitadel, the vault, the ledger or the store fails; see [`import`].
pub async fn run(settings: &ImportSettings) -> anyhow::Result<Report> {
    let contract = contract()?;
    let marketing_terms = contract["marketing_terms_id"]
        .as_str()
        .context("the import contract names no marketing_terms_id")?;
    let source = PgPoolOptions::new()
        .max_connections(1)
        .connect(&settings.source_database_url)
        .await
        .context("the restored copy does not connect")?;
    check_columns(&source, &contract).await?;
    let members = read_members(&source, &contract).await?;
    source.close().await;
    let pool = PgPoolOptions::new()
        // A one-off task's share of the connection budget (database.connection_budget one_off).
        .max_connections(1)
        .connect(&settings.database_url)
        .await
        .context("the member store does not connect")?;
    let vault =
        crate::vault::KmsVault::new(settings.contact_key.clone(), settings.lookup_key.clone())
            .await;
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
    import(
        &pool,
        &vault,
        &directory,
        &ledger,
        &members,
        marketing_terms,
    )
    .await
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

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
