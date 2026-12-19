//! The members-and-customers domain of the API platform.
//!
//! `config/member.contract.json` declares the resources; the `OpenAPI` document publishes them. The
//! store is the `member` schema of the platform's `foundation` database, which only this service's
//! role reaches. A broker office copies nothing from the national roster: each
//! read joins the roster's current row of the office's key, whose tables the contract
//! names (`x-member.roster`).

use std::{net::SocketAddr, sync::Arc, time::Duration};

use anyhow::{bail, Context};
use axum::{
    extract::{Path, State},
    http::{header::AUTHORIZATION, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use catalog_domain::real_estate_broker::{BrokerMatch, BrokerVerifyQuery};
use catalog_infrastructure::PgRealEstateBrokerRoster;
use foundation_identity_token::{IdentityTokenVerificationError, IdentityTokenVerifier};
use foundation_shared_kernel::settings::non_blank;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgConnection, PgPool};
use uuid::Uuid;

pub mod canary;
mod consent;
pub mod erasure;
pub mod import;
mod inbox;
pub mod vault;

pub use consent::{publish_terms, terms, Consented, NewConsent, TERMS_CONTRACT};
pub use inbox::{tell_reviewed_listings, UNREAD_COUNT_CAP};
use vault::{phone_digits, Vault};

/// The one definition of the domain's resources.
pub const CONTRACT: &str = include_str!("../../../config/member.contract.json");

/// The contract's `Contact` properties, the columns of `member.contact_version` a contact is read
/// from. The contract test holds the two equal: the only resource with personal values.
pub const CONTACT_COLUMNS: [&str; 5] = ["contact_id", "member_id", "name", "email", "phone"];

/// The contact columns that hold a person's values, sealed by the vault.
pub const SEALED_COLUMNS: [&str; 3] = ["name", "email", "phone"];

/// The contract.
///
/// # Errors
/// The contract is not JSON.
pub fn schema() -> anyhow::Result<Value> {
    serde_json::from_str(CONTRACT).context("config/member.contract.json is not JSON")
}

/// A membership of the current version `alias` of `member.brokerage_membership_current`, in the
/// contract's shape.
fn membership_object(alias: &str) -> String {
    format!(
        "jsonb_build_object('brokerage_id', {alias}.brokerage_id, 'member_id', {alias}.member_id, \
         'role', {alias}.role, 'since', {alias}.recorded_at)"
    )
}

/// The statements, made once from the contract.
#[derive(Debug)]
pub struct Queries {
    me: String,
    brokerage: String,
    membership: String,
    /// The contract's target kinds (`Interest.target_kind`), what an interest or a notification is about.
    target_kinds: Vec<String>,
    /// The contract's notification kinds (`Notification.kind`).
    notification_kinds: Vec<String>,
    /// The contacts a recipient may see: of the members whose current row for the current third-party terms
    /// version, which lists the recipient, is a consent.
    recipient_contacts: String,
}

/// The values of the enum at `pointer` in `schema`.
fn enumerated(schema: &Value, pointer: &str) -> anyhow::Result<Vec<String>> {
    schema
        .pointer(pointer)
        .and_then(Value::as_array)
        .and_then(|values| {
            values
                .iter()
                .map(|value| value.as_str().map(str::to_owned))
                .collect()
        })
        .with_context(|| format!("config/member.contract.json has no enum of strings at {pointer}"))
}

impl Queries {
    /// The statements over the roster tables `schema` names.
    ///
    /// # Errors
    /// The contract names no roster office table, or one that is not `schema.table`.
    pub fn from_contract(schema: &Value) -> anyhow::Result<Self> {
        let office = schema["x-member"]["roster"]["office"]
            .as_str()
            .context("config/member.contract.json names no x-member.roster.office")?;
        let is_name = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
        };
        if !office
            .split_once('.')
            .is_some_and(|(schema, table)| is_name(schema) && is_name(table))
        {
            bail!("x-member.roster.office {office:?} is not schema.table");
        }
        let contact = CONTACT_COLUMNS
            .iter()
            .map(|column| {
                if SEALED_COLUMNS.contains(column) {
                    format!("'{column}', encode(c.{column}, 'base64')")
                } else {
                    format!("'{column}', c.{column}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let held = |alias: &str, by: &str| {
            format!(
                "COALESCE((SELECT jsonb_agg({} ORDER BY {alias}.brokerage_id, {alias}.member_id) \
                 FROM member.brokerage_membership_current {alias} WHERE {by} AND {alias}.active), '[]'::jsonb)",
                membership_object(alias)
            )
        };
        Ok(Self {
            me: format!(
                "SELECT jsonb_build_object('member_id', m.member_id, 'kind', v.kind, 'joined_at', m.recorded_at, \
                 'contact', (SELECT jsonb_build_object({contact}) FROM member.contact_current c WHERE c.contact_id = v.contact_id), \
                 'brokerages', {}) \
                 FROM member.member m JOIN member.member_current v ON v.member_id = m.member_id \
                 WHERE m.zitadel_sub = $1 AND v.left_at IS NULL",
                held("s", "s.member_id = m.member_id")
            ),
            brokerage: format!(
                "SELECT jsonb_build_object('brokerage_id', b.brokerage_id, 'sigungu_code', b.sigungu_code, \
                 'registration_no', b.registration_no, 'in_roster', o.registration_no IS NOT NULL, \
                 'office_name', o.office_name, 'status_code', o.status_code, 'status_name', o.status_name, \
                 'members', {}) \
                 FROM member.brokerage b LEFT JOIN {office} o ON o.sigungu_code = b.sigungu_code \
                 AND o.registration_no = b.registration_no AND o.retired_by_load_id IS NULL \
                 WHERE b.brokerage_id = $1",
                held("s", "s.brokerage_id = b.brokerage_id")
            ),
            membership: format!(
                "SELECT {} FROM member.brokerage_membership_current s \
                 WHERE s.brokerage_id = $1 AND s.member_id = $2 AND s.active",
                membership_object("s")
            ),
            recipient_contacts: format!(
                "SELECT jsonb_build_object({contact}) \
                 FROM member.consent_terms_current t \
                 JOIN member.consent_current g ON g.terms_id = t.terms_id AND g.given \
                 JOIN member.member_current v ON v.member_id = g.member_id AND v.left_at IS NULL \
                 JOIN member.contact_current c ON c.contact_id = v.contact_id \
                 WHERE g.member_id <> member.canary_id() AND t.kind = 'third_party' AND t.body->'recipients' @> jsonb_build_array(jsonb_build_object('recipient_id', $1::text)) \
                 ORDER BY g.member_id"
            ),
            target_kinds: enumerated(schema, "/$defs/Interest/properties/target_kind/enum")?,
            notification_kinds: enumerated(schema, "/$defs/Notification/properties/kind/enum")?,
        })
    }

    /// The member who signs in as `zitadel_sub`, or `None`: no such member, or they left. The answer
    /// holds their contact, so it is audited in the read's own transaction: one
    /// `member.read` event, actor and object the member, or no answer.
    ///
    /// # Errors
    /// The store cannot be read, or the audit event cannot be written.
    pub async fn member(
        &self,
        pool: &PgPool,
        vault: &dyn Vault,
        zitadel_sub: &str,
    ) -> Result<Option<Value>, PersonalReadError> {
        let mut tx = pool.begin().await.map_err(PersonalReadError::Store)?;
        let member = self
            .audited_member(&mut tx, vault, zitadel_sub, "member.read")
            .await?;
        tx.commit().await.map_err(PersonalReadError::Audit)?;
        Ok(member)
    }

    /// The contacts the recipient `recipient_id` may see: none unless the current third-party
    /// terms version lists it. A non-empty answer is audited as one `customer.read` event, actor the recipient,
    /// naming every member it holds, in the read's own transaction.
    ///
    /// # Errors
    /// The store cannot be read, a contact cannot be opened, or the audit event cannot be written.
    pub async fn recipient_contacts(
        &self,
        pool: &PgPool,
        vault: &dyn Vault,
        recipient_id: &str,
    ) -> Result<Vec<Value>, PersonalReadError> {
        let mut tx = pool.begin().await.map_err(PersonalReadError::Store)?;
        let mut contacts: Vec<Value> = sqlx::query_scalar(&self.recipient_contacts)
            .bind(recipient_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(PersonalReadError::Store)?;
        if contacts.is_empty() {
            return Ok(contacts);
        }
        for contact in &mut contacts {
            open_contact(vault, contact)
                .await
                .map_err(PersonalReadError::Vault)?;
        }
        let members: Vec<&Value> = contacts
            .iter()
            .map(|contact| &contact["member_id"])
            .collect();
        audit(
            &mut tx,
            "customer.read",
            &format!("recipient:{recipient_id}"),
            recipient_id,
            &json!({ "attributes": ["contact"], "member_ids": members }),
        )
        .await
        .map_err(PersonalReadError::Audit)?;
        tx.commit().await.map_err(PersonalReadError::Audit)?;
        Ok(contacts)
    }

    /// The member `zitadel_sub` with the audit event `action` that names them, in `tx`.
    async fn audited_member(
        &self,
        tx: &mut PgConnection,
        vault: &dyn Vault,
        zitadel_sub: &str,
        action: &str,
    ) -> Result<Option<Value>, PersonalReadError> {
        let Some(mut member) = sqlx::query_scalar::<_, Value>(&self.me)
            .bind(zitadel_sub)
            .fetch_optional(&mut *tx)
            .await
            .map_err(PersonalReadError::Store)?
        else {
            return Ok(None);
        };
        open_contact(vault, &mut member["contact"])
            .await
            .map_err(PersonalReadError::Vault)?;
        let member_id = member["member_id"].as_str().unwrap_or_default().to_owned();
        audit(
            tx,
            action,
            &format!("member:{member_id}"),
            &member_id,
            &json!({ "attributes": ["contact"] }),
        )
        .await
        .map_err(PersonalReadError::Audit)?;
        Ok(Some(member))
    }

    /// Signs `zitadel_sub` up as a member with their own contact, and answers the new member, audited
    /// as `member.create` in the same transaction; `None` when the sign-in already has a member.
    ///
    /// # Errors
    /// The store cannot be written, or the audit event cannot be written (then nothing is kept).
    pub async fn sign_up(
        &self,
        pool: &PgPool,
        vault: &dyn Vault,
        zitadel_sub: &str,
        new: &NewMember,
    ) -> Result<Option<Value>, PersonalReadError> {
        let mut tx = pool.begin().await.map_err(PersonalReadError::Store)?;
        let (member_id, contact_id) = (Uuid::now_v7(), Uuid::now_v7());
        let added = sqlx::query(
            "INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2) ON CONFLICT (zitadel_sub) DO NOTHING",
        )
        .bind(member_id)
        .bind(zitadel_sub)
        .execute(&mut *tx)
        .await
        .map_err(PersonalReadError::Store)?;
        if added.rows_affected() == 0 {
            return Ok(None);
        }
        let given = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        // shortcut: a phone with no digit is dropped as no phone, until sign-up answers 422 for a malformed contact.
        let phone = given(&new.contact.phone).filter(|phone| !phone_digits(phone).is_empty());
        let seal = |column: &'static str, value: Option<String>| async move {
            match value {
                Some(value) => vault
                    .seal(member_id, column, contact_id, &value)
                    .await
                    .map(Some)
                    .map_err(PersonalReadError::Vault),
                None => Ok(None),
            }
        };
        let lookup = match &phone {
            Some(phone) => Some(
                vault
                    .lookup(phone)
                    .await
                    .map_err(PersonalReadError::Vault)?,
            ),
            None => None,
        };
        let name = seal("name", given(&new.contact.name)).await?;
        let email = seal("email", given(&new.contact.email)).await?;
        let phone = seal("phone", phone).await?;
        sqlx::query(
            "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone, phone_lookup) \
             VALUES ($1, 1, $2, $3, $4, $5, $6)",
        )
        .bind(contact_id)
        .bind(member_id)
        .bind(name)
        .bind(email)
        .bind(phone)
        .bind(lookup)
        .execute(&mut *tx)
        .await
        .map_err(PersonalReadError::Store)?;
        sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind, contact_id) VALUES ($1, 1, $2, $3)",
        )
        .bind(member_id)
        .bind(new.kind.as_str())
        .bind(contact_id)
        .execute(&mut *tx)
        .await
        .map_err(PersonalReadError::Store)?;
        let member = self
            .audited_member(&mut tx, vault, zitadel_sub, "member.create")
            .await?;
        tx.commit().await.map_err(PersonalReadError::Audit)?;
        Ok(member)
    }

    /// The id of the member who signs in as `zitadel_sub`, or `None`: no such member, or they left. No
    /// personal value, so no audit: what a write elsewhere (a listing) names its author by.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn member_id(
        &self,
        pool: &PgPool,
        zitadel_sub: &str,
    ) -> anyhow::Result<Option<Uuid>> {
        Ok(sqlx::query_scalar(
            "SELECT m.member_id FROM member.member m JOIN member.member_current v ON v.member_id = m.member_id \
             WHERE m.zitadel_sub = $1 AND v.left_at IS NULL",
        )
        .bind(zitadel_sub)
        .fetch_optional(pool)
        .await?)
    }

    /// Joins the member `zitadel_sub` to the office the roster finds them in by `query`, making the
    /// office on its first member, and answers the membership as it now stands. A member who already
    /// holds that place in that office adds no version.
    ///
    /// # Errors
    /// The store cannot be read or written.
    pub async fn claim(
        &self,
        pool: &PgPool,
        broker: &VerifyRealEstateBroker,
        zitadel_sub: &str,
        query: &BrokerVerifyQuery,
    ) -> anyhow::Result<Claim> {
        let Some(member_id) = self.member_id(pool, zitadel_sub).await? else {
            return Ok(Claim::NotAMember);
        };
        let Ok(verification) = broker.execute(query).await else {
            return Ok(Claim::RosterUnavailable);
        };
        let Some(found) = verification.found else {
            let checked = verification
                .checked
                .iter()
                .map(|source| source.as_str())
                .collect();
            return Ok(Claim::NoMatch(checked));
        };
        let Some(sigungu_code) = found.sigungu_code.as_deref() else {
            return Ok(Claim::OfficeNotInRoster);
        };
        let verified_by = if found.roster_member_id.is_some() {
            "registry"
        } else {
            "vworld_live"
        };
        let role = role(&found);
        let mut tx = pool.begin().await?;
        sqlx::query(
            "INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no) VALUES ($1, $2, $3) \
             ON CONFLICT (sigungu_code, registration_no) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(sigungu_code)
        .bind(&found.registration_no)
        .execute(&mut *tx)
        .await?;
        let brokerage_id: Uuid = sqlx::query_scalar(
            "SELECT brokerage_id FROM member.brokerage WHERE sigungu_code = $1 AND registration_no = $2",
        )
        .bind(sigungu_code)
        .bind(&found.registration_no)
        .fetch_one(&mut *tx)
        .await?;
        let current: Option<(i32, String, bool)> = sqlx::query_as(
            "SELECT version, role, active FROM member.brokerage_membership_current \
             WHERE brokerage_id = $1 AND member_id = $2",
        )
        .bind(brokerage_id)
        .bind(member_id)
        .fetch_optional(&mut *tx)
        .await?;
        if !current
            .as_ref()
            .is_some_and(|(_, held, active)| *active && held == role)
        {
            sqlx::query(
                "INSERT INTO member.brokerage_membership_version \
                 (brokerage_id, member_id, version, role, active, verified_by, verified_roster_member_id) \
                 VALUES ($1, $2, $3, $4, true, $5, $6)",
            )
            .bind(brokerage_id)
            .bind(member_id)
            .bind(current.map_or(1, |(version, _, _)| version + 1))
            .bind(role)
            .bind(verified_by)
            .bind(found.roster_member_id)
            .execute(&mut *tx)
            .await?;
        }
        let membership: Value = sqlx::query_scalar(&self.membership)
            .bind(brokerage_id)
            .bind(member_id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Claim::Joined(membership))
    }

    /// The office `brokerage_id` with its roster row's name and standing, or `None`.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn brokerage(
        &self,
        pool: &PgPool,
        brokerage_id: Uuid,
    ) -> anyhow::Result<Option<Value>> {
        Ok(sqlx::query_scalar(&self.brokerage)
            .bind(brokerage_id)
            .fetch_optional(pool)
            .await?)
    }

    /// `member_id`'s current place in `brokerage_id`, or `None` when they hold none: the answer a
    /// listing write asks before a broker writes an office's listing.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn membership(
        &self,
        pool: &PgPool,
        brokerage_id: Uuid,
        member_id: Uuid,
    ) -> anyhow::Result<Option<Value>> {
        Ok(sqlx::query_scalar(&self.membership)
            .bind(brokerage_id)
            .bind(member_id)
            .fetch_optional(pool)
            .await?)
    }
}

