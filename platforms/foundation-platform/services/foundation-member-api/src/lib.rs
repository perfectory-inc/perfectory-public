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
use foundation_shared_kernel::{panics::in_background, settings::non_blank};
use roster::PgRealEstateBrokerRoster;
use serde::Deserialize;
use serde_json::{json, Value};
use service_shell::audit::{record, By, Event};
use service_shell::{
    Caller, Identities, Json, MemberEvenSuspended, Problem, Services, SignedIn, Standing,
};
use sqlx::{postgres::PgPoolOptions, PgConnection, PgPool};
use uuid::Uuid;

mod access;
mod account;
pub mod canary;
pub mod claim;
mod consent;
pub mod contact;
mod contract;
pub mod conversation;
mod daily;
pub mod deal;
pub mod document;
pub mod email;
pub mod erasure;
pub mod hosted_sign_in;
pub mod identity;
pub mod import;
pub mod import_businesses;
pub mod import_documents;
pub mod import_listings;
pub mod import_logins;
mod inbox;
pub mod inquiry;
pub mod link;
pub mod live;
pub mod me;
pub mod membership;
pub mod nice;
pub mod nts;
pub mod organization;
pub mod paper_check;
pub mod papers;
pub mod password_watch;
mod place;
mod refusal;
pub mod roster;
mod routes;
pub mod sign_in;
pub mod staff;
pub mod staff_waiting;
pub mod standing;
pub mod suspension;
pub mod synthetic;
pub mod vault;
pub mod zitadel;

pub use consent::{invalid, Consented, Decided, Decision, Drafted, NewConsent, TermsDecision};
use identity::{SealedRecord, VerifiedPerson};
pub use inbox::{tell_listing_news, UNREAD_COUNT_CAP};
pub use routes::{openapi_document, router, StoredMembers, GONGZZANG, LISTING};
use staff::StaffLooks;
use vault::Vault;

pub use refusal::Reason;

/// What this service says of itself: whom it calls.
pub(crate) const SERVICE: &str = include_str!("../service.json");

/// What a handler answers: JSON, or the refusal.
type Answer<T = Json<Value>> = Result<T, Problem>;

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

