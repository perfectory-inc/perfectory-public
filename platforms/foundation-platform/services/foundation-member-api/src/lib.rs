//! The members-and-customers domain of the API platform.
//!
//! `config/member.contract.json` declares the resources; the `OpenAPI` document publishes them. The
//! store is the `member` schema of the platform's `foundation` database, which only this service's
//! role reaches. A broker office copies nothing from the national roster: each
//! read joins the roster's current row of the office's key, whose tables the contract
//! names (`x-member.roster`).

use std::{net::SocketAddr, sync::Arc, time::Duration};

use anyhow::{bail, ensure, Context};
use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{header::AUTHORIZATION, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use foundation_identity_token::{IdentityTokenVerificationError, IdentityTokenVerifier};
use foundation_shared_kernel::settings::non_blank;
use roster::PgRealEstateBrokerRoster;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgConnection, PgPool};
use uuid::Uuid;

pub mod business;
pub mod business_review;
pub mod canary;
pub mod certificate;
mod claim_decision;
mod consent;
pub mod erasure;
pub mod identity;
pub mod import;
pub mod import_documents;
mod inbox;
pub mod link;
pub mod nice;
mod office;
pub mod roster;
pub mod staff;
pub mod standing;
pub mod synthetic;
pub mod vault;
pub mod zitadel;

pub use consent::{invalid, Consented, Decided, Drafted, NewConsent, Staff, TermsDecision};
pub use inbox::{tell_decided_reports, tell_reviewed_listings, UNREAD_COUNT_CAP};
pub use office::{
    BrokerageClaim, BrokerageJoin, BrokerageRoleChange, Changed, Claim, Invited, Refusal,
};
use vault::{phone_digits, Vault};

/// The one definition of the domain's resources.
pub const CONTRACT: &str = include_str!("../../../config/member.contract.json");

/// The contract's `Contact` properties, the columns of `member.contact_version` a contact is read
/// from. The contract test holds the two equal: the only resource with personal values.
pub const CONTACT_COLUMNS: [&str; 5] = ["contact_id", "member_id", "name", "email", "phone"];

/// The contact columns that hold a person's values, sealed by the vault.
pub const SEALED_COLUMNS: [&str; 3] = ["name", "email", "phone"];

/// The roster holds the office `o` as 휴업: the membership answer's `suspended`, and a stopped office to the listings.
const ROSTER_SUSPENDED: &str = "coalesce(o.status_name IN ('휴업', '휴업연장'), false)";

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
    /// The refused office claims a member may have in a day (`x-member.claims.failures_per_day`).
    claim_failures_per_day: i64,
    /// The certificate photos a member may upload in a day (`x-member.certificates.per_day`).
    certificates_per_day: i64,
    /// The confidence (0–100) below which a field read from a certificate is the member's to check
    /// (`x-member.certificates.confidence_floor`).
    certificate_confidence_floor: f32,
    /// The days an office's invite code lasts (`x-member.invites.days`).
    invite_days: i32,
    /// The words of a broker office's trade name (`x-member.broker_office.trade_name_words`).
    broker_office_words: Vec<String>,
    /// The roster's name of an open office's standing (`x-member.broker_office.open_status_name`).
    broker_office_open: String,
    /// The words of a broker office's 주업태·주종목 (`x-member.broker_office.sector_words`).
    broker_sector_words: Vec<String>,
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