/// A member's role in an office, from the roster row that found them: an office's 대표 represents it,
/// a 중개보조원 assists, and every other registered person (공인중개사, 중개인) is a broker.
fn role(found: &BrokerMatch) -> &'static str {
    if found.position_name.as_deref() == Some("대표") {
        "representative"
    } else if found.member_kind_name.as_deref() == Some("중개보조원") {
        "assistant"
    } else {
        "broker"
    }
}

/// The body of a sign-up (`NewMember` of the contract).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewMember {
    /// A person or a company.
    pub kind: MemberKind,
    /// The member's own contact.
    pub contact: NewContact,
}

/// A member's kind.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemberKind {
    /// A person.
    Person,
    /// A company.
    Company,
}

impl MemberKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Company => "company",
        }
    }
}

/// A new contact's values (`NewContact` of the contract). No `Debug`: the values are personal.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewContact {
    /// The name.
    #[serde(default)]
    pub name: Option<String>,
    /// The e-mail to reach them at.
    #[serde(default)]
    pub email: Option<String>,
    /// The phone to reach them at.
    #[serde(default)]
    pub phone: Option<String>,
}

/// The body of an office claim (`BrokerageClaim` of the contract): checked, never kept.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerageClaim {
    /// The name on the roster.
    pub name: String,
    /// The 자격증번호, or none.
    #[serde(default)]
    pub license_no: Option<String>,
    /// The office's 등록번호, or none.
    #[serde(default)]
    pub registration_no: Option<String>,
}