/// The statements, made once from the contract.
#[derive(Debug)]
pub struct Queries {
    me: String,
    /// The contract's target kinds (`Interest.target_kind`), what an interest or a notification is about.
    target_kinds: Vec<String>,
    /// The contract's notification kinds (`Notification.kind`).
    notification_kinds: Vec<String>,
    /// The contacts a recipient may see: of the members whose current row for the current third-party terms
    /// version, which lists the recipient, is a consent.
    recipient_contacts: String,
    /// The kinds each action asks (`x-member.consents`).
    consent_actions: std::collections::BTreeMap<String, consent::Action>,
    /// The refused claims and joins a member may have in a day (`x-member.claims.failures_per_day`).
    claim_failures_per_day: i64,
    /// The days a claim to an office the roster does not have waits for it (`x-member.claims.roster_days`).
    claim_roster_days: i32,
    /// The days a member who left may come back in, until they are erased.
    after_leave_days: i64,
    /// The members whose claim this process is answering (`claim::attempt::Answering`).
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
    /// What a paper may be (`x-member.paper_upload`).
    pub paper_upload: papers::Takes,
    /// What a photo of a conversation may be (`x-member.photo_upload`).
    photo_upload: papers::Takes,
    /// The largest mail to the inquiry address opened here (`x-member.inquiry_mail.max_bytes`).
    inquiry_max_bytes: u64,
    /// The pages read in a day (`x-member.papers`).
    pub days_reading: document::read::DaysReading,
    /// How often staff have one paper read again in a day (`x-member.papers.read_again_per_paper`).
    read_again_per_paper: i64,
    /// How often staff have papers read again in a day, all together (`x-member.papers.read_again_per_day`).
    read_again_per_day: i64,
    /// The words of a broker office's trade name (`x-member.broker_office.trade_name_words`).
    broker_office_words: Vec<String>,
    /// The roster's name of an open office's standing (`x-member.broker_office.open_status_name`).
    broker_office_open: String,
    /// The words of a broker office's 주업태·주종목 (`x-member.broker_office.sector_words`).
    broker_sector_words: Vec<String>,
    /// The lists of what waits for staff, and the roles that open each.
    staff_queues: Vec<(staff_waiting::StaffQueue, Vec<String>)>,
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
    /// The statements and the numbers `schema` names.
    ///
    /// # Errors
    /// The contract lacks one.
    pub fn from_contract(schema: &Value) -> anyhow::Result<Self> {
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
        Ok(Self {
            answering: std::sync::Mutex::default(),
            after_leave_days: erasure::after_leave_days()?,
            me: format!(
                "SELECT jsonb_build_object('member_id', m.member_id, 'kind', m.kind, 'joined_at', m.recorded_at, \
                 'contact', (SELECT jsonb_build_object({contact}) FROM member.contact c WHERE c.contact_id = m.contact_id)) \
                 FROM member.member m WHERE m.zitadel_sub = $1 AND m.version IS NOT NULL AND m.left_at IS NULL"
            ),
            recipient_contacts: format!(
                "SELECT jsonb_build_object({contact}) \
                 FROM member.consent_terms_current t \
                 JOIN member.consent_answer g ON g.terms_id = t.terms_id AND g.given \
                 JOIN member.member v ON v.member_id = g.member_id AND v.left_at IS NULL \
                 JOIN member.contact c ON c.contact_id = v.contact_id \
                 WHERE g.member_id <> member.canary_id() \
                 AND NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = g.member_id) AND t.kind = 'third_party' AND t.body->'recipients' @> jsonb_build_array(jsonb_build_object('recipient_id', $1::text)) \
                 ORDER BY g.member_id"
            ),
            claim_failures_per_day: positive(schema, "/x-member/claims/failures_per_day")?,
            claim_roster_days: i32::try_from(positive(schema, "/x-member/claims/roster_days")?)?,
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
            paper_upload: papers::Takes::of(schema, "paper_upload")?,
            photo_upload: papers::Takes::of(schema, "photo_upload")?,
            inquiry_max_bytes: positive(schema, "/x-member/inquiry_mail/max_bytes")?.try_into()?,
            days_reading: document::read::DaysReading {
                all: positive(schema, "/x-member/papers/read_pages_per_day")?,
                each: positive(schema, "/x-member/papers/read_pages_per_member")?,
            },
            read_again_per_paper: positive(schema, "/x-member/papers/read_again_per_paper")?,
            read_again_per_day: positive(schema, "/x-member/papers/read_again_per_day")?,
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
            staff_queues: staff_waiting::queues(schema)?,
        })
    }

    /// The member who signs in as `zitadel_sub`, suspended or not, or `None`: no such member, or one who left. The answer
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

    /// Signs `zitadel_sub` up as a member by its `proof` (their identity verification, whose name and phone become
    /// their contact, or a synthetic member's mark), and answers the new member, audited as `member.create` in the same
    /// transaction; `None` when the sign-in already has a member.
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
        proof: Proof<'_>,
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
        let (contact, given) = match proof {
            Proof::Verified(_, person) => (
                person.contact(),
                Some(
                    SealedRecord::of(vault, member_id, person.agency, &person.given)
                        .await
                        .map_err(PersonalReadError::Vault)?,
                ),
            ),
            Proof::Synthetic(_) => (NewContact::default(), None),
        };
        let sealed = contact::SealedContact::of(vault, member_id, contact_id, &contact).await?;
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
        sealed
            .append(&mut tx, 1)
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
        match proof {
            Proof::Verified(ci_hmac, _) => sqlx::query(
                "INSERT INTO member.identity_verification (member_id, ci_hmac, verified_at) VALUES ($1, $2, now())",
            )
            .bind(member_id)
            .bind(ci_hmac),
            Proof::Synthetic(kind) => {
                sqlx::query("INSERT INTO member.synthetic_member (member_id, kind) VALUES ($1, $2)")
                    .bind(member_id)
                    .bind(kind)
            }
        }
        .execute(&mut *tx)
        .await
        .map_err(PersonalReadError::Store)?;
        if let Some(given) = given {
            given
                .append(&mut tx)
                .await
                .map_err(PersonalReadError::Store)?;
        }
        if let Proof::Verified(ci_hmac, _) = proof {
            suspension::carry(&mut tx, member_id, ci_hmac)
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
        (logins, ledger): (&dyn link::Logins, &dyn erasure::ErasureLedger),
        zitadel_sub: &str,
        new: &NewMember,
        (ci_hmac, person): (&[u8], &VerifiedPerson),
    ) -> Result<SignUp, PersonalReadError> {
        // The sign-in of a member who left stays until the erasure run deletes it, and is no member's till then.
        let left: Option<bool> = sqlx::query_scalar(
            "SELECT left_at IS NOT NULL FROM member.member WHERE zitadel_sub = $1 AND version IS NOT NULL",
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
        let holder = identity::holder(pool, ci_hmac).await;
        match holder.map_err(PersonalReadError::Store)? {
            // The same person: they come back as they were, unless their erasing began.
            Some((member_id, _, true))
                if !erasure::come_back(pool, ledger, member_id)
                    .await
                    .map_err(PersonalReadError::Ledger)? =>
            {
                Ok(SignUp::Erasing)
            }
            Some((member_id, member_sub, _)) => {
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
                    Proof::Verified(ci_hmac, person),
                )
                .await?
                .map_or(SignUp::AlreadyMember, SignUp::Joined)),
        }
    }
}