/// The positive whole number at `pointer` in `schema`.
fn positive(schema: &Value, pointer: &str) -> anyhow::Result<i64> {
    schema
        .pointer(pointer)
        .and_then(Value::as_i64)
        .filter(|number| *number > 0)
        .with_context(|| format!("config/member.contract.json has no positive number at {pointer}"))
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
            // `suspended`: the roster holds the office as 휴업, and the listing service takes no new listing from it.
            membership: format!(
                "SELECT {} || jsonb_build_object('suspended', {ROSTER_SUSPENDED}) \
                 FROM member.brokerage_membership_current s JOIN member.brokerage b USING (brokerage_id) \
                 LEFT JOIN {office} o ON o.sigungu_code = b.sigungu_code \
                 AND o.registration_no = b.registration_no AND o.retired_by_load_id IS NULL \
                 WHERE s.brokerage_id = $1 AND s.member_id = $2 AND s.active",
                membership_object("s")
            ),
            recipient_contacts: format!(
                "SELECT jsonb_build_object({contact}) \
                 FROM member.consent_terms_current t \
                 JOIN member.consent_current g ON g.terms_id = t.terms_id AND g.given \
                 JOIN member.member_current v ON v.member_id = g.member_id AND v.left_at IS NULL \
                 JOIN member.contact_current c ON c.contact_id = v.contact_id \
                 WHERE g.member_id <> member.canary_id() \
                 AND NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = g.member_id) AND t.kind = 'third_party' AND t.body->'recipients' @> jsonb_build_array(jsonb_build_object('recipient_id', $1::text)) \
                 ORDER BY g.member_id"
            ),
            claim_failures_per_day: positive(schema, "/x-member/claims/failures_per_day")?,
            invite_days: i32::try_from(positive(schema, "/x-member/invites/days")?)?,
            certificates_per_day: positive(schema, "/x-member/certificates/per_day")?,
            #[allow(clippy::cast_possible_truncation)] // a confidence, 0–100
            certificate_confidence_floor: schema
                .pointer("/x-member/certificates/confidence_floor")
                .and_then(Value::as_f64)
                .filter(|floor| (0.0..=100.0).contains(floor))
                .context("config/member.contract.json has no x-member.certificates.confidence_floor in 0–100")?
                as f32,
            broker_office_words: enumerated(schema, "/x-member/broker_office/trade_name_words")?,
            broker_sector_words: enumerated(schema, "/x-member/broker_office/sector_words")?,
            broker_office_open: schema
                .pointer("/x-member/broker_office/open_status_name")
                .and_then(Value::as_str)
                .context("config/member.contract.json has no x-member.broker_office.open_status_name")?
                .to_owned(),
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

    /// Signs `zitadel_sub` up as a member with their own contact and its `proof` (the HMAC of their CI, or a synthetic
    /// member's mark), and answers the new member, audited as `member.create` in the same transaction; `None` when the
    /// sign-in already has a member.
    ///
    /// # Errors
    /// The store cannot be written (another member holds `ci_hmac`), or the audit event cannot be written (then
    /// nothing is kept).
    pub async fn sign_up(
        &self,
        pool: &PgPool,
        vault: &dyn Vault,
        zitadel_sub: &str,
        new: &NewMember,
        proof: Option<Proof<'_>>,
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
        let proof = match proof {
            Some(Proof::Verified(ci_hmac)) => Some(
                sqlx::query(
                    "INSERT INTO member.identity_verification (member_id, ci_hmac, verified_at) VALUES ($1, $2, now())",
                )
                .bind(member_id)
                .bind(ci_hmac),
            ),
            Some(Proof::Synthetic(kind)) => Some(
                sqlx::query("INSERT INTO member.synthetic_member (member_id, kind) VALUES ($1, $2)")
                    .bind(member_id)
                    .bind(kind),
            ),
            None => None,
        };
        if let Some(proof) = proof {
            proof
                .execute(&mut *tx)
                .await
                .map_err(PersonalReadError::Store)?;
        }
        let member = self
            .audited_member(&mut tx, vault, zitadel_sub, "member.create")
            .await?;
        tx.commit().await.map_err(PersonalReadError::Audit)?;
        Ok(member)
    }

    /// Signs `zitadel_sub` up as the person whose CI's HMAC is `ci_hmac` (one person, one member): a member who holds
    /// it gets the sign-in's logins (`logins`, audited as `member.link` on them), else a new member holds it.
    ///
    /// # Errors
    /// The store, the audit event, the vault or the directory fails.
    pub async fn sign_up_verified(
        &self,
        pool: &PgPool,
        vault: &dyn Vault,
        logins: &dyn link::Logins,
        zitadel_sub: &str,
        new: &NewMember,
        ci_hmac: &[u8],
    ) -> Result<SignUp, PersonalReadError> {
        let signed_up: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT FROM member.member WHERE zitadel_sub = $1)")
                .bind(zitadel_sub)
                .fetch_one(pool)
                .await
                .map_err(PersonalReadError::Store)?;
        if signed_up {
            return Ok(SignUp::AlreadyMember);
        }
        // The verification of a member who left stays until the erasure run takes it (left_identity keeps its HMAC).
        let holder: Option<(Uuid, String, bool)> = sqlx::query_as(
            "SELECT m.member_id, m.zitadel_sub, c.left_at IS NOT NULL FROM member.identity_verification v \
             JOIN member.member m ON m.member_id = v.member_id \
             JOIN member.member_current c ON c.member_id = v.member_id WHERE v.ci_hmac = $1",
        )
        .bind(ci_hmac)
        .fetch_optional(pool)
        .await
        .map_err(PersonalReadError::Store)?;
        match holder {
            Some((_, _, true)) => Ok(SignUp::Leaving),
            Some((member_id, member_sub, false)) => {
                logins
                    .move_to(zitadel_sub, &member_sub)
                    .await
                    .map_err(PersonalReadError::Directory)?;
                let mut tx = pool.begin().await.map_err(PersonalReadError::Audit)?;
                let member_id = member_id.to_string();
                audit(
                    &mut tx,
                    "member.link",
                    &format!("member:{member_id}"),
                    &member_id,
                    &json!({ "logins": "moved" }),
                )
                .await
                .map_err(PersonalReadError::Audit)?;
                tx.commit().await.map_err(PersonalReadError::Audit)?;
                Ok(SignUp::Linked)
            }
            None => Ok(self
                .sign_up(
                    pool,
                    vault,
                    zitadel_sub,
                    new,
                    Some(Proof::Verified(ci_hmac)),
                )
                .await?
                .map_or(SignUp::AlreadyMember, SignUp::Joined)),
        }
    }

    /// The member who left whose verification named the same person as `member_id`'s, newest first, while the rejoin
    /// check keeps it (`rejoin_check`): a leaving resets no sign-up benefit and no sanction.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn rejoined(&self, pool: &PgPool, member_id: Uuid) -> anyhow::Result<Option<Uuid>> {
        Ok(sqlx::query_scalar(
            "SELECT l.member_id FROM member.identity_verification v \
             JOIN member.left_identity l ON l.ci_hmac = v.ci_hmac AND l.member_id <> v.member_id \
             WHERE v.member_id = $1 ORDER BY l.left_at DESC LIMIT 1",
        )
        .bind(member_id)
        .fetch_optional(pool)
        .await?)
    }

    /// The member who signs in as `zitadel_sub` and whether they hold an identity verification (a synthetic member's
    /// mark stands in for one), or `None`: no such member, or they left. No personal value, so no audit.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn member_ref(
        &self,
        pool: &PgPool,
        zitadel_sub: &str,
    ) -> anyhow::Result<Option<(Uuid, bool)>> {
        Ok(sqlx::query_as(
            "SELECT m.member_id, EXISTS (SELECT FROM member.identity_verification i WHERE i.member_id = m.member_id) \
             OR EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = m.member_id) \
             FROM member.member m JOIN member.member_current v ON v.member_id = m.member_id \
             WHERE m.zitadel_sub = $1 AND v.left_at IS NULL",
        )
        .bind(zitadel_sub)
        .fetch_optional(pool)
        .await?)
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

/// What a new member is signed up on.
pub enum Proof<'a> {
    /// The HMAC of the person's CI, from their identity verification.
    Verified(&'a [u8]),
    /// A synthetic member's kind (`load` or `temporary`, contract `identity.synthetic_members`).
    Synthetic(&'a str),
}

/// What a verified sign-up came to.
pub enum SignUp {
    /// A new member, as the store answers one.
    Joined(Value),
    /// The sign-in has a member already.
    AlreadyMember,
    /// A member holds the verification: the sign-in's logins are theirs now, and it signs in again as them.
    Linked,
    /// The member who holds the verification left and the erasure run has not taken it yet: a day later.
    Leaving,
}

/// The body of a sign-up (`NewMember` of the contract).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewMember {
    /// A person or a company.
    pub kind: MemberKind,
    /// The member's own contact.
    pub contact: NewContact,
    /// The identity verification's result token (본인인증), required: one person is one member, so a sign-in whose
    /// verification names a member gives that member its logins instead of becoming another.
    pub identity_token: String,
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

/// Why a read of a person's values gave no answer.
#[derive(Debug)]
pub enum PersonalReadError {
    /// The store could not be read or written.
    Store(sqlx::Error),
    /// The read's audit event could not be written, so nothing is answered.
    Audit(sqlx::Error),
    /// The vault could not seal or open a contact's values.
    Vault(anyhow::Error),
    /// The sign-in directory (Zitadel) could not move a sign-in's logins.
    Directory(anyhow::Error),
}

impl std::fmt::Display for PersonalReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(error) => write!(f, "the member store failed: {error}"),
            Self::Audit(error) => write!(f, "the read's audit event could not be written: {error}"),
            Self::Vault(error) => write!(f, "the vault failed: {error:#}"),
            Self::Directory(error) => write!(f, "the sign-in directory failed: {error:#}"),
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
        "SELECT member.audit($1, now(), 'member', $2, $3, 'access', 'unlinked', NULL, $4, NULL, \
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
    /// Starts identity verifications and redeems their tokens (NICE); none until the agency's client is in its secret,
    /// and a verification, a verified sign-up and every claim are then unavailable.
    pub identity: Option<Arc<dyn identity::IdentityVerifier>>,
    /// Moves a sign-in's logins to the member its verification names; none without the member-link machine user's
    /// token, and a verified sign-up is then unavailable.
    pub logins: Option<Arc<dyn link::Logins>>,
    /// Seals and opens a contact's values.
    pub vault: Arc<dyn Vault>,
    /// Records a member's leaving before the store forgets them.
    pub ledger: Arc<dyn erasure::ErasureLedger>,
    /// The staff routes' access (terms drafts and approvals, office placements); none without the staff audience, and
    /// those routes answer `503`.
    pub staff: Option<Arc<Staff>>,
    /// The tax office's record of businesses; none without the data.go.kr key, and a business claim is then unavailable.
    pub registry: Option<Arc<dyn business::BusinessRegistry>>,
    /// The tax office's 상태조회, asked when a business lists (the same registry); `None` without its key.
    pub standing: Option<Arc<dyn business::BusinessStatus>>,
    /// Reads a registration certificate's photo (Textract).
    pub reader: Arc<dyn certificate::TextReader>,
    /// Keeps a member's files beside their data key, gone when they are erased (a certificate's photo).
    pub files: Arc<dyn vault::MemberKeys>,
    /// The synthetic members' sign-ins, subject to kind (contract `identity.synthetic_members`).
    pub synthetic: Arc<std::collections::HashMap<String, String>>,
}

/// The routes.
// One route table: splitting it would only scatter the routes.
#[allow(clippy::too_many_lines)]
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route(
            "/v1/members/me",
            get(me).post(sign_up).delete(erasure::leave),
        )
        .route(
            "/v1/members/me/identity",
            post(identity::record_verification),
        )
        .route("/v1/members/me/id", get(me_id))
        .route(
            "/v1/members/me/brokerages",
            get(office::memberships).post(office::claim),
        )
        .route(
            "/v1/members/me/brokerages/{brokerage_id}/invite",
            get(office::current_invite).post(office::remake_invite),
        )
        .route(
            "/v1/members/me/brokerages/{brokerage_id}/members",
            get(office::office_members),
        )
        .route(
            "/v1/members/me/brokerages/{brokerage_id}/members/{member_id}",
            post(office::set_member_role),
        )
        .route(
            "/v1/members/me/brokerages/{brokerage_id}/members/{member_id}/remove",
            post(office::remove_member),
        )
        .route("/v1/brokerage-invites/{code}", get(office::invited))
        .route("/v1/brokerage-invites/{code}/join", post(office::join))
        .route(
            "/v1/members/me/identity-verifications",
            post(identity::start),
        )
        .route(
            "/v1/members/me/businesses",
            get(business::memberships).post(business::claim),
        )
        .route("/v1/members/me/business-claims", get(business::claims))
        .route(
            "/v1/members/me/business-certificates",
            post(certificate::upload).layer(DefaultBodyLimit::max(certificate::MAX_BYTES)),
        )
        .route("/v1/members/me/interests", get(inbox::interests))
        .route("/v1/consents/terms", get(consent::current_terms))
        .route("/v1/consents/terms/versions", get(consent::terms_versions))
        .route(
            "/v1/consents/terms/drafts",
            get(consent::drafts).post(consent::new_draft),
        )
        .route(
            "/v1/consents/terms/drafts/{draft_id}/revisions",
            post(consent::revise),
        )
        .route(
            "/v1/consents/terms/drafts/{draft_id}/decision",
            post(consent::decide),
        )
        .route(
            "/v1/members/me/consents/pending",
            get(consent::pending_terms),
        )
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
        .route("/v1/staff/members/lookup", post(staff::lookup))
        .route(
            "/v1/staff/members/{member_id}/business-certificates",
            get(certificate::staff_list),
        )
        .route(
            "/v1/staff/members/{member_id}/brokerages",
            get(staff::brokerages).post(staff::place),
        )
        .route(
            "/v1/staff/members/{member_id}/brokerages/{brokerage_id}/remove",
            post(staff::remove),
        )
        .route(
            "/v1/staff/members/{member_id}/businesses",
            get(business::staff_memberships).post(business::staff_place),
        )
        .route(
            "/v1/staff/members/{member_id}/businesses/{business_id}/remove",
            post(business::staff_remove),
        )
        .route(
            "/v1/staff/business-requests",
            get(business_review::staff_requests),
        )
        .route(
            "/v1/staff/business-requests/{claim_id}/decision",
            post(business_review::staff_decide),
        )
        .route("/v1/brokerages/{brokerage_id}", get(brokerage))
        .route(
            "/v1/brokerages/{brokerage_id}/members/{member_id}",
            get(membership),
        )
        .route(
            "/v1/businesses/{business_id}/members/{member_id}",
            get(business::membership),
        )
        .route(
            "/v1/businesses/{business_id}/standing",
            get(standing::business_standing),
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
        Err(PersonalReadError::Directory(error)) => {
            tracing::error!(
                error = format!("{error:#}"),
                "the sign-in directory could not move a sign-in's logins"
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

/// `GET /v1/members/me/id`: the sign-in token's member id and whether they hold an identity verification (no personal
/// value, no audit).
async fn me_id(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    found(
        synthetic::member_ref(&state, &subject).await.map(|found| {
            found.map(|(member_id, verified)| {
                json!({ "member_id": member_id, "identity_verified": verified })
            })
        }),
        "member id",
    )
}

/// `POST /v1/members/me`: signs the sign-in token's person up by their identity verification; `409` when they already
/// are a member. One person is one member: `409` `{"result":"linked"}` when a member holds the verification (the
/// sign-in's logins are theirs now, and it signs in again), `{"result":"leaving"}` while the one who held it is being
/// erased, `422` `{"result":"identity_refused"}` for a token the agency refused, `503` with no agency configured.
async fn sign_up(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(new): Json<NewMember>,
) -> Response {
    let subject = match subject(&state, &headers).await {
        Ok(subject) => subject,
        Err(refused) => return refused.into_response(),
    };
    let (Some(verifier), Some(logins)) = (state.identity.as_deref(), state.logins.as_deref())
    else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let person = match verifier.verify(&subject, &new.identity_token).await {
        Ok(person) => person,
        Err(identity::IdentityError::Refused) => {
            return (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "result": "identity_refused" })),
            )
                .into_response()
        }
        Err(identity::IdentityError::Unavailable(why)) => {
            tracing::warn!(why, "the identity verification agency could not be asked");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let ci_hmac = match state.vault.identity(&person.ci).await {
        Ok(ci_hmac) => ci_hmac,
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "the vault could not keep a CI"
            );
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    drop(person);
    let outcome = state
        .queries
        .sign_up_verified(
            &state.pool,
            state.vault.as_ref(),
            logins,
            &subject,
            &new,
            &ci_hmac,
        )
        .await;
    let held =
        |result: &str| (StatusCode::CONFLICT, Json(json!({ "result": result }))).into_response();
    match outcome {
        Ok(SignUp::Joined(member)) => (StatusCode::CREATED, Json(member)).into_response(),
        Ok(SignUp::AlreadyMember) => StatusCode::CONFLICT.into_response(),
        Ok(SignUp::Linked) => held("linked"),
        Ok(SignUp::Leaving) => held("leaving"),
        Err(error) => personal(Err(error), StatusCode::CREATED, StatusCode::CONFLICT),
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
                    "summary": "가입: 로그인 토큰의 사람을 본인인증(필수)으로 회원으로 만든다. 한 사람은 한 회원.",
                    "security": [{ "memberToken": [] }],
                    "requestBody": body("NewMember"),
                    "responses": {
                        "201": answer("새 회원.", "Member"),
                        "401": { "description": "로그인 토큰이 없거나 검증되지 않았다." },
                        "409": { "description": "이 로그인의 회원이 이미 있다. 한 사람은 한 회원: result linked 는 그 본인인증의 회원이 이미 있어 이 로그인 수단을 그 회원에 붙였다(다시 로그인하면 그 회원), result leaving 은 그 회원이 탈퇴해 지우는 중(다음 날 가입)." },
                        "422": { "description": "result identity_refused: 본인인증 기관이 토큰을 받지 않았다(위조·재사용·만료)." },
                        "503": { "description": "로그인 토큰의 서명 키를 읽지 못했거나, 감사를 쓰지 못했다(그러면 아무것도 남기지 않는다). 또는 본인인증 기관이나 로그인 디렉터리(Zitadel)에 닿지 못했거나 아직 설정되지 않았다(계약 전 값 없음: 가입도 받지 않는다)." }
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
                    "summary": "로그인한 회원의 id 와 본인인증을 가졌는지. 개인 값이 없어 감사하지 않는다. 다른 서비스의 쓰기가 작성자를 적는 데, 웹이 본인인증 없는 회원(옛 공짱에서 CI 없이 가져온 회원)에게 본인인증을 받는 데 쓴다.",
                    "security": [{ "memberToken": [] }],
                    "responses": {
                        "200": answer("회원 id.", "MemberRef"),
                        "401": { "description": "로그인 토큰이 없거나 검증되지 않았다." },
                        "404": { "description": "이 로그인의 회원이 없거나 탈퇴했다." },
                        "503": { "description": "로그인 토큰의 서명 키를 읽지 못했다." }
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
                "memberToken": { "type": "http", "scheme": "bearer", "bearerFormat": "JWT", "description": "회원의 로그인 토큰 (Zitadel)." },
                "staffToken": { "type": "http", "scheme": "bearer", "bearerFormat": "JWT", "description": "직원의 토큰 (Zitadel 직원 프로젝트, 더니어가 옮긴다). 경로마다 역할: 약관은 x-member.terms_staff, 사무소 소속은 x-member.office_staff." }
            }
        }
    });
    if let Some(Value::Object(paths)) = document.get_mut("paths") {
        paths.extend(inbox::openapi_paths());
        paths.extend(consent::openapi_paths());
        paths.extend(office::openapi_paths());
        paths.extend(staff::openapi_paths());
        paths.extend(business::openapi_paths());
        paths.extend(business_review::openapi_paths());
        paths.extend(standing::openapi_paths());
        paths.extend(certificate::openapi_paths());
        paths.extend(identity::openapi_paths());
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
    /// The audiences a token may name, comma-separated (contract identity.audiences: the members' project alone).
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
    /// The data.go.kr service key a business claim asks the National Tax Service with; with none it is unavailable.
    #[arg(long = "data-go-kr-service-key", env = "DATA_GO_KR_SERVICE_KEY", hide_env_values = true, value_parser = non_blank)]
    pub data_go_kr_service_key: Option<String>,
    /// Zitadel's user service by its private name (the identity service's, contract identity.internal), for a sign-in's
    /// logins to move to the member its verification names; with no URL a verified sign-up is unavailable.
    #[arg(long = "zitadel-url", env = foundation_shared_kernel::settings::names::MEMBER_API_ZITADEL_URL, value_parser = non_blank)]
    pub zitadel_url: Option<String>,
    /// The member-link machine user's token (the members' organization's user manager alone).
    #[arg(long = "zitadel-token", env = foundation_shared_kernel::settings::names::MEMBER_API_ZITADEL_TOKEN, value_parser = non_blank, requires = "zitadel_url")]
    pub zitadel_token: Option<String>,
    /// The organization members sign in to.
    #[arg(long = "zitadel-organization", env = foundation_shared_kernel::settings::names::MEMBER_API_ZITADEL_ORGANIZATION, value_parser = non_blank, requires = "zitadel_url")]
    pub zitadel_organization: Option<String>,
    /// The staff project's audience (contract identity.audiences: the identity results' `project_id`), for staff to write
    /// and approve terms versions in the console; with none those routes answer `503`.
    #[arg(long = "staff-audience", env = "FOUNDATION_PLATFORM_MEMBER_API_STAFF_AUDIENCE", value_parser = non_blank)]
    pub staff_audience: Option<String>,
    /// NICE's client, the secret's JSON (contract `member_api.identity_agency_secret`): `{}` until the contract's values
    /// are put, and identity verification then answers `503`.
    #[arg(
        long = "identity-agency",
        env = "FOUNDATION_PLATFORM_MEMBER_API_IDENTITY_AGENCY",
        hide_env_values = true
    )]
    pub identity_agency: Option<String>,
    /// The origins a verification may send the person back to, comma-separated (contract `browser_origins`).
    #[arg(long = "identity-return-origins", env = "FOUNDATION_PLATFORM_MEMBER_API_IDENTITY_RETURN_ORIGINS", value_parser = non_blank)]
    pub identity_return_origins: Option<String>,
    /// The synthetic members' sign-ins, a JSON object of subject to kind (the member link secret's `synthetic`).
    #[arg(long = "synthetic", env = "FOUNDATION_PLATFORM_MEMBER_API_SYNTHETIC", value_parser = non_blank)]
    pub synthetic: Option<String>,
}

/// The identity verification agency the settings name: none while NICE's secret is `{}` or absent.
///
/// # Errors
/// The secret holds one value without the other, no return origin is given, or the HTTP client cannot be built.
fn identity(
    settings: &MemberApiSettings,
) -> anyhow::Result<Option<Arc<dyn identity::IdentityVerifier>>> {
    let Some(client) = settings
        .identity_agency
        .as_deref()
        .map(nice::client)
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    let origins = settings
        .identity_return_origins
        .as_deref()
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|origin| !origin.is_empty())
        .map(str::to_owned)
        .collect();
    Ok(Some(Arc::new(nice::Nice::new(
        nice::NICE_URL,
        client,
        origins,
    )?)))
}