/// What an office claim came to.
#[derive(Debug)]
pub enum Claim {
    /// The member holds the place: the membership as it now stands.
    Joined(Value),
    /// The sign-in has no member, or they left.
    NotAMember,
    /// The roster could not answer.
    RosterUnavailable,
    /// No one by that name and number: the sources that answered.
    NoMatch(Vec<&'static str>),
    /// Found only by the live register, which does not give the office's 시군구.
    OfficeNotInRoster,
}

impl Claim {
    /// The outcome's name, what a log may say of a claim.
    #[must_use]
    pub const fn outcome(&self) -> &'static str {
        match self {
            Self::Joined(_) => "joined",
            Self::NotAMember => "not_a_member",
            Self::RosterUnavailable => "roster_unavailable",
            Self::NoMatch(_) => "no_match",
            Self::OfficeNotInRoster => "office_not_in_roster",
        }
    }
}

/// Why a read of a person's values gave no answer.
#[derive(Debug)]
pub enum PersonalReadError {
    /// The store could not be read or written.
    Store(sqlx::Error),
    /// The read's audit event could not be written, so nothing is answered.
    Audit(sqlx::Error),
    /// The vault could not seal or open a contact's values.
    Vault(anyhow::Error),
}

impl std::fmt::Display for PersonalReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(error) => write!(f, "the member store failed: {error}"),
            Self::Audit(error) => write!(f, "the read's audit event could not be written: {error}"),
            Self::Vault(error) => write!(f, "the vault failed: {error:#}"),
        }
    }
}

