//! The members-and-customers domain of the API platform.
//!
//! `config/member.contract.json` declares the resources; the `OpenAPI` document publishes them. The
//! store is the `member` schema of the platform's `foundation` database, which only this service's
//! role reaches. A broker office copies nothing from the national roster: each
//! read joins the roster's current row of the office's key, whose tables the contract
//! names (`x-member.roster`).

use std::{sync::Arc, time::Duration};

use anyhow::{anyhow, bail, Context};
use axum::{extract::State, http::StatusCode};
use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use foundation_identity_token::IdentityTokenVerifier;
use foundation_shared_kernel::settings::non_blank;
use roster::PgRealEstateBrokerRoster;
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::{Caller, Identities, Json, Problem, SignedIn};
use sqlx::{postgres::PgPoolOptions, PgConnection, PgPool};
use uuid::Uuid;

pub mod business;
pub mod business_document;
pub mod business_review;
pub mod canary;
pub mod certificate;
mod claim_decision;
mod consent;
mod contract;
pub mod document;
pub mod erasure;
pub mod identity;
pub mod import;
pub mod import_documents;
pub mod import_listings;
pub mod import_logins;
mod inbox;
pub mod inquiry;
pub mod link;
pub mod nice;
mod office;
pub mod paper_check;
mod paper_review;
pub mod papers;
mod refusal;
pub mod roster;
mod routes;
pub mod sign_in;
pub mod staff;
pub mod standing;
pub mod suspension;
pub mod synthetic;
pub mod title_deed;
pub mod vault;
pub mod zitadel;

pub use consent::{invalid, Consented, Decided, Decision, Drafted, NewConsent, TermsDecision};
pub use inbox::{tell_decided_reports, tell_reviewed_listings, UNREAD_COUNT_CAP};
pub use office::{
    BrokerageClaim, BrokerageJoin, BrokerageRoleChange, Changed, Claim, Invited, Refusal,
};
pub use routes::{openapi_document, router, ActingMembers, GONGZZANG, LISTING};
use vault::{phone_digits, Vault};

pub use refusal::Reason;

/// What a handler answers: JSON, or the refusal.
type Answer<T = Json<Value>> = Result<T, Problem>;

/// The one definition of the domain's resources.
pub const CONTRACT: &str = include_str!("../../../config/member.contract.json");

/// The contract's `Contact` properties, the columns of `member.contact_version` a contact is read
/// from. The contract test holds the two equal: the only resource with personal values.
pub const CONTACT_COLUMNS: [&str; 5] = ["contact_id", "member_id", "name", "email", "phone"];

/// The contact columns that hold a person's values, sealed by the vault.
pub const SEALED_COLUMNS: [&str; 3] = ["name", "email", "phone"];