/// What a new member is signed up on.
#[derive(Clone, Copy)]
pub enum Proof<'a> {
    /// The HMAC of the person's CI, and what their identity verification gave of them.
    Verified(&'a [u8], &'a VerifiedPerson),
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
    /// The member who holds the sign-in left: they come back with it.
    Leaving,
    /// The member who holds the verification left, and their erasing began.
    Erasing,
}

/// The body of a sign-up (`NewMember` of the contract).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewMember {
    /// A person or a company.
    pub kind: MemberKind,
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

/// A contact's values. No `Debug`: they are personal.
#[derive(Default, PartialEq, Eq)]
pub struct NewContact {
    /// The name.
    pub name: Option<String>,
    /// The e-mail to reach them at.
    pub email: Option<String>,
    /// The phone to reach them at.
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
    /// The erasure ledger, or the store with it, could not take a return.
    Ledger(anyhow::Error),
}

impl std::fmt::Display for PersonalReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(error) => write!(f, "the member store failed: {error}"),
            Self::Audit(error) => write!(f, "the read's audit event could not be written: {error}"),
            Self::Vault(error) => write!(f, "the vault failed: {error:#}"),
            Self::Directory(error) => write!(f, "the sign-in directory failed: {error:#}"),
            Self::Ledger(error) => write!(f, "a return was not recorded: {error:#}"),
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
    let by = actor
        .strip_prefix("staff:")
        .map_or(By::Caller(actor), By::Staff);
    let event = Event {
        source: "member",
        action,
        operation: "access",
        by,
        to: ("member", object_id),
        before: None,
        after: Some(after),
    };
    record(tx, &event).await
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
    pub registry: Option<Arc<dyn nts::BusinessRegistry>>,
    /// The tax office's 상태조회, asked when a business lists (the same registry); `None` without its key.
    pub standing: Option<Arc<dyn nts::BusinessStatus>>,
    /// Opens, reads, paints and keeps members' papers.
    pub papers: Arc<papers::Papers>,
    /// Looks for the addresses read of them; none without the data API's URL, and they are then not looked for.
    pub addresses: Option<Arc<document::addresses::AddressBook>>,
    /// The synthetic members' sign-ins, subject to kind (contract `identity.synthetic_members`).
    pub synthetic: Arc<std::collections::HashMap<String, String>>,
    /// The members' sign-in on the product's own screens; none without the login client's token, and those routes
    /// answer `503`.
    pub sign_in: Option<Arc<sign_in::SignIn>>,
    /// The counting of what is typed on Zitadel's own sign-in pages; none without the key Zitadel signs its calls by.
    pub hosted_sign_in: Option<Arc<hosted_sign_in::HostedSignIn>>,
    /// Customers' mail; none without its bucket, and the inquiry routes answer `503`.
    pub mailbox: Option<Arc<dyn inquiry::Mailbox>>,
    /// Rings the screens that are open.
    pub live: live::Bell,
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