impl std::error::Error for PersonalReadError {}

/// One audit event of source `member` in `tx`: `action` by `actor` on `object_id`, `after` what it touched.
async fn audit(
    tx: &mut PgConnection,
    action: &str,
    actor: &str,
    object_id: &str,
    after: &Value,
) -> Result<(), sqlx::Error> {
    let event_id = Uuid::now_v7();
    sqlx::query(
        "SELECT audit.append($1, now(), 'member', $2, $3, 'access', 'unlinked', NULL, $4, NULL, \
         true, NULL, 'member', $5, NULL, $6, NULL, NULL, NULL, 'succeeded', NULL, NULL)",
    )
    .bind(event_id)
    .bind(event_id.to_string())
    .bind(action)
    .bind(actor)
    .bind(object_id)
    .bind(after)
    .execute(&mut *tx)
    .await
    .map(|_| ())
}

/// Opens each sealed column of `contact` (as the store answers it: base64 of the ciphertext) in place.
async fn open_contact(vault: &dyn Vault, contact: &mut Value) -> anyhow::Result<()> {
    use base64::Engine as _;
    let Some(contact_id) = contact["contact_id"]
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
    else {
        return Ok(());
    };
    let member_id = contact["member_id"]
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        .context("a contact without its member, whose key sealed it")?;
    for column in SEALED_COLUMNS {
        if let Some(sealed) = contact[column].as_str() {
            // Postgres's base64 breaks a line every 76 characters.
            let sealed: String = sealed.split_whitespace().collect();
            let sealed = base64::engine::general_purpose::STANDARD
                .decode(sealed)
                .with_context(|| format!("a contact's sealed {column} is not base64"))?;
            contact[column] =
                Value::from(vault.open(member_id, column, contact_id, &sealed).await?);
        }
    }
    Ok(())
}