/// The roster holds the office `b` as 휴업 or 업무정지 (its row now, `o`), or held it and leaves it out now.
///
/// The membership answer's `suspended`, and a stopped office to the listings. Its members stay (owner 2026-12-24).
const ROSTER_SUSPENDED: &str = "CASE WHEN o.registration_no IS NULL \
    THEN EXISTS (SELECT FROM member.real_estate_broker_office r \
                 WHERE r.sigungu_code = b.sigungu_code AND r.registration_no = b.registration_no) \
    ELSE coalesce(o.status_name IN ('휴업', '휴업연장', '업무정지'), false) END";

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
    /// The kinds each action asks (`x-member.consents`).
    consent_actions: std::collections::BTreeMap<String, consent::Action>,
    /// The refused office claims a member may have in a day (`x-member.claims.failures_per_day`).
    claim_failures_per_day: i64,
    /// The members whose claim this process is answering ([`business::Answering`]).
    answering: std::sync::Mutex<std::collections::HashSet<uuid::Uuid>>,
    /// The certificate photos a member may upload in a day (`x-member.certificates.per_day`).
    certificates_per_day: i64,
    /// The pages a certificate may have (`x-member.certificates.pages`).
    certificate_pages: usize,
    /// The confidence (0–100) below which a field read from a certificate is the member's to check
    /// (`x-member.certificates.confidence_floor`).
    certificate_confidence_floor: f32,
    /// The days an office's invite code lasts (`x-member.invites.days`).
    invite_days: i32,
    /// The documents a company agent may upload in a day (`x-member.business_documents.per_day`).
    business_documents_per_day: i64,
    /// The pages a document may have (`x-member.business_documents.pages`).
    pub document_pages: usize,
    /// The pages read in a day (`x-member.papers`).
    pub days_reading: papers::DaysReading,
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
            answering: std::sync::Mutex::default(),
            me: format!(
                "SELECT jsonb_build_object('member_id', m.member_id, 'kind', m.kind, 'joined_at', m.joined_at, \
                 'contact', (SELECT jsonb_build_object({contact}) FROM member.contact_current c WHERE c.contact_id = m.contact_id), \
                 'brokerages', {}) FROM member.acting_member m WHERE m.zitadel_sub = $1",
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
            // `suspended`: the roster holds the office as 휴업 or 업무정지 or leaves it out, and the listing service takes no new listing from it;
            // `representative_member_id`: whose an 중개보조원's listing is (its 담당자 is the office's 대표).
            membership: format!(
                "SELECT {} || jsonb_build_object('suspended', {ROSTER_SUSPENDED}, 'representative_member_id', \
                 (SELECT r.member_id FROM member.brokerage_membership_current r WHERE r.brokerage_id = s.brokerage_id \
                  AND r.active AND r.role = 'representative' ORDER BY r.member_id LIMIT 1)) \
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
            certificate_pages: positive(schema, "/x-member/certificates/pages")?.try_into()?,
            #[allow(clippy::cast_possible_truncation)] // a confidence, 0–100
            certificate_confidence_floor: schema
                .pointer("/x-member/certificates/confidence_floor")
                .and_then(Value::as_f64)
                .filter(|floor| (0.0..=100.0).contains(floor))
                .context("config/member.contract.json has no x-member.certificates.confidence_floor in 0–100")?
                as f32,
            business_documents_per_day: positive(schema, "/x-member/business_documents/per_day")?,
            document_pages: positive(schema, "/x-member/business_documents/pages")?.try_into()?,
            days_reading: papers::DaysReading {
                all: positive(schema, "/x-member/papers/read_pages_per_day")?,
                each: positive(schema, "/x-member/papers/read_pages_per_member")?,
            },
            broker_office_words: enumerated(schema, "/x-member/broker_office/trade_name_words")?,
            broker_sector_words: enumerated(schema, "/x-member/broker_office/sector_words")?,
            broker_office_open: schema
                .pointer("/x-member/broker_office/open_status_name")
                .and_then(Value::as_str)
                .context("config/member.contract.json has no x-member.broker_office.open_status_name")?
                .to_owned(),
            target_kinds: enumerated(schema, "/$defs/Interest/properties/target_kind/enum")?,
            notification_kinds: enumerated(schema, "/$defs/Notification/properties/kind/enum")?,
            consent_actions: consent::actions(schema)?,
        })
    }

    /// The member who signs in as `zitadel_sub`, or `None`: no such member, one who left or one suspended. The answer
    /// holds their contact, so it is audited before it is given: one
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
        let mut reads = pool.acquire().await.map_err(PersonalReadError::Store)?;
        let Some(mut member) = self.sealed_member(&mut reads, zitadel_sub).await? else {
            return Ok(None);
        };
        // Opening asks S3 and KMS: no connection waits with it.
        drop(reads);
        open_contact(vault, &mut member["contact"])
            .await
            .map_err(PersonalReadError::Vault)?;
        let mut tx = pool.begin().await.map_err(PersonalReadError::Audit)?;
        audit_contact(&mut tx, &member, "member.read").await?;
        tx.commit().await.map_err(PersonalReadError::Audit)?;
        Ok(Some(member))
    }

    /// The contacts the recipient `recipient_id` may see: none unless the current third-party
    /// terms version lists it. A non-empty answer is audited as one `customer.read` event, actor the recipient,
    /// naming every member it holds, before it is given.
    ///
    /// # Errors
    /// The store cannot be read, a contact cannot be opened, or the audit event cannot be written.
    pub async fn recipient_contacts(
        &self,
        pool: &PgPool,
        vault: &dyn Vault,
        recipient_id: &str,
    ) -> Result<Vec<Value>, PersonalReadError> {
        let mut contacts: Vec<Value> = sqlx::query_scalar(&self.recipient_contacts)
            .bind(recipient_id)
            .fetch_all(pool)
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
        let mut tx = pool.begin().await.map_err(PersonalReadError::Audit)?;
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

    /// The member `zitadel_sub`, their contact still sealed.
    async fn sealed_member(
        &self,
        reads: &mut PgConnection,
        zitadel_sub: &str,
    ) -> Result<Option<Value>, PersonalReadError> {
        sqlx::query_scalar(&self.me)
            .bind(zitadel_sub)
            .fetch_optional(&mut *reads)
            .await
            .map_err(PersonalReadError::Store)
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
        let signed_up: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT FROM member.member WHERE zitadel_sub = $1)")
                .bind(zitadel_sub)
                .fetch_one(pool)
                .await
                .map_err(PersonalReadError::Store)?;
        if signed_up {
            return Ok(None);
        }
        // Sealing asks S3 and KMS, so it is done before the transaction. Of two sign-ups at one moment one is kept; the
        // other leaves a data key that opens nothing.
        let (member_id, contact_id) = (Uuid::now_v7(), Uuid::now_v7());
        let sealed = SealedContact::of(vault, member_id, contact_id, &new.contact).await?;
        let mut tx = pool.begin().await.map_err(PersonalReadError::Store)?;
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
        sqlx::query(
            "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone, phone_lookup) \
             VALUES ($1, 1, $2, $3, $4, $5, $6)",
        )
        .bind(contact_id)
        .bind(member_id)
        .bind(sealed.name)
        .bind(sealed.email)
        .bind(sealed.phone)
        .bind(sealed.phone_lookup)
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
        for terms_id in &new.consents {
            consent::record(&mut tx, member_id, terms_id, true)
                .await
                .map_err(PersonalReadError::Store)?;
        }
        let proof = match proof {
            Some(Proof::Verified(ci_hmac, name_hash)) => Some(
                sqlx::query(
                    "INSERT INTO member.identity_verification (member_id, ci_hmac, name_hash, verified_at) \
                     VALUES ($1, $2, $3, now())",
                )
                .bind(member_id)
                .bind(ci_hmac)
                .bind(name_hash),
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
        let member = self.sealed_member(&mut tx, zitadel_sub).await?;
        let Some(mut member) = member else {
            return Ok(None);
        };
        audit_contact(&mut tx, &member, "member.create").await?;
        tx.commit().await.map_err(PersonalReadError::Audit)?;
        open_contact(vault, &mut member["contact"])
            .await
            .map_err(PersonalReadError::Vault)?;
        Ok(Some(member))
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
        (ci_hmac, name_hash): (&[u8], &[u8]),
    ) -> Result<SignUp, PersonalReadError> {
        // The sign-in of a member who left stays until the erasure run deletes it, and is no member's till then.
        let left: Option<bool> = sqlx::query_scalar(
            "SELECT c.left_at IS NOT NULL FROM member.member m \
             JOIN member.member_current c USING (member_id) WHERE m.zitadel_sub = $1",
        )
        .bind(zitadel_sub)
        .fetch_optional(pool)
        .await
        .map_err(PersonalReadError::Store)?;
        match left {
            Some(true) => return Ok(SignUp::Leaving),
            Some(false) => return Ok(SignUp::AlreadyMember),
            None => {}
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
                    Some(Proof::Verified(ci_hmac, name_hash)),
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
    /// mark stands in for one), or `None`: no such member now. No personal value, so no audit.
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
             FROM member.acting_member m WHERE m.zitadel_sub = $1",
        )
        .bind(zitadel_sub)
        .fetch_optional(pool)
        .await?)
    }

    /// The id of the member who signs in as `zitadel_sub`, or `None`: no such member now. No
    /// personal value, so no audit: what a write elsewhere (a listing) names its author by.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn member_id(
        &self,
        pool: &PgPool,
        zitadel_sub: &str,
    ) -> anyhow::Result<Option<Uuid>> {
        Ok(
            sqlx::query_scalar("SELECT member_id FROM member.acting_member WHERE zitadel_sub = $1")
                .bind(zitadel_sub)
                .fetch_optional(pool)
                .await?,
        )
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
    /// The HMAC of the person's CI and the keyed hash of the name the agency returned, from their identity
    /// verification.
    Verified(&'a [u8], &'a [u8]),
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
    /// The member who holds the sign-in or the verification left and the erasure run has not taken it yet: once their
    /// days (`after_leave_days`) are over.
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
    /// The current versions consented to: every required one of `membership` and any offered one chosen.
    pub consents: Vec<String>,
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
    let staff = actor.starts_with("staff:");
    let noted = staff.then(|| foundation_shared_kernel::staff_address::noted(after));
    let after = noted.as_ref().unwrap_or(after);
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

/// A contact as the store keeps it: each value sealed with its member's key, and what a phone is found by.
struct SealedContact {
    name: Option<Vec<u8>>,
    email: Option<Vec<u8>>,
    phone: Option<Vec<u8>>,
    phone_lookup: Option<Vec<u8>>,
}

impl SealedContact {
    async fn of(
        vault: &dyn Vault,
        member_id: Uuid,
        contact_id: Uuid,
        contact: &NewContact,
    ) -> Result<Self, PersonalReadError> {
        let given = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        // shortcut: a phone with no digit is dropped as no phone, until sign-up answers 422 for a malformed contact.
        let phone = given(&contact.phone).filter(|phone| !phone_digits(phone).is_empty());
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
        let phone_lookup = match &phone {
            Some(phone) => Some(
                vault
                    .lookup(phone)
                    .await
                    .map_err(PersonalReadError::Vault)?,
            ),
            None => None,
        };
        Ok(Self {
            name: seal("name", given(&contact.name)).await?,
            email: seal("email", given(&contact.email)).await?,
            phone: seal("phone", phone).await?,
            phone_lookup,
        })
    }
}

/// Audits as `action`, in `tx`, that `member`'s contact is given to them.
async fn audit_contact(
    tx: &mut PgConnection,
    member: &Value,
    action: &str,
) -> Result<(), PersonalReadError> {
    let member_id = member["member_id"].as_str().unwrap_or_default();
    audit(
        tx,
        action,
        &format!("member:{member_id}"),
        member_id,
        &json!({ "attributes": ["contact"] }),
    )
    .await
    .map_err(PersonalReadError::Audit)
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
    /// The tax office's record of businesses; none without the data.go.kr key, and a business claim is then unavailable.
    pub registry: Option<Arc<dyn business::BusinessRegistry>>,
    /// The tax office's 상태조회, asked when a business lists (the same registry); `None` without its key.
    pub standing: Option<Arc<dyn business::BusinessStatus>>,
    /// Opens, reads, paints and keeps members' papers.
    pub papers: Arc<papers::Papers>,
    /// The synthetic members' sign-ins, subject to kind (contract `identity.synthetic_members`).
    pub synthetic: Arc<std::collections::HashMap<String, String>>,
    /// The members' sign-in on the product's own screens; none without the login client's token, and those routes
    /// answer `503`.
    pub sign_in: Option<Arc<sign_in::SignIn>>,
    /// Customers' mail; none without its bucket, and the inquiry routes answer `503`.
    pub mailbox: Option<Arc<dyn inquiry::Mailbox>>,
}

impl AppState {
    /// The sign-in directory, once it is set up.
    ///
    /// # Errors
    /// It is not.
    fn directory(&self) -> Result<&dyn link::Logins, Problem> {
        self.logins
            .as_deref()
            .ok_or_else(|| Problem::unavailable(anyhow!("no sign-in directory is set up")))
    }
}

/// 로그인한 회원 자신.
#[utoipa::path(
    get,
    path = "/v1/members/me",
    operation_id = "me",
    responses(
        (status = 200, description = "로그인 토큰이 가리키는 회원.", body = contract::Member),
    )
)]
async fn me(State(state): State<AppState>, caller: Caller<SignedIn>) -> Answer {
    let vault = state.vault.as_ref();
    let member = state
        .queries
        .member(&state.pool, vault, &caller.subject)
        .await?;
    Ok(Json(member.ok_or(Reason::NotAMember)?))
}