/// 로그인한 회원 자신. 정지된 회원도 본다.
#[utoipa::path(
    get,
    path = "/v1/me",
    operation_id = "me",
    responses(
        (status = 200, description = "로그인 토큰이 가리키는 회원.", body = contract::Member),
    )
)]
async fn me(State(state): State<AppState>, caller: Caller<MemberEvenSuspended>) -> Answer {
    let vault = state.vault.as_ref();
    let member = state
        .queries
        .member(&state.pool, vault, &caller.subject)
        .await?;
    Ok(Json(member.ok_or(Reason::NotAMember)?))
}

/// 로그인한 회원의 id 와 본인인증을 가졌는지. 개인 값이 없어 감사하지 않는다. 정지된 회원과 탈퇴한 회원은 403 이다(code suspended, left). 다른 서비스의 쓰기가 작성자를 적는 데, 웹이 본인인증 없는 회원(옛 공짱에서 CI 없이 가져온 회원)에게 본인인증을 받는 데 쓴다.
#[utoipa::path(
    get,
    path = "/v1/me/id",
    operation_id = "myMemberId",
    responses(
        (status = 200, description = "회원 id.", body = contract::MemberRef),
    )
)]
async fn me_id(State(state): State<AppState>, caller: Caller<SignedIn>) -> Answer {
    let known = synthetic::known(&state, &caller.subject)
        .await?
        .ok_or(Reason::NotAMember)?;
    if known.standing != Standing::Acting {
        return Err(known.standing.refusal());
    }
    let answer = json!({ "member_id": known.member_id, "identity_verified": known.verified });
    Ok(Json(answer))
}