/// What every request reads.
#[derive(Clone)]
pub struct AppState {
    /// The `foundation` database: the `member` schema and the roster.
    pub pool: PgPool,
    /// The statements.
    pub queries: Arc<Queries>,
    /// Verifies a member's sign-in token.
    pub verifier: Arc<IdentityTokenVerifier>,
    /// Finds a person on the broker roster.
    pub broker: VerifyRealEstateBroker,
    /// Seals and opens a contact's values.
    pub vault: Arc<dyn Vault>,
    /// Records a member's leaving before the store forgets them.
    pub ledger: Arc<dyn erasure::ErasureLedger>,
}

/// The routes.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route(
            "/v1/members/me",
            get(me).post(sign_up).delete(erasure::leave),
        )
        .route("/v1/members/me/id", get(me_id))
        .route("/v1/members/me/brokerages", post(claim))
        .route("/v1/members/me/interests", get(inbox::interests))
        .route("/v1/consents/terms", get(consent::current_terms))
        .route(
            "/v1/members/me/consents",
            get(consent::consents).post(consent::consent),
        )
        .route(
            "/v1/members/me/interests/{target_kind}/{target_id}",
            put(inbox::take_interest).delete(inbox::drop_interest),
        )
        .route("/v1/members/me/notifications", get(inbox::notifications))
        .route("/v1/members/me/notifications/unread", get(inbox::unread))
        .route("/v1/members/me/notifications/read", post(inbox::read_all))
        .route(
            "/v1/members/me/notifications/{notification_id}/read",
            post(inbox::read),
        )
        .route("/v1/brokerages/{brokerage_id}", get(brokerage))
        .route(
            "/v1/brokerages/{brokerage_id}/members/{member_id}",
            get(membership),
        )
        .with_state(state)
}

/// The token of `Authorization: Bearer <token>`, or `None`.
#[must_use]
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