/// 로그인한 회원의 id 와 본인인증을 가졌는지. 개인 값이 없어 감사하지 않는다. 다른 서비스의 쓰기가 작성자를 적는 데, 웹이 본인인증 없는 회원(옛 공짱에서 CI 없이 가져온 회원)에게 본인인증을 받는 데 쓴다.
#[utoipa::path(
    get,
    path = "/v1/members/me/id",
    operation_id = "myMemberId",
    responses(
        (status = 200, description = "회원 id.", body = contract::MemberRef),
    )
)]
async fn me_id(State(state): State<AppState>, caller: Caller<SignedIn>) -> Answer {
    let (member_id, verified) = synthetic::member_ref(&state, &caller.subject)
        .await?
        .ok_or(Reason::NotAMember)?;
    let answer = json!({ "member_id": member_id, "identity_verified": verified });
    Ok(Json(answer))
}

/// 가입: 로그인 토큰의 사람을 본인인증(필수)으로 회원으로 만든다. 한 사람은 한 회원.
#[utoipa::path(
    post,
    path = "/v1/members/me",
    operation_id = "signUp",
    request_body = contract::NewMember,
    responses(
        (status = 201, description = "새 회원.", body = contract::Member),
        (status = 403, description = "code consent_required: 가입의 필수 판(x-member.consents.membership) 가운데 동의하지 않은 판이 있다(GET /v1/consents/actions/membership 의 required). 본인인증을 쓰기 전에 거절한다."),
        (status = 409, description = "code already_member: 이 로그인의 회원이 이미 있다. 한 사람은 한 회원: code linked 는 그 본인인증의 회원이 이미 있어 이 로그인 수단을 그 회원에 붙였다(다시 로그인하면 그 회원), code leaving 은 그 로그인이나 본인인증의 회원이 탈퇴해 지우기를 기다리는 중(정해 둔 기간이 지나 지운 뒤에 가입)."),
        (status = 422, description = "code identity_refused: 본인인증 기관이 토큰을 받지 않았다(위조·재사용·만료). code consent_not_current: consents 에 가입이 묻는 지금의 판이 아닌 id 가 있다."),
        (status = 503, description = "감사를 쓰지 못했거나(그러면 아무것도 남기지 않는다) 본인인증 기관이나 로그인 디렉터리(Zitadel)에 닿지 못했거나 아직 설정되지 않았다(계약 전 값 없음: 가입도 받지 않는다). code consent_unpublished: 가입의 필수 종류에 지금의 판이 없다(약관이 게시되기 전엔 가입을 받지 않는다)."),
    )
)]
async fn sign_up(
    State(state): State<AppState>,
    caller: Caller<SignedIn>,
    Json(new): Json<NewMember>,
) -> Answer<(StatusCode, Json<Value>)> {
    let logins = state.directory()?;
    consent::sign_up_consents(&state, &new.consents).await?;
    let proven = identity::prove(&state, &caller.subject, &new.identity_token).await?;
    let outcome = state
        .queries
        .sign_up_verified(
            &state.pool,
            state.vault.as_ref(),
            logins,
            &caller.subject,
            &new,
            (&proven.ci_hmac, &proven.name_hash),
        )
        .await?;
    match outcome {
        SignUp::Joined(member) => Ok((StatusCode::CREATED, Json(member))),
        SignUp::AlreadyMember => Err(Reason::AlreadyMember.into()),
        SignUp::Linked => Err(Reason::Linked.into()),
        SignUp::Leaving => Err(Reason::Leaving.into()),
    }
}