/// 가입: 로그인 토큰의 사람을 본인인증(필수)으로 회원으로 만든다. 한 사람은 한 회원.
#[utoipa::path(
    post,
    path = "/v1/me",
    operation_id = "signUp",
    request_body = contract::NewMember,
    responses(
        (status = 201, description = "새 회원.", body = contract::Member),
        (status = 403, description = "code consent_required: 가입의 필수 판(x-member.consents.membership) 가운데 동의하지 않은 판이 있다(GET /v1/terms/actions/membership 의 required). 본인인증을 쓰기 전에 거절한다."),
        (status = 409, description = "code already_member: 이 로그인의 회원이 이미 있다. 한 사람은 한 회원: code linked 는 그 본인인증의 회원이 이미 있어 이 로그인 수단을 그 회원에 붙였다(다시 로그인하면 그 회원), 다시 로그인하면 그 회원이고, 탈퇴했던 회원이면 돌아왔다. code leaving 은 이 로그인의 회원이 탈퇴했다(가입이 아니라 POST /v1/me/return 으로 돌아온다), code erasing 은 그 본인인증의 회원이 탈퇴해 지우는 중이다(다 지운 뒤에 가입)."),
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
            (logins, state.ledger.as_ref()),
            &caller.subject,
            &new,
            (&proven.ci_hmac, &proven.person),
        )
        .await?;
    match outcome {
        SignUp::Joined(member) => Ok((StatusCode::CREATED, Json(member))),
        SignUp::AlreadyMember => Err(Reason::AlreadyMember.into()),
        SignUp::Linked => Err(Reason::Linked.into()),
        SignUp::Leaving => Err(Reason::Leaving.into()),
        SignUp::Erasing => Err(Reason::Erasing.into()),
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
    /// The data API's origin, which finds an address read of a paper.
    #[arg(long = "data-api-url", env = "FOUNDATION_PLATFORM_MEMBER_API_DATA_API_URL", value_parser = non_blank)]
    pub data_api_url: Option<String>,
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
    /// The login client's own user, whose sign-ins this service counts itself.
    #[arg(long = "sign-in-user", env = "FOUNDATION_PLATFORM_MEMBER_API_SIGN_IN_USER", value_parser = non_blank, requires = "sign_in_token")]
    pub sign_in_user: Option<String>,
    /// What Zitadel signs its calls by, when it tells of what is typed on its own pages; with none that route answers
    /// `503`, and Zitadel then looks at nothing typed there.
    #[arg(long = "hosted-sign-in-key", env = "FOUNDATION_PLATFORM_MEMBER_API_HOSTED_SIGN_IN_KEY", hide_env_values = true, value_parser = non_blank, requires = "sign_in_user")]
    pub hosted_sign_in_key: Option<String>,
    /// Our services that call this one and the role each runs as (`{"<service>": "<role ARN>"}`): those whose
    /// `service.json` says so (`infra/aws/service-callers.tf`).
    #[arg(long = "callers", env = "FOUNDATION_PLATFORM_MEMBER_API_CALLERS", value_parser = non_blank)]
    pub callers: String,
    /// The issuer of the tokens AWS signs for this account's roles.
    #[arg(long = "callers-issuer", env = "FOUNDATION_PLATFORM_MEMBER_API_CALLERS_ISSUER", value_parser = non_blank)]
    pub callers_issuer: String,
    /// The secret the product's web sends as its bearer on the sign-in routes when it has no role token.
    #[arg(long = "sign-in-caller", env = "FOUNDATION_PLATFORM_MEMBER_API_SIGN_IN_CALLER", hide_env_values = true, value_parser = non_blank)]
    pub sign_in_caller: String,
    /// The secret the listing service sends as its bearer on the routes it asks when it has no role token.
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

/// The members' organization's user manager, and that organization: none without its URL, and then all three.
///
/// # Errors
/// The URL comes without the token or the organization, the issuer has no host, or the HTTP client cannot be built.
fn user_manager(settings: &MemberApiSettings) -> anyhow::Result<Option<(zitadel::Api, String)>> {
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
    Ok(Some((api, organization.clone())))
}

/// Zitadel as the login client of the settings reaches it: none without its token.
///
/// # Errors
/// The issuer has no host, or the HTTP client cannot be built.
fn login_client(settings: &MemberApiSettings) -> anyhow::Result<Option<sign_in::ZitadelDirectory>> {
    let (Some(token), Some(url)) = (&settings.sign_in_token, &settings.zitadel_url) else {
        return Ok(None);
    };
    let issuer_host = reqwest::Url::parse(&settings.oidc_issuer)
        .ok()
        .and_then(|issuer| issuer.host_str().map(str::to_owned))
        .context("the issuer names no host")?;
    let api = zitadel::Api::new(url.clone(), issuer_host, token.clone())?;
    Ok(Some(sign_in::ZitadelDirectory::new(api)))
}

/// The counting of what is typed on Zitadel's own pages: none without the key its calls are signed by.
///
/// # Errors
/// As [`login_client`].
fn hosted_sign_in(
    settings: &MemberApiSettings,
    pool: &PgPool,
) -> anyhow::Result<Option<Arc<hosted_sign_in::HostedSignIn>>> {
    let (Some(key), Some(ours), Some(directory)) = (
        &settings.hosted_sign_in_key,
        &settings.sign_in_user,
        login_client(settings)?,
    ) else {
        return Ok(None);
    };
    Ok(Some(Arc::new(hosted_sign_in::HostedSignIn::new(
        directory,
        pool.clone(),
        key,
        ours.clone(),
    ))))
}

/// The members' sign-in the settings name: none without the login client's token.
///
/// # Errors
/// The token comes without the Zitadel URL's organization or the member apps, or as [`login_client`].
fn members_sign_in(
    settings: &MemberApiSettings,
    emails: email::StoredEmails,
) -> anyhow::Result<Option<Arc<sign_in::SignIn>>> {
    let Some(directory) = login_client(settings)? else {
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
    let (records, vault) = (Arc::new(emails.pool.clone()), emails.vault.clone());
    Ok(Some(Arc::new(sign_in::SignIn::new(
        Arc::new(directory),
        Arc::new(emails),
        records,
        vault,
        organization,
        clients,
        listed(settings.identity_return_origins.as_deref()),
    ))))
}

/// This service as our others name it: the one audience of the tokens they show it.
const AUDIENCE: &str = "member-api";

/// Who the callers are known by: the two projects' tokens, the store's members and our services' roles.
///
/// # Errors
/// A verifier cannot be built, or the callers' roles do not read.
fn identities(settings: &MemberApiSettings, pool: &PgPool) -> anyhow::Result<Identities> {
    let verifier = |issuer: &str, audience: &str| {
        IdentityTokenVerifier::new(
            issuer,
            audience,
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .map_err(|error| anyhow!("the token verifier: {error}"))
    };
    let issuer = &settings.oidc_issuer;
    Ok(Identities {
        member_tokens: Some(Arc::new(verifier(issuer, &settings.oidc_audience)?)),
        staff_tokens: Some(Arc::new(verifier(issuer, &settings.staff_audience)?)),
        members: Some(Arc::new(StoredMembers(pool.clone()))),
        passes: Some(Arc::new(live::pass::StoredPasses(pool.clone()))),
        services: Some(Arc::new(Services {
            tokens: Arc::new(verifier(&settings.callers_issuer, AUDIENCE)?),
            roles: serde_json::from_str(&settings.callers)
                .context("the calling services' roles do not read")?,
            secrets: [
                (GONGZZANG.to_owned(), settings.sign_in_caller.clone()),
                (LISTING.to_owned(), settings.listing_caller.clone()),
            ]
            .into(),
        })),
        looks: Some(Arc::new(StaffLooks::of(pool.clone()))),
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
    let confidence_floor = queries.certificate_confidence_floor;
    let identities = identities(settings, &pool)?;
    let vault: Arc<dyn Vault> = Arc::new(
        vault::KmsVault::new(
            settings.contact_key.clone(),
            settings.lookup_key.clone(),
            &settings.contact_keys,
        )
        .await?,
    );
    canary::make(&pool, &*vault).await?;
    let logins = user_manager(settings)?.map(|(api, organization)| -> Arc<dyn link::Logins> {
        Arc::new(link::ZitadelLogins::new(api, organization))
    });
    if let Some((api, organization)) = user_manager(settings)? {
        let watch = password_watch::PasswordWatch::new(api, organization, pool.clone());
        in_background(watch.run());
    }
    // One registry, so a claim's 진위확인 and a listing's 상태조회 share the tax office's one pace.
    let tax_office = settings
        .data_go_kr_service_key
        .clone()
        .map(|key| nts::NtsRegistry::new(nts::NTS_VALIDATE_URL, key).map(Arc::new))
        .transpose()?;
    let registry = tax_office
        .clone()
        .map(|registry| -> Arc<dyn nts::BusinessRegistry> { registry });
    let standing = tax_office.map(|registry| -> Arc<dyn nts::BusinessStatus> { registry });
    let broker =
        VerifyRealEstateBroker::new(Arc::new(PgRealEstateBrokerRoster::new(pool.clone())), None);
    let agency = identity(settings)?;
    let emails = email::StoredEmails {
        pool: pool.clone(),
        vault: vault.clone(),
    };
    let sign_in = members_sign_in(settings, emails)?;
    let hosted_sign_in = hosted_sign_in(settings, &pool)?;
    in_background(inbox::follow_listing_news(pool.clone()));
    in_background(deal::follow_agreements(pool.clone()));
    in_background(conversation::visit::follow(pool.clone()));
    let addresses = settings
        .data_api_url
        .as_deref()
        .map(|url| document::addresses::AddressBook::new(url).map(Arc::new))
        .transpose()?;
    let decider = claim::decide::Decider {
        pool: pool.clone(),
        queries: queries.clone(),
        vault: vault.clone(),
        roster: broker.clone(),
        registry: registry.clone(),
        addresses: addresses.clone(),
        for_the_lane: Arc::default(),
    };
    in_background(decider.run());
    let listed = membership::roster::RosterWatch {
        pool: pool.clone(),
        vault: vault.clone(),
        roster: broker.clone(),
    };
    in_background(listed.run());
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
            reader: Arc::new(papers::reader::Textract::new().await),
            confidence_floor,
        }),
        addresses,
        synthetic: Arc::new(synthetic::kinds(settings.synthetic.as_deref())?),
        sign_in,
        hosted_sign_in,
        mailbox: inquiry::mailbox(settings.inquiries.as_deref()).await?,
        live: live::Bell::default(),
    };
    in_background(live::follow_the_store(
        state.pool.clone(),
        state.live.clone(),
    ));
    in_background(document::read::run(state.clone()));
    if settings.check_papers {
        in_background(paper_check::run(state.clone()));
    }
    service_shell::serve(&settings.at.listen, router(&state, identities)?).await
}