/// A read's answer: the object, `404` for none, `500` when the store failed.
fn found(read: anyhow::Result<Option<Value>>, what: &str) -> Response {
    match read {
        Ok(Some(value)) => Json(value).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(what, error = format!("{error:#}"), "a member read failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The subject of the request's sign-in token, or the answer that refuses it.
async fn subject(state: &AppState, headers: &HeaderMap) -> Result<String, StatusCode> {
    let token = bearer(headers).ok_or(StatusCode::UNAUTHORIZED)?;
    state.verifier.verify_subject(token).await.map_err(refused)
}

/// The answer to a token that did not verify.
fn refused(error: IdentityTokenVerificationError) -> StatusCode {
    match error {
        IdentityTokenVerificationError::Unauthorized => StatusCode::UNAUTHORIZED,
        IdentityTokenVerificationError::Infrastructure => {
            tracing::error!("the identity provider's keys could not be read");
            StatusCode::SERVICE_UNAVAILABLE
        }
    }
}

/// An answer that holds the member, as `status`; `none` when there is none.
fn personal(
    answer: Result<Option<Value>, PersonalReadError>,
    status: StatusCode,
    none: StatusCode,
) -> Response {
    match answer {
        Ok(Some(member)) => (status, Json(member)).into_response(),
        Ok(None) => none.into_response(),
        Err(PersonalReadError::Store(error)) => {
            tracing::error!(error = %error, "the member store failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
        Err(PersonalReadError::Audit(error)) => {
            tracing::error!(error = %error, "a member answer's audit event could not be written");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
        Err(PersonalReadError::Vault(error)) => {
            tracing::error!(
                error = format!("{error:#}"),
                "the vault could not seal or open a contact"
            );
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// `GET /v1/members/me`: the member the sign-in token names.
async fn me(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match subject(&state, &headers).await {
        Ok(subject) => personal(
            state
                .queries
                .member(&state.pool, state.vault.as_ref(), &subject)
                .await,
            StatusCode::OK,
            StatusCode::NOT_FOUND,
        ),
        Err(refused) => refused.into_response(),
    }
}

/// `GET /v1/members/me/id`: the sign-in token's member id alone (no personal value, no audit).
async fn me_id(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    found(
        state
            .queries
            .member_id(&state.pool, &subject)
            .await
            .map(|id| id.map(|member_id| json!({ "member_id": member_id }))),
        "member id",
    )
}

/// `POST /v1/members/me`: signs the sign-in token's person up; `409` when they already are a member.
async fn sign_up(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(new): Json<NewMember>,
) -> Response {
    match subject(&state, &headers).await {
        Ok(subject) => personal(
            state
                .queries
                .sign_up(&state.pool, state.vault.as_ref(), &subject, &new)
                .await,
            StatusCode::CREATED,
            StatusCode::CONFLICT,
        ),
        Err(refused) => refused.into_response(),
    }
}

/// `POST /v1/members/me/brokerages`: joins the member to the office the roster finds them in.
async fn claim(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<BrokerageClaim>,
) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    let query = match BrokerVerifyQuery::parse(
        &body.name,
        body.license_no.as_deref(),
        body.registration_no.as_deref(),
    ) {
        Ok(query) => query,
        Err(error) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "error": error.to_string() })),
            )
                .into_response()
        }
    };
    let claimed = state
        .queries
        .claim(&state.pool, &state.broker, &subject, &query)
        .await;
    let outcome = claimed.as_ref().map_or("failed", Claim::outcome);
    tracing::info!(outcome, "an office claim");
    match claimed {
        Ok(Claim::Joined(membership)) => Json(membership).into_response(),
        Ok(Claim::NotAMember) => StatusCode::NOT_FOUND.into_response(),
        Ok(Claim::RosterUnavailable) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        Ok(Claim::NoMatch(checked)) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "result": "no_match", "checked": checked })),
        )
            .into_response(),
        Ok(Claim::OfficeNotInRoster) => StatusCode::CONFLICT.into_response(),
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "an office claim failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// `GET /v1/brokerages/{brokerage_id}`: an office and its members (public).
async fn brokerage(State(state): State<AppState>, Path(brokerage_id): Path<Uuid>) -> Response {
    found(
        state.queries.brokerage(&state.pool, brokerage_id).await,
        "brokerage",
    )
}

/// `GET /v1/brokerages/{brokerage_id}/members/{member_id}`: `200` when the member holds a place in
/// the office now, `404` when not.
async fn membership(
    State(state): State<AppState>,
    Path((brokerage_id, member_id)): Path<(Uuid, Uuid)>,
) -> Response {
    found(
        state
            .queries
            .membership(&state.pool, brokerage_id, member_id)
            .await,
        "membership",
    )
}

/// A path parameter that is a UUID.
fn uuid_parameter(name: &str) -> Value {
    json!({ "name": name, "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } })
}

/// A JSON answer of the component `schema`.
fn answer(description: &str, schema: &str) -> Value {
    json!({
        "description": description,
        "content": { "application/json": { "schema": { "$ref": format!("#/components/schemas/{schema}") } } }
    })
}

/// A required JSON request body of the component `schema`.
fn body(schema: &str) -> Value {
    json!({
        "required": true,
        "content": { "application/json": { "schema": { "$ref": format!("#/components/schemas/{schema}") } } }
    })
}

/// The member API's `OpenAPI` 3.1 document (`generated/openapi/member.v1.json`): the contract's
/// resources with their `x-` keys and notes left out.
///
/// # Errors
/// The contract is not JSON or has no `$defs`.
// One JSON literal, the document's paths: splitting it would only scatter them.
#[allow(clippy::too_many_lines)]
pub fn openapi_document() -> anyhow::Result<Value> {
    let Some(Value::Object(schemas)) = schema()?.get_mut("$defs").map(Value::take) else {
        bail!("config/member.contract.json has no $defs");
    };
    let mut document = json!({
        "openapi": "3.1.0",
        "info": { "title": "Perfectory member API", "version": "1" },
        "paths": {
            "/v1/members/me": {
                "get": {
                    "operationId": "me",
                    "summary": "로그인한 회원 자신.",
                    "security": [{ "memberToken": [] }],
                    "responses": {
                        "200": answer("로그인 토큰이 가리키는 회원.", "Member"),
                        "401": { "description": "로그인 토큰이 없거나 검증되지 않았다." },
                        "404": { "description": "이 로그인의 회원이 없거나 탈퇴했다." },
                        "503": { "description": "로그인 토큰의 서명 키를 읽지 못했거나, 읽기 감사를 쓰지 못했다(감사 없이는 개인정보를 내보내지 않는다)." }
                    }
                },
                "post": {
                    "operationId": "signUp",
                    "summary": "가입: 로그인 토큰의 사람을 회원으로 만든다.",
                    "security": [{ "memberToken": [] }],
                    "requestBody": body("NewMember"),
                    "responses": {
                        "201": answer("새 회원.", "Member"),
                        "401": { "description": "로그인 토큰이 없거나 검증되지 않았다." },
                        "409": { "description": "이 로그인의 회원이 이미 있다." },
                        "503": { "description": "로그인 토큰의 서명 키를 읽지 못했거나, 감사를 쓰지 못했다(그러면 아무것도 남기지 않는다)." }
                    }
                },
                "delete": {
                    "operationId": "leave",
                    "summary": "탈퇴: 삭제 원장에 요청을 남기고 탈퇴 판을 쌓는다. 이때부터 회원은 없는 사람이다. 연락처·관심·알림·사무소 소속은 매일 삭제 run 이 지운다.",
                    "security": [{ "memberToken": [] }],
                    "responses": {
                        "202": { "description": "탈퇴를 받았다. 지우기는 다음 삭제 run 에서 끝난다." },
                        "401": { "description": "로그인 토큰이 없거나 검증되지 않았다." },
                        "404": { "description": "이 로그인의 회원이 없거나 탈퇴했다." },
                        "503": { "description": "로그인 토큰의 서명 키를 읽지 못했거나, 삭제 원장에 쓰지 못했다(그러면 탈퇴 판도 쌓지 않는다)." }
                    }
                }
            },
            "/v1/members/me/id": {
                "get": {
                    "operationId": "myMemberId",
                    "summary": "로그인한 회원의 id 만. 개인 값이 없어 감사하지 않는다. 다른 서비스의 쓰기가 작성자를 적는 데 쓴다.",
                    "security": [{ "memberToken": [] }],
                    "responses": {
                        "200": answer("회원 id.", "MemberRef"),
                        "401": { "description": "로그인 토큰이 없거나 검증되지 않았다." },
                        "404": { "description": "이 로그인의 회원이 없거나 탈퇴했다." },
                        "503": { "description": "로그인 토큰의 서명 키를 읽지 못했다." }
                    }
                }
            },
            "/v1/members/me/brokerages": {
                "post": {
                    "operationId": "claimBrokerage",
                    "summary": "사무소 들기: 중개사 명부에서 본인을 찾아 그 사무소의 소속이 된다. 이미 그 소속이면 그대로 답한다.",
                    "security": [{ "memberToken": [] }],
                    "requestBody": body("BrokerageClaim"),
                    "responses": {
                        "200": answer("지금의 소속.", "BrokerageMembership"),
                        "401": { "description": "로그인 토큰이 없거나 검증되지 않았다." },
                        "404": { "description": "이 로그인의 회원이 없거나 탈퇴했다." },
                        "409": { "description": "실시간 등록부에서만 찾았다. 명부에 사무소가 오른 뒤(하루 이틀) 다시 든다." },
                        "422": { "description": "질문이 틀렸거나(이름, 자격증번호·등록번호 중 하나), 명부에서 찾지 못했다." },
                        "503": { "description": "로그인 토큰의 서명 키나 명부를 읽지 못했다." }
                    }
                }
            },
            "/v1/brokerages/{brokerage_id}": {
                "get": {
                    "operationId": "brokerage",
                    "summary": "중개사무소 하나와 지금 소속된 회원. 상호와 영업 상태는 중개사 명부의 것.",
                    "parameters": [uuid_parameter("brokerage_id")],
                    "responses": {
                        "200": answer("중개사무소.", "Brokerage"),
                        "404": { "description": "그런 중개사무소가 없다." }
                    }
                }
            },
            "/v1/brokerages/{brokerage_id}/members/{member_id}": {
                "get": {
                    "operationId": "brokerageMembership",
                    "summary": "회원이 지금 이 중개사무소에 속해 있나. 매물 쓰기가 중개사의 소속을 묻는 곳.",
                    "parameters": [uuid_parameter("brokerage_id"), uuid_parameter("member_id")],
                    "responses": {
                        "200": answer("지금의 소속.", "BrokerageMembership"),
                        "404": { "description": "지금 속해 있지 않다." }
                    }
                }
            }
        },
        "components": {
            "schemas": schemas,
            "securitySchemes": {
                "memberToken": { "type": "http", "scheme": "bearer", "bearerFormat": "JWT", "description": "회원의 로그인 토큰 (Zitadel)." }
            }
        }
    });
    if let Some(Value::Object(paths)) = document.get_mut("paths") {
        paths.extend(inbox::openapi_paths());
        paths.extend(consent::openapi_paths());
    }
    publish(&mut document);
    Ok(document)
}

/// Leaves out the contract's `x-` keys and notes and points its `$defs` references at the components.
fn publish(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| !key.starts_with("x-") && key != "$comment");
            if let Some(Value::String(reference)) = map.get_mut("$ref") {
                *reference = reference.replace("#/$defs/", "#/components/schemas/");
            }
            map.values_mut().for_each(publish);
        }
        Value::Array(items) => items.iter_mut().for_each(publish),
        _ => {}
    }
}