/// Where the service listens: the server's own setting, and all its health check reads.
#[derive(Debug, clap::Args)]
pub struct Listen {
    /// The address and port.
    #[arg(long = "listen", env = "FOUNDATION_PLATFORM_MEMBER_API_LISTEN", value_parser = non_blank, default_value = "127.0.0.1:8080")]
    pub listen: String,
}

/// The service's settings.
#[derive(Debug, clap::Args)]
pub struct MemberApiSettings {
    /// Where it listens.
    #[command(flatten)]
    pub at: Listen,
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
    /// The members' papers (`s3://<bucket>/<prefix>/`).
    #[arg(long = "papers", env = foundation_shared_kernel::settings::names::MEMBER_API_PAPERS, value_parser = non_blank)]
    pub papers: String,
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
    /// The staff project's audience (contract identity.audiences: the identity results' `project_id`), of the console's
    /// staff.
    #[arg(long = "staff-audience", env = "FOUNDATION_PLATFORM_MEMBER_API_STAFF_AUDIENCE", value_parser = non_blank)]
    pub staff_audience: String,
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
    /// Whether the start sends three synthetic papers and a synthetic claim a member's way ([`paper_check`]).
    #[arg(
        long = "check-papers",
        env = "FOUNDATION_PLATFORM_MEMBER_API_CHECK_PAPERS"
    )]
    pub check_papers: bool,
    /// The login client's token (`IAM_LOGIN_CLIENT`), for members to sign in on the product's own screens; with none
    /// those routes answer `503`. Only this service holds it.
    #[arg(long = "sign-in-token", env = "FOUNDATION_PLATFORM_MEMBER_API_SIGN_IN_TOKEN", hide_env_values = true, value_parser = non_blank, requires = "zitadel_url")]
    pub sign_in_token: Option<String>,
    /// The member apps' client ids, comma-separated: the only auth requests a sign-in finishes.
    #[arg(long = "sign-in-clients", env = "FOUNDATION_PLATFORM_MEMBER_API_SIGN_IN_CLIENTS", value_parser = non_blank, requires = "sign_in_token")]
    pub sign_in_clients: Option<String>,
    /// The secret the product's API sends as its bearer on the sign-in routes.
    #[arg(long = "sign-in-caller", env = "FOUNDATION_PLATFORM_MEMBER_API_SIGN_IN_CALLER", hide_env_values = true, value_parser = non_blank)]
    pub sign_in_caller: String,
    /// The secret the listing service sends as its bearer on the routes it asks.
    #[arg(long = "listing-caller", env = "FOUNDATION_PLATFORM_MEMBER_API_LISTING_CALLER", hide_env_values = true, value_parser = non_blank)]
    pub listing_caller: String,
    /// Where SES keeps customers' mail (`s3://<bucket>/<prefix>/`).
    #[arg(long = "inquiries", env = "FOUNDATION_PLATFORM_MEMBER_API_INQUIRIES", value_parser = non_blank)]
    pub inquiries: Option<String>,
}