/// The sign-in directory the settings name: none without its URL, and then all three.
///
/// # Errors
/// The URL comes without the token or the organization, the issuer has no host, or the HTTP client cannot be built.
fn logins(settings: &MemberApiSettings) -> anyhow::Result<Option<Arc<dyn link::Logins>>> {
    let Some(url) = &settings.zitadel_url else {
        return Ok(None);
    };
    let (Some(token), Some(organization)) =
        (&settings.zitadel_token, &settings.zitadel_organization)
    else {
        bail!("the Zitadel URL comes with its token and organization");
    };
    let issuer_host = reqwest::Url::parse(&settings.oidc_issuer)
        .ok()
        .and_then(|issuer| issuer.host_str().map(str::to_owned))
        .context("the issuer names no host")?;
    let api = zitadel::Api::new(url.clone(), issuer_host, token.clone())?;
    Ok(Some(Arc::new(link::ZitadelLogins::new(
        api,
        organization.clone(),
    ))))
}

/// The staff who write and approve terms versions, when the settings name the staff audience: the contract's
/// `x-member.terms_staff` roles.
///
/// # Errors
/// The contract names no roles, or the verifier cannot be built.
fn staff(settings: &MemberApiSettings, contract: &Value) -> anyhow::Result<Option<Arc<Staff>>> {
    let Some(audience) = &settings.staff_audience else {
        return Ok(None);
    };
    let roles: std::collections::BTreeSet<String> =
        serde_json::from_value(contract["x-member"]["terms_staff"].clone())
            .context("config/member.contract.json x-member.terms_staff")?;
    ensure!(!roles.is_empty(), "x-member.terms_staff names no role");
    let office_roles: std::collections::BTreeSet<String> =
        serde_json::from_value(contract["x-member"]["office_staff"].clone())
            .context("config/member.contract.json x-member.office_staff")?;
    ensure!(
        !office_roles.is_empty(),
        "x-member.office_staff names no role"
    );
    let verifier = IdentityTokenVerifier::new(
        &settings.oidc_issuer,
        audience.as_str(),
        Duration::from_secs(2),
        Duration::from_secs(5),
    )
    .map_err(|error| anyhow::anyhow!("the staff token verifier: {error}"))?;
    Ok(Some(Arc::new(Staff {
        verifier,
        roles,
        office_roles,
    })))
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
    let contract = schema()?;
    let queries = Arc::new(Queries::from_contract(&contract)?);
    let staff = staff(settings, &contract)?;
    let vault: Arc<dyn Vault> = Arc::new(
        vault::KmsVault::new(
            settings.contact_key.clone(),
            settings.lookup_key.clone(),
            &settings.contact_keys,
        )
        .await?,
    );
    canary::make(&pool, &*vault).await?;
    let logins = logins(settings)?;
    // shortcut: [scale-ledger S44] the roster alone; the live register gives no 시군구 to make an office from, so a person the
    // daily file has not loaded yet claims a day or two later. Add it once its answer carries the office key.
    // One registry, so a claim's 진위확인 and a listing's 상태조회 share the tax office's one pace.
    let nts = settings
        .data_go_kr_service_key
        .clone()
        .map(|key| business::NtsRegistry::new(business::NTS_VALIDATE_URL, key).map(Arc::new))
        .transpose()?;
    let registry = nts
        .clone()
        .map(|nts| -> Arc<dyn business::BusinessRegistry> { nts });
    let standing = nts.map(|nts| -> Arc<dyn business::BusinessStatus> { nts });
    let broker =
        VerifyRealEstateBroker::new(Arc::new(PgRealEstateBrokerRoster::new(pool.clone())), None);
    let agency = identity(settings)?;
    tokio::spawn(inbox::tell_listing_news(pool.clone()));
    tokio::spawn(business::decide_claims(pool.clone(), queries.clone()));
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
            identity: agency,
            registry,
            standing,
            logins,
            vault,
            ledger: Arc::new(erasure::S3Ledger::new(&settings.erasure_ledger).await?),
            staff,
            reader: Arc::new(certificate::Textract::new().await),
            files: Arc::new(vault::S3MemberKeys::new(&settings.contact_keys).await?),
            synthetic: Arc::new(synthetic::kinds(settings.synthetic.as_deref())?),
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
    fn a_bearer_token_is_the_word_after_its_scheme() {
        assert_eq!(bearer(&with("Bearer abc.def")), Some("abc.def"));
        assert_eq!(bearer(&with("bearer  abc")), Some("abc"));
        assert_eq!(bearer(&with("Basic abc")), None);
        assert_eq!(bearer(&with("Bearer ")), None);
        assert_eq!(bearer(&HeaderMap::new()), None);
    }
}