/// The service's settings.
#[derive(Debug, clap::Args)]
pub struct MemberApiSettings {
    /// Where the service listens.
    #[arg(long = "listen", env = "FOUNDATION_PLATFORM_MEMBER_API_LISTEN", value_parser = non_blank, default_value = "127.0.0.1:8080")]
    pub listen: String,
    /// The `foundation` database, whose `member` schema is the store.
    #[arg(long = "database-url", env = foundation_shared_kernel::settings::names::MEMBER_API_DATABASE_URL, value_parser = non_blank)]
    pub database_url: String,
    /// The identity provider that signs members' tokens.
    #[arg(long = "oidc-issuer", env = "FOUNDATION_PLATFORM_MEMBER_API_OIDC_ISSUER", value_parser = non_blank)]
    pub oidc_issuer: String,
    /// The audiences a token may name, comma-separated (contract identity.audiences: the members' project for a
    /// member's token, the staff one for a service's notification).
    #[arg(long = "oidc-audience", env = "FOUNDATION_PLATFORM_MEMBER_API_OIDC_AUDIENCE", value_parser = non_blank)]
    pub oidc_audience: String,
    /// The KMS key a contact's columns are sealed with.
    #[arg(long = "contact-key", env = foundation_shared_kernel::settings::names::MEMBER_API_CONTACT_KEY, value_parser = non_blank)]
    pub contact_key: String,
    /// Each member's data key, wrapped, outside every database backup (`s3://<bucket>/<prefix>/`).
    #[arg(long = "contact-keys", env = foundation_shared_kernel::settings::names::MEMBER_API_CONTACT_KEYS, value_parser = non_blank)]
    pub contact_keys: String,
    /// The KMS HMAC key a phone is found by.
    #[arg(long = "lookup-key", env = foundation_shared_kernel::settings::names::MEMBER_API_LOOKUP_KEY, value_parser = non_blank)]
    pub lookup_key: String,
    /// The erasure ledger's request prefix (`s3://<bucket>/<prefix>/`).
    #[arg(long = "erasure-ledger", env = foundation_shared_kernel::settings::names::MEMBER_API_ERASURE_LEDGER, value_parser = non_blank)]
    pub erasure_ledger: String,
}