/// Comma-separated values, trimmed, none empty.
fn listed(values: Option<&str>) -> Vec<String> {
    values
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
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
    let origins = listed(settings.identity_return_origins.as_deref());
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

/// The members' sign-in the settings name: none without the login client's token.
///
/// # Errors
/// The token comes without the Zitadel URL's organization or the member apps, the issuer has no host, or the HTTP
/// client cannot be built.
fn members_sign_in(
    settings: &MemberApiSettings,
    pool: &PgPool,
) -> anyhow::Result<Option<Arc<sign_in::SignIn>>> {
    let (Some(token), Some(url)) = (&settings.sign_in_token, &settings.zitadel_url) else {
        return Ok(None);
    };
    let organization = settings
        .zitadel_organization
        .clone()
        .context("the sign-in needs the members' organization")?;
    let clients = listed(settings.sign_in_clients.as_deref());
    if clients.is_empty() {
        bail!("the sign-in needs the member apps' client ids");
    }
    let issuer_host = reqwest::Url::parse(&settings.oidc_issuer)
        .ok()
        .and_then(|issuer| issuer.host_str().map(str::to_owned))
        .context("the issuer names no host")?;
    let api = zitadel::Api::new(url.clone(), issuer_host, token.clone())?;
    Ok(Some(Arc::new(sign_in::SignIn::new(
        Arc::new(sign_in::ZitadelDirectory::new(api)),
        Arc::new(pool.clone()),
        organization,
        clients,
        listed(settings.identity_return_origins.as_deref()),
    ))))
}

/// Who the callers are known by: the two projects' tokens, the store's members and our services' secrets.
///
/// # Errors
/// A verifier cannot be built.
fn identities(
    settings: &MemberApiSettings,
    pool: &PgPool,
    queries: &Arc<Queries>,
) -> anyhow::Result<Identities> {
    let verifier = |audience: &str| {
        IdentityTokenVerifier::new(
            &settings.oidc_issuer,
            audience,
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .map_err(|error| anyhow!("the token verifier: {error}"))
    };
    Ok(Identities {
        member_tokens: Some(Arc::new(verifier(&settings.oidc_audience)?)),
        staff_tokens: Some(Arc::new(verifier(&settings.staff_audience)?)),
        members: Some(Arc::new(ActingMembers {
            pool: pool.clone(),
            queries: queries.clone(),
        })),
        services: [
            (GONGZZANG, settings.sign_in_caller.clone()),
            (LISTING, settings.listing_caller.clone()),
        ]
        .into(),
    })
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
    let queries = Arc::new(Queries::from_contract(&schema()?)?);
    let identities = identities(settings, &pool, &queries)?;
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
    let sign_in = members_sign_in(settings, &pool)?;
    tokio::spawn(inbox::tell_listing_news(pool.clone()));
    tokio::spawn(business::decide_claims(pool.clone(), queries.clone()));
    let state = AppState {
        pool,
        queries,
        broker,
        identity: agency,
        registry,
        standing,
        logins,
        vault,
        ledger: Arc::new(erasure::S3Ledger::new(&settings.erasure_ledger).await?),
        papers: Arc::new(papers::Papers {
            store: Arc::new(papers::S3Papers::new(&settings.papers).await?),
            opener: papers::open::Opener::own()?,
            reader: Arc::new(certificate::Textract::new().await),
        }),
        synthetic: Arc::new(synthetic::kinds(settings.synthetic.as_deref())?),
        sign_in,
        mailbox: inquiry::mailbox(settings.inquiries.as_deref()).await?,
    };
    tokio::spawn(papers::mask_arrived(state.clone()));
    if settings.check_papers {
        tokio::spawn(paper_check::run(state.clone()));
    }
    service_shell::serve(&settings.at.listen, router(&state, identities)?).await
}