/// Serves until the process is stopped.
///
/// # Errors
/// The store does not connect, the issuer is not a URL the platform may call, the address does not
/// parse or bind, or the server fails.
pub async fn serve(settings: &MemberApiSettings) -> anyhow::Result<()> {
    let pool = PgPoolOptions::new()
        // The platform instance's one connection budget (aws-platform.contract.json database.connection_budget).
        .max_connections(4)
        .connect(&settings.database_url)
        .await
        .context("the member store does not connect")?;
    let verifier = IdentityTokenVerifier::new(
        &settings.oidc_issuer,
        settings.oidc_audience.as_str(),
        Duration::from_secs(2),
        Duration::from_secs(5),
    )
    .map_err(|error| anyhow::anyhow!("the token verifier: {error}"))?;
    let address: SocketAddr = settings
        .listen
        .parse()
        .with_context(|| format!("{} is not an address to listen on", settings.listen))?;
    let queries = Arc::new(Queries::from_contract(&schema()?)?);
    publish_terms(&pool, &terms(TERMS_CONTRACT)?).await?;
    let vault: Arc<dyn Vault> = Arc::new(
        vault::KmsVault::new(
            settings.contact_key.clone(),
            settings.lookup_key.clone(),
            &settings.contact_keys,
        )
        .await?,
    );
    canary::make(&pool, &*vault).await?;
    // shortcut: [scale-ledger S44] the roster alone; the live register gives no 시군구 to make an office from, so a person the
    // daily file has not loaded yet claims a day or two later. Add it once its answer carries the office key.
    let broker =
        VerifyRealEstateBroker::new(Arc::new(PgRealEstateBrokerRoster::new(pool.clone())), None);
    tokio::spawn(inbox::tell_listing_news(pool.clone()));
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(%address, "the member API listens");
    // shortcut: [scale-ledger S42] no graceful shutdown (a stop drops reads in flight), until the service is deployed.
    axum::serve(
        listener,
        router(AppState {
            pool,
            queries,
            verifier: Arc::new(verifier),
            broker,
            vault,
            ledger: Arc::new(erasure::S3Ledger::new(&settings.erasure_ledger).await?),
        }),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use axum::http::{header::AUTHORIZATION, HeaderMap, HeaderValue};

    use super::bearer;

    fn with(value: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, HeaderValue::from_static(value));
        headers
    }

    #[test]
    fn a_roster_row_names_the_members_role() {
        let found = |kind: &str, position: &str| catalog_domain::real_estate_broker::BrokerMatch {
            member_kind_name: Some(kind.to_owned()),
            position_name: Some(position.to_owned()),
            registration_no: "99999-2099-00001".to_owned(),
            office_name: None,
            office_status_name: None,
            data_reference_date: None,
            sigungu_code: Some("99999".to_owned()),
            roster_member_id: Some(1),
        };
        assert_eq!(super::role(&found("공인중개사", "대표")), "representative");
        assert_eq!(super::role(&found("공인중개사", "일반")), "broker");
        assert_eq!(super::role(&found("중개인", "일반")), "broker");
        assert_eq!(super::role(&found("중개보조원", "일반")), "assistant");
    }

    #[test]
    fn a_bearer_token_is_the_word_after_its_scheme() {
        assert_eq!(bearer(&with("Bearer abc.def")), Some("abc.def"));
        assert_eq!(bearer(&with("bearer  abc")), Some("abc"));
        assert_eq!(bearer(&with("Basic abc")), None);
        assert_eq!(bearer(&with("Bearer ")), None);
        assert_eq!(bearer(&HeaderMap::new()), None);
    }
}
