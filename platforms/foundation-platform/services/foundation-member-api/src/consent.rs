//! Consent: the terms versions (the terms of service, the privacy policy, third-party provision and marketing), written
//! and approved in the console and kept here, their one source, and the ledger of each member's consent to or withdrawal
//! from one version, only ever added to. A staff member writes a draft as revisions; another staff member approves one,
//! and it is published as a version on its effective date, never changed after. A major version asks every member
//! again; a minor one carries the answer to the version before it. Each action asks only its own kinds
//! (`x-member.consents`), when it is taken. No answer here holds a person's values; a change of consent is audited as
//! `member.consent`, each step of a draft as `terms.*`.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::Context as _;

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use foundation_identity_token::IdentityTokenVerifier;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    answer, audit, body, enumerated,
    inbox::{list, me, no_member, unavailable, unsigned},
    staff::staff_holding,
    uuid_parameter, AppState, Queries,
};

/// A terms version, in the shape of the member contract's `ConsentTerms`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Terms {
    #[serde(rename = "terms_id")]
    id: String,
    kind: String,
    title: String,
    effective_from: String,
    major: bool,
    body: String,
    recipients: Vec<Recipient>,
    #[serde(rename = "refusal_right")]
    _refusal_right: String,
    #[serde(rename = "refusal_consequence")]
    _refusal_consequence: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipient {
    #[serde(rename = "recipient_id")]
    id: String,
    #[serde(rename = "name")]
    _name: String,
    #[serde(rename = "purpose")]
    _purpose: String,
    #[serde(rename = "items")]
    _items: Vec<String>,
    #[serde(rename = "retention")]
    _retention: String,
}

/// Joining and staying a member: its required kinds are ended only by leaving.
pub const MEMBERSHIP: &str = "membership";

/// An action's kinds (`x-member.consents` of the member contract): those a member must agree to before taking it, and
/// the optional ones asked beside them.
#[derive(Debug, Clone, Deserialize)]
pub struct Action {
    /// Consented to, or the action is refused.
    pub required: Vec<String>,
    /// Asked beside, unchosen at first.
    pub offered: Vec<String>,
}

/// The actions of `x-member.consents`, every kind one of `ConsentTerms.kind`, `membership` among them.
///
/// # Errors
/// The contract has no such map, an action of another shape, an unknown kind, or no `membership`.
pub fn actions(schema: &Value) -> anyhow::Result<BTreeMap<String, Action>> {
    let kinds = crate::enumerated(schema, "/$defs/ConsentTerms/properties/kind/enum")?;
    let map = schema
        .pointer("/x-member/consents")
        .and_then(Value::as_object)
        .context("config/member.contract.json has no x-member.consents")?;
    let mut actions = BTreeMap::new();
    for (name, action) in map.iter().filter(|(name, _)| name.as_str() != "reason") {
        let action: Action = serde_json::from_value(action.clone())
            .with_context(|| format!("x-member.consents.{name} is not {{required, offered}}"))?;
        if let Some(kind) = action
            .required
            .iter()
            .chain(&action.offered)
            .find(|kind| !kinds.contains(kind))
        {
            anyhow::bail!("x-member.consents.{name} names {kind:?}, not a ConsentTerms kind");
        }
        actions.insert(name.clone(), action);
    }
    anyhow::ensure!(
        actions.contains_key(MEMBERSHIP),
        "x-member.consents has no {MEMBERSHIP}"
    );
    Ok(actions)
}

/// An id of a version or a recipient: what the store's check and the key ledger accept.
fn is_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && id.len() <= 63
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Why `version` is not a terms version a draft can hold, or `None` when it is.
///
/// The shape of `ConsentTerms`, a known kind, an id the store takes, a title and a body, a date, and recipients (unique,
/// each with an id the key ledger takes) for a third-party version, which is always major, and none for any other kind.
/// The store checks the same (`member.consent_terms_draft`).
#[must_use]
pub fn invalid(version: &Value) -> Option<String> {
    let terms: Terms = match serde_json::from_value(version.clone()) {
        Ok(terms) => terms,
        Err(error) => return Some(format!("not in the shape of ConsentTerms: {error}")),
    };
    let id = &terms.id;
    if !is_id(id) {
        return Some(format!("{id:?} is not an id"));
    }
    if !(terms.effective_from.len() == 10
        && terms.effective_from.bytes().enumerate().all(|(at, byte)| {
            if at == 4 || at == 7 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        }))
    {
        return Some("effective_from is not YYYY-MM-DD".to_owned());
    }
    if terms.title.trim().is_empty() || terms.body.trim().is_empty() {
        return Some("no title or no body".to_owned());
    }
    let mut recipients = HashSet::new();
    for recipient in &terms.recipients {
        if !is_id(&recipient.id) {
            return Some(format!("recipient {:?} is not an id", recipient.id));
        }
        if !recipients.insert(&recipient.id) {
            return Some(format!("recipient {} is listed twice", recipient.id));
        }
    }
    match terms.kind.as_str() {
        "third_party" if recipients.is_empty() => {
            Some("a third-party version lists no recipient".to_owned())
        }
        // A recipient, a purpose, an item or a period changed is a new consent by law (개인정보 보호법 제17조).
        "third_party" if !terms.major => Some("a third-party version is always major".to_owned()),
        "terms_of_service" | "privacy_policy" | "marketing" if !recipients.is_empty() => {
            Some(format!("a {} version lists no recipients", terms.kind))
        }
        "third_party" | "terms_of_service" | "privacy_policy" | "marketing" => None,
        other => Some(format!("{other} is no kind of terms")),
    }
}

/// Staff who write and approve terms versions.
///
/// A token of the staff project (contract `identity.audiences`) holding one of `config/member.contract.json`
/// `x-member.terms_staff` roles. A member's token names another project.
pub struct Staff {
    /// Verifies a staff token: the staff project alone.
    pub verifier: IdentityTokenVerifier,
    /// The roles that may write and approve terms (`x-member.terms_staff`).
    pub roles: BTreeSet<String>,
    /// The roles that may put a member in an office or take them out (`x-member.office_staff`).
    pub office_roles: BTreeSet<String>,
    /// The roles that may read customers' mail (`x-member.inquiry_staff`).
    pub inquiry_roles: BTreeSet<String>,
    /// The roles that may suspend a member (`x-member.suspension_staff`).
    pub suspension_roles: BTreeSet<String>,
}

impl Staff {
    /// The staff `verifier` lets in, each route's by the roles `contract` names.
    ///
    /// # Errors
    /// The contract names no role for a route.
    pub fn from_contract(
        contract: &Value,
        verifier: IdentityTokenVerifier,
    ) -> anyhow::Result<Self> {
        let roles = |name: &str| -> anyhow::Result<BTreeSet<String>> {
            let roles = enumerated(contract, &format!("/x-member/{name}"))?;
            anyhow::ensure!(!roles.is_empty(), "x-member.{name} names no role");
            Ok(roles.into_iter().collect())
        };
        Ok(Self {
            verifier,
            roles: roles("terms_staff")?,
            office_roles: roles("office_staff")?,
            inquiry_roles: roles("inquiry_staff")?,
            suspension_roles: roles("suspension_staff")?,
        })
    }
}

/// The staff member of the request, or the answer that refuses it: `503` when the service takes no staff tokens.
async fn staff(state: &AppState, headers: &HeaderMap) -> Result<String, StatusCode> {
    staff_holding(state, headers, |staff| &staff.roles).await
}

/// A decision on a draft's revision (`TermsDecision` of the contract).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TermsDecision {
    /// The revision decided on: the draft's latest.
    pub revision: i32,
    /// `approved` publishes it, `withdrawn` ends the draft.
    pub decision: String,
}

/// What writing a draft's revision came to.
#[derive(Debug)]
pub enum Drafted {
    /// Kept: the draft as it now stands (`TermsDraft`).
    Written(Value),
    /// No such draft.
    NotFound,
    /// The draft is decided: a change is a new draft.
    Decided,
}

/// What a decision came to.
#[derive(Debug)]
pub enum Decided {
    /// Recorded: the draft as it now stands, and for an approval the version is published.
    Recorded(Value),
    /// No such draft.
    NotFound,
    /// The draft is decided already, or the revision is not its latest, or its terms id is published already.
    Conflict(&'static str),
    /// The revision takes effect before today or still has a value to confirm.
    NotReady(&'static str),
}

/// A draft of `member.consent_terms_draft_current r` with its decision `d`, in the contract's `TermsDraft` shape.
const DRAFT: &str = "jsonb_build_object('draft_id', r.draft_id, 'revision', r.revision, 'version', r.body, \
     'written_by', r.written_by, 'written_at', r.recorded_at, 'decision', d.decision, 'decided_by', d.decided_by, \
     'decided_at', d.recorded_at)";

/// `draft_id` as it now stands, in `tx`.
async fn draft(tx: &mut PgConnection, draft_id: Uuid) -> sqlx::Result<Option<Value>> {
    sqlx::query_scalar(&format!(
        "SELECT {DRAFT} FROM member.consent_terms_draft_current r \
         LEFT JOIN member.consent_terms_decision d USING (draft_id) WHERE r.draft_id = $1"
    ))
    .bind(draft_id)
    .fetch_optional(&mut *tx)
    .await
}

/// A consent or a withdrawal (`NewConsent` of the contract).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewConsent {
    /// The version.
    pub terms_id: String,
    /// A consent, or a withdrawal.
    pub given: bool,
}

/// What a consent or a withdrawal came to.
#[derive(Debug)]
pub enum Consented {
    /// Recorded: the member's consent to the version as it now stands.
    Recorded(Value),
    /// No such version, or a consent to one that is not current.
    NotCurrent,
    /// A withdrawal from the terms of service or the privacy policy: only leaving ends those.
    Required,
}

/// A consent of `member.consent_current g` joined to its version `t`, in the contract's shape.
const CONSENT: &str = "jsonb_build_object('terms_id', g.terms_id, 'kind', t.kind, 'given', g.given, 'at', g.recorded_at)";

impl Queries {
    /// The current terms version of each kind.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn current_terms(&self, pool: &PgPool) -> sqlx::Result<Value> {
        sqlx::query_scalar(
            "SELECT COALESCE(jsonb_agg(t.body ORDER BY t.kind), '[]'::jsonb) FROM member.consent_terms_current t",
        )
        .fetch_one(pool)
        .await
    }

    /// Every published version, the latest effective first: the past ones, the current ones and those announced for
    /// a later day.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn terms_versions(&self, pool: &PgPool) -> sqlx::Result<Value> {
        sqlx::query_scalar(
            "SELECT COALESCE(jsonb_agg(t.body ORDER BY t.effective_from DESC, t.recorded_at DESC, t.terms_id), '[]'::jsonb) \
             FROM member.consent_terms t",
        )
        .fetch_one(pool)
        .await
    }

    /// `action`'s current versions (`ConsentAction`), or `None` for no such action. With `member_id`, only those the
    /// member has not consented to: their latest answer to the version or to one of its kind since the latest major
    /// one up to it (a minor version carries it) is not a consent.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn action_terms(
        &self,
        pool: &PgPool,
        action: &str,
        member_id: Option<Uuid>,
    ) -> sqlx::Result<Option<Value>> {
        let Some(kinds) = self.consent_actions.get(action) else {
            return Ok(None);
        };
        sqlx::query_scalar(
            "WITH open AS ( \
                 SELECT t.kind, t.body FROM member.consent_terms_current t \
                 WHERE t.kind = ANY($2::text[] || $3::text[]) AND ($4::uuid IS NULL OR NOT COALESCE(( \
                     SELECT g.given FROM member.consent_current g JOIN member.consent_terms o ON o.terms_id = g.terms_id \
                     WHERE g.member_id = $4 AND o.kind = t.kind AND o.effective_from <= t.effective_from \
                     AND o.effective_from >= COALESCE(( \
                         SELECT max(m.effective_from) FROM member.consent_terms m \
                         WHERE m.kind = t.kind AND m.effective_from <= t.effective_from AND (m.body->>'major')::boolean \
                     ), '-infinity'::date) \
                     ORDER BY g.recorded_at DESC, g.consent_id DESC LIMIT 1), false))) \
             SELECT jsonb_build_object('action', $1::text, \
                 'published', (SELECT count(*) FROM member.consent_terms_current c WHERE c.kind = ANY($2::text[])) \
                     = cardinality($2::text[]), \
                 'required', COALESCE((SELECT jsonb_agg(body ORDER BY kind) FROM open WHERE kind = ANY($2::text[])), '[]'::jsonb), \
                 'offered', COALESCE((SELECT jsonb_agg(body ORDER BY kind) FROM open WHERE kind = ANY($3::text[])), '[]'::jsonb))",
        )
        .bind(action)
        .bind(&kinds.required)
        .bind(&kinds.offered)
        .bind(member_id)
        .fetch_one(pool)
        .await
        .map(Some)
    }

    /// `member_id`'s consent to each version they have answered, as it now stands.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn consents(&self, pool: &PgPool, member_id: Uuid) -> sqlx::Result<Value> {
        sqlx::query_scalar(&format!(
            "SELECT COALESCE(jsonb_agg({CONSENT} ORDER BY g.recorded_at DESC, g.terms_id), '[]'::jsonb) \
             FROM member.consent_current g JOIN member.consent_terms t ON t.terms_id = g.terms_id \
             WHERE g.member_id = $1"
        ))
        .bind(member_id)
        .fetch_one(pool)
        .await
    }

    /// Records `member_id`'s consent to or withdrawal from a version, audited as `member.consent` in the same
    /// transaction. A consent is given only to a current version; a withdrawal from any published one but the terms
    /// of service and the privacy policy, which only leaving ends.
    ///
    /// # Errors
    /// The store or the audit event cannot be written (then nothing is kept).
    pub async fn consent(
        &self,
        pool: &PgPool,
        member_id: Uuid,
        new: &NewConsent,
    ) -> sqlx::Result<Consented> {
        let mut tx = pool.begin().await?;
        let known: Option<(bool, String)> = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM member.consent_terms_current c WHERE c.terms_id = t.terms_id), t.kind \
             FROM member.consent_terms t WHERE t.terms_id = $1",
        )
        .bind(&new.terms_id)
        .fetch_optional(&mut *tx)
        .await?;
        let left_only_by_leaving = self
            .consent_actions
            .get(MEMBERSHIP)
            .map_or(&[][..], |membership| &membership.required[..]);
        match known {
            Some((_, kind)) if !new.given && left_only_by_leaving.contains(&kind) => {
                return Ok(Consented::Required)
            }
            Some((current, _)) if current || !new.given => {}
            _ => return Ok(Consented::NotCurrent),
        }
        record(&mut tx, member_id, &new.terms_id, new.given).await?;
        let consent = sqlx::query_scalar(&format!(
            "SELECT {CONSENT} FROM member.consent_current g JOIN member.consent_terms t ON t.terms_id = g.terms_id \
             WHERE g.member_id = $1 AND g.terms_id = $2"
        ))
        .bind(member_id)
        .bind(&new.terms_id)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Consented::Recorded(consent))
    }

    /// Every draft as it now stands, the latest written first: open ones, approved ones and withdrawn ones.
    ///
    /// # Errors
    /// The store cannot be read.
    pub async fn terms_drafts(&self, pool: &PgPool) -> sqlx::Result<Value> {
        sqlx::query_scalar(&format!(
            "SELECT COALESCE(jsonb_agg({DRAFT} || jsonb_build_object('members', \
                 (SELECT count(*) FROM member.member_current m WHERE m.left_at IS NULL \
                  AND NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = m.member_id))) \
                 ORDER BY r.recorded_at DESC, r.draft_id), '[]'::jsonb) \
             FROM member.consent_terms_draft_current r LEFT JOIN member.consent_terms_decision d USING (draft_id)"
        ))
        .fetch_one(pool)
        .await
    }

    /// `writer` writes `version` (checked by [`invalid`]) as a new draft, or as the next revision of `draft_id`.
    ///
    /// # Errors
    /// The store cannot be read or written, or the audit cannot be written.
    pub async fn write_terms_draft(
        &self,
        pool: &PgPool,
        draft_id: Option<Uuid>,
        version: &Value,
        writer: &str,
    ) -> sqlx::Result<Drafted> {
        let mut tx = pool.begin().await?;
        let (draft_id, action) = match draft_id {
            None => (Uuid::now_v7(), "terms.draft"),
            Some(draft_id) => {
                // One writer or decider of a draft at a time.
                sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
                    .bind(draft_id)
                    .execute(&mut *tx)
                    .await?;
                match draft(&mut tx, draft_id).await? {
                    None => return Ok(Drafted::NotFound),
                    Some(now) if !now["decision"].is_null() => return Ok(Drafted::Decided),
                    Some(_) => (draft_id, "terms.revise"),
                }
            }
        };
        sqlx::query(
            "INSERT INTO member.consent_terms_draft \
             (draft_id, revision, terms_id, kind, effective_from, body, written_by) \
             SELECT $1, COALESCE(max(revision), 0) + 1, $2, $3, $4::date, $5, $6 \
             FROM member.consent_terms_draft WHERE draft_id = $1",
        )
        .bind(draft_id)
        .bind(version["terms_id"].as_str())
        .bind(version["kind"].as_str())
        .bind(version["effective_from"].as_str())
        .bind(version)
        .bind(writer)
        .execute(&mut *tx)
        .await?;
        let written = draft(&mut tx, draft_id).await?.unwrap_or_default();
        let writer = format!("staff:{writer}");
        audit(&mut tx, action, &writer, &draft_id.to_string(), &written).await?;
        tx.commit().await?;
        Ok(Drafted::Written(written))
    }

    /// `decider` decides on `draft_id`: an approval of its latest revision publishes the
    /// version (members see it from its effective date); a withdrawal ends the draft.
    ///
    /// # Errors
    /// The store cannot be read or written, or the audit cannot be written.
    pub async fn decide_terms(
        &self,
        pool: &PgPool,
        draft_id: Uuid,
        decision: &TermsDecision,
        decider: &str,
    ) -> sqlx::Result<Decided> {
        let approve = decision.decision == "approved";
        let mut tx = pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
            .bind(draft_id)
            .execute(&mut *tx)
            .await?;
        let Some(now) = draft(&mut tx, draft_id).await? else {
            return Ok(Decided::NotFound);
        };
        if !now["decision"].is_null() {
            return Ok(Decided::Conflict("the draft is decided"));
        }
        if now["revision"].as_i64() != Some(i64::from(decision.revision)) {
            return Ok(Decided::Conflict("the revision is not the draft's latest"));
        }
        let version = &now["version"];
        if approve {
            let (past, unconfirmed, taken): (bool, bool, bool) = sqlx::query_as(
                "SELECT $1::date < current_date, \
                        $2::text LIKE '%확인 필요%' OR $2::text LIKE '%법률 검토 전 초안%', \
                        EXISTS (SELECT 1 FROM member.consent_terms WHERE terms_id = $3)",
            )
            .bind(version["effective_from"].as_str())
            .bind(version)
            .bind(version["terms_id"].as_str())
            .fetch_one(&mut *tx)
            .await?;
            if past {
                return Ok(Decided::NotReady("the version takes effect before today"));
            }
            if unconfirmed {
                return Ok(Decided::NotReady(
                    "the version still has a value to confirm",
                ));
            }
            if taken {
                return Ok(Decided::Conflict("the terms id is published already"));
            }
        }
        sqlx::query(
            "INSERT INTO member.consent_terms_decision (draft_id, revision, decision, decided_by) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(draft_id)
        .bind(decision.revision)
        .bind(if approve { "approved" } else { "withdrawn" })
        .bind(decider)
        .execute(&mut *tx)
        .await?;
        if approve {
            sqlx::query(
                "INSERT INTO member.consent_terms (terms_id, kind, effective_from, body) \
                 VALUES ($1, $2, $3::date, $4)",
            )
            .bind(version["terms_id"].as_str())
            .bind(version["kind"].as_str())
            .bind(version["effective_from"].as_str())
            .bind(version)
            .execute(&mut *tx)
            .await?;
        }
        let after = draft(&mut tx, draft_id).await?.unwrap_or_default();
        let action = if approve {
            "terms.approve"
        } else {
            "terms.withdraw"
        };
        let decider = format!("staff:{decider}");
        audit(&mut tx, action, &decider, &draft_id.to_string(), &after).await?;
        tx.commit().await?;
        Ok(Decided::Recorded(after))
    }
}

/// Adds `member_id`'s consent to or withdrawal from `terms_id` to the ledger, audited as `member.consent` in `tx`.
pub async fn record(
    tx: &mut PgConnection,
    member_id: Uuid,
    terms_id: &str,
    given: bool,
) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO member.consent (consent_id, member_id, terms_id, given) VALUES ($1, $2, $3, $4)")
        .bind(Uuid::now_v7())
        .bind(member_id)
        .bind(terms_id)
        .bind(given)
        .execute(&mut *tx)
        .await?;
    audit(
        tx,
        "member.consent",
        &format!("member:{member_id}"),
        &member_id.to_string(),
        &json!({ "terms_id": terms_id, "given": given }),
    )
    .await
}

/// A sign-up's consents, checked before the identity verification (its token is good for one redemption): `503`
/// `consent_unpublished` while a required kind of `membership` has no current version, `422` `consent_not_current`
/// for an id that is not one of its current versions, `403` with the action's versions (`ConsentAction`) when a
/// required one is missing; `None` when they hold.
pub async fn sign_up_consents(state: &AppState, consents: &[String]) -> Option<Response> {
    let action = match state
        .queries
        .action_terms(&state.pool, MEMBERSHIP, None)
        .await
    {
        Ok(Some(action)) => action,
        Ok(None) => return Some(StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        Err(error) => return Some(failed(&error, "sign-up consent terms")),
    };
    if action["published"] != true {
        return Some(
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "result": "consent_unpublished" })),
            )
                .into_response(),
        );
    }
    let ids = |key: &str| -> Vec<String> {
        action[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|version| version["terms_id"].as_str().map(str::to_owned))
            .collect()
    };
    let (required, offered) = (ids("required"), ids("offered"));
    if consents
        .iter()
        .any(|id| !required.contains(id) && !offered.contains(id))
    {
        return Some(
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "result": "consent_not_current" })),
            )
                .into_response(),
        );
    }
    if required.iter().any(|id| !consents.contains(id)) {
        return Some((StatusCode::FORBIDDEN, Json(action)).into_response());
    }
    None
}

fn failed(error: &sqlx::Error, what: &str) -> Response {
    tracing::error!(what, error = %error, "the member store failed");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

/// `GET /v1/consents/terms`: the current version of each kind, for anyone to read before consenting.
pub async fn current_terms(State(state): State<AppState>) -> Response {
    match state.queries.current_terms(&state.pool).await {
        Ok(terms) => Json(terms).into_response(),
        Err(error) => failed(&error, "consent terms"),
    }
}

/// `GET /v1/consents/terms/versions`: every published version, for anyone (a change is announced before its day).
pub async fn terms_versions(State(state): State<AppState>) -> Response {
    match state.queries.terms_versions(&state.pool).await {
        Ok(terms) => Json(terms).into_response(),
        Err(error) => failed(&error, "consent terms versions"),
    }
}

/// `GET /v1/consents/actions/{action}`: the action's current versions, for anyone (the sign-up form reads these).
pub async fn action_terms(State(state): State<AppState>, Path(action): Path<String>) -> Response {
    match state.queries.action_terms(&state.pool, &action, None).await {
        Ok(Some(terms)) => Json(terms).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed(&error, "action consent terms"),
    }
}

/// `GET /v1/members/me/consents/actions/{action}`: the action's current versions the member has not consented to.
/// An action's own API asks this first and refuses with it (`403`) while `required` holds any.
pub async fn my_action_terms(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(action): Path<String>,
) -> Response {
    let member_id = match me(&state, &headers).await {
        Ok(member_id) => member_id,
        Err(refused) => return refused.into_response(),
    };
    match state
        .queries
        .action_terms(&state.pool, &action, Some(member_id))
        .await
    {
        Ok(Some(terms)) => Json(terms).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed(&error, "my action consent terms"),
    }
}

/// `GET /v1/members/me/consents`: the member's consents as they now stand.
pub async fn consents(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let member_id = match me(&state, &headers).await {
        Ok(member_id) => member_id,
        Err(refused) => return refused.into_response(),
    };
    match state.queries.consents(&state.pool, member_id).await {
        Ok(consents) => Json(consents).into_response(),
        Err(error) => failed(&error, "consents"),
    }
}

/// `POST /v1/members/me/consents`: a consent to the current version, or a withdrawal.
pub async fn consent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(new): Json<NewConsent>,
) -> Response {
    let member_id = match me(&state, &headers).await {
        Ok(member_id) => member_id,
        Err(refused) => return refused.into_response(),
    };
    match state.queries.consent(&state.pool, member_id, &new).await {
        Ok(Consented::Recorded(consent)) => (StatusCode::CREATED, Json(consent)).into_response(),
        Ok(Consented::NotCurrent) => StatusCode::UNPROCESSABLE_ENTITY.into_response(),
        Ok(Consented::Required) => StatusCode::CONFLICT.into_response(),
        Err(error) => failed(&error, "consent"),
    }
}

/// `GET /v1/consents/terms/drafts`: every draft as it now stands, for staff.
pub async fn drafts(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(refusal) = staff(&state, &headers).await {
        return refusal.into_response();
    }
    match state.queries.terms_drafts(&state.pool).await {
        Ok(drafts) => Json(drafts).into_response(),
        Err(error) => failed(&error, "terms drafts"),
    }
}

/// `POST /v1/consents/terms/drafts`: a staff member writes a new draft.
pub async fn new_draft(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(version): Json<Value>,
) -> Response {
    write(&state, &headers, None, &version).await
}

/// `POST /v1/consents/terms/drafts/{draft_id}/revisions`: a staff member writes the next revision of an open draft.
pub async fn revise(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(draft_id): Path<Uuid>,
    Json(version): Json<Value>,
) -> Response {
    write(&state, &headers, Some(draft_id), &version).await
}

async fn write(
    state: &AppState,
    headers: &HeaderMap,
    draft_id: Option<Uuid>,
    version: &Value,
) -> Response {
    let writer = match staff(state, headers).await {
        Ok(writer) => writer,
        Err(refusal) => return refusal.into_response(),
    };
    if let Some(why) = invalid(version) {
        return (StatusCode::UNPROCESSABLE_ENTITY, why).into_response();
    }
    match state
        .queries
        .write_terms_draft(&state.pool, draft_id, version, &writer)
        .await
    {
        Ok(Drafted::Written(draft)) => (StatusCode::CREATED, Json(draft)).into_response(),
        Ok(Drafted::NotFound) => StatusCode::NOT_FOUND.into_response(),
        Ok(Drafted::Decided) => (StatusCode::CONFLICT, "the draft is decided").into_response(),
        Err(error) => failed(&error, "terms draft"),
    }
}

/// `POST /v1/consents/terms/drafts/{draft_id}/decision`: staff approve the latest revision, which is published, or
/// withdraw the draft.
pub async fn decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(draft_id): Path<Uuid>,
    Json(decision): Json<TermsDecision>,
) -> Response {
    let decider = match staff(&state, &headers).await {
        Ok(decider) => decider,
        Err(refusal) => return refusal.into_response(),
    };
    if !matches!(decision.decision.as_str(), "approved" | "withdrawn") {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            "a decision is approved or withdrawn",
        )
            .into_response();
    }
    match state
        .queries
        .decide_terms(&state.pool, draft_id, &decision, &decider)
        .await
    {
        Ok(Decided::Recorded(draft)) => (StatusCode::CREATED, Json(draft)).into_response(),
        Ok(Decided::NotFound) => StatusCode::NOT_FOUND.into_response(),
        Ok(Decided::Conflict(why)) => (StatusCode::CONFLICT, why).into_response(),
        Ok(Decided::NotReady(why)) => (StatusCode::UNPROCESSABLE_ENTITY, why).into_response(),
        Err(error) => failed(&error, "terms decision"),
    }
}

/// The consent routes of the `OpenAPI` document.
// One JSON literal, the routes' paths: splitting it would only scatter them.
#[allow(clippy::too_many_lines)]
pub fn openapi_paths() -> serde_json::Map<String, Value> {
    let (unsigned, no_member, unavailable) = (unsigned(), no_member(), unavailable());
    let action_parameter = || json!({ "name": "action", "in": "path", "required": true, "schema": { "type": "string", "pattern": "^[a-z_]{1,40}$" } });
    let Value::Object(paths) = json!({
        "/v1/consents/terms": {
            "get": {
                "operationId": "consentTerms",
                "summary": "지금의 약관·동의서 판, 종류마다 하나. 전문, 받는 자·목적·항목·보유 기간과 거부할 권리·불이익.",
                "security": [{}],
                "responses": { "200": list("지금의 판들.", "ConsentTerms") }
            }
        },
        "/v1/consents/terms/versions": {
            "get": {
                "operationId": "consentTermsVersions",
                "summary": "낸 판 전부, 시행일이 늦은 것부터: 지난 판, 지금의 판, 시행일 전에 공지한 판.",
                "security": [{}],
                "responses": { "200": list("낸 판들.", "ConsentTerms") }
            }
        },
        "/v1/consents/terms/drafts": {
            "get": {
                "operationId": "termsDrafts",
                "summary": "직원: 약관 초안마다 마지막 개정과 결정(열림·승인·철회). 승인된 판은 시행일부터 회원에게 보인다.",
                "security": [{ "staffToken": [] }],
                "responses": {
                    "200": list("초안들, 마지막에 쓴 것부터.", "TermsDraft"),
                    "401": { "description": "직원 토큰이 없거나 검증되지 않았다." },
                    "403": { "description": "약관을 쓰고 승인하는 역할(x-member.terms_staff)이 없다." },
                    "503": { "description": "직원 토큰을 받도록 설정되지 않았거나 서명 키를 읽지 못했다." }
                }
            },
            "post": {
                "operationId": "newTermsDraft",
                "summary": "직원: 새 약관 초안(개정 1). 판은 승인되기 전까지 회원에게 보이지 않는다.",
                "security": [{ "staffToken": [] }],
                "requestBody": body("ConsentTerms"),
                "responses": {
                    "201": answer("쓴 초안.", "TermsDraft"),
                    "401": { "description": "직원 토큰이 없거나 검증되지 않았다." },
                    "403": { "description": "약관을 쓰고 승인하는 역할(x-member.terms_staff)이 없다." },
                    "422": { "description": "판의 모양이 아니다: 종류, id, 날짜, 제목·본문, 제3자 제공 판의 받는 자와 중대한 변경." },
                    "503": { "description": "직원 토큰을 받도록 설정되지 않았거나 서명 키를 읽지 못했다." }
                }
            }
        },
        "/v1/consents/terms/drafts/{draft_id}/revisions": {
            "post": {
                "operationId": "reviseTermsDraft",
                "summary": "직원: 열린 초안의 다음 개정. 앞 개정은 그대로 남는다.",
                "security": [{ "staffToken": [] }],
                "parameters": [uuid_parameter("draft_id")],
                "requestBody": body("ConsentTerms"),
                "responses": {
                    "201": answer("쓴 초안.", "TermsDraft"),
                    "401": { "description": "직원 토큰이 없거나 검증되지 않았다." },
                    "403": { "description": "약관을 쓰고 승인하는 역할(x-member.terms_staff)이 없다." },
                    "404": { "description": "그런 초안이 없다." },
                    "409": { "description": "결정된 초안이다: 바꾸려면 새 초안." },
                    "422": { "description": "판의 모양이 아니다." },
                    "503": { "description": "직원 토큰을 받도록 설정되지 않았거나 서명 키를 읽지 못했다." }
                }
            }
        },
        "/v1/consents/terms/drafts/{draft_id}/decision": {
            "post": {
                "operationId": "decideTermsDraft",
                "summary": "직원: 마지막 개정을 승인(게시, 시행일부터 지금의 판)하거나 초안을 철회. 그 개정을 쓴 직원도 승인한다(직원이 한 명).",
                "security": [{ "staffToken": [] }],
                "parameters": [uuid_parameter("draft_id")],
                "requestBody": body("TermsDecision"),
                "responses": {
                    "201": answer("결정한 초안.", "TermsDraft"),
                    "401": { "description": "직원 토큰이 없거나 검증되지 않았다." },
                    "403": { "description": "약관을 쓰고 승인하는 역할(x-member.terms_staff)이 없다." },
                    "404": { "description": "그런 초안이 없다." },
                    "409": { "description": "결정된 초안이거나, 마지막 개정이 아니거나, 그 판 id 가 이미 게시됐다." },
                    "422": { "description": "시행일이 오늘보다 앞이거나 【확인 필요】·법률 검토 전 표시가 남았다." },
                    "503": { "description": "직원 토큰을 받도록 설정되지 않았거나 서명 키를 읽지 못했다." }
                }
            }
        },
        "/v1/consents/actions/{action}": {
            "get": {
                "operationId": "actionConsentTerms",
                "summary": "한 행동(x-member.consents: membership 가입, deal_request 매수·매도 의뢰)의 지금 판: 필수 판과 같이 묻는 선택 판. 가입 화면이 읽는다.",
                "security": [{}],
                "parameters": [action_parameter()],
                "responses": {
                    "200": answer("행동의 판.", "ConsentAction"),
                    "404": { "description": "그런 행동이 없다." }
                }
            }
        },
        "/v1/members/me/consents/actions/{action}": {
            "get": {
                "operationId": "myActionConsentTerms",
                "summary": "한 행동의 지금 판 가운데 회원이 아직 동의하지 않은 것. 행동의 API 는 처리 첫 줄에 이것을 묻고, required 가 남았으면 이 답 그대로 403 으로 거절한다. 화면은 그 판을 보여 주고 동의를 받은 뒤 같은 요청을 다시 보낸다. 가입의 필수 판이 남았으면 로그인 때 묻는다.",
                "security": [{ "memberToken": [] }],
                "parameters": [action_parameter()],
                "responses": {
                    "200": answer("남은 판.", "ConsentAction"),
                    "401": unsigned, "404": { "description": "그런 행동이 없거나, 이 로그인의 회원이 없다(탈퇴·정지도 같다)." }, "503": unavailable
                }
            }
        },
        "/v1/members/me/consents": {
            "get": {
                "operationId": "consents",
                "summary": "회원이 답한 판마다 지금의 동의 또는 철회.",
                "security": [{ "memberToken": [] }],
                "responses": {
                    "200": list("지금의 동의.", "Consent"),
                    "401": unsigned, "404": no_member, "503": unavailable
                }
            },
            "post": {
                "operationId": "consent",
                "summary": "동의 또는 철회. 동의는 지금의 판에만 주고, 철회는 낸 판 어디에나 한다(이용약관·개인정보 수집·이용은 탈퇴로만 끝난다). 중대한 변경의 판은 옛 판의 동의를 잇지 않는다.",
                "security": [{ "memberToken": [] }],
                "requestBody": body("NewConsent"),
                "responses": {
                    "201": answer("기록한 지금의 동의.", "Consent"),
                    "401": unsigned, "404": no_member,
                    "409": { "description": "이용약관·개인정보 수집·이용에서 철회했다: 탈퇴로만 끝난다." },
                    "422": { "description": "그런 판이 없거나, 지금의 판이 아닌 판에 동의했다." },
                    "503": unavailable
                }
            }
        }
    }) else {
        unreachable!("a JSON object literal")
    };
    paths
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::invalid;

    fn version(kind: &str, recipients: &Value) -> Value {
        json!({ "terms_id": "third-party-2099-01", "kind": kind, "title": "합성 판", "effective_from": "2099-01-01",
            "major": true, "body": "합성 전문", "recipients": recipients, "refusal_right": "", "refusal_consequence": "" })
    }

    fn recipient(id: &str) -> Value {
        json!({ "recipient_id": id, "name": "", "purpose": "", "items": [], "retention": "" })
    }

    #[test]
    fn a_terms_version_is_checked_before_a_draft_holds_it() {
        let one = json!([recipient("synthetic-recipient")]);
        assert_eq!(invalid(&version("third_party", &one)), None);
        assert!(
            invalid(&version("third_party", &json!([]))).is_some(),
            "third party without a recipient"
        );
        assert!(
            invalid(&version("marketing", &one)).is_some(),
            "marketing with a recipient"
        );
        assert!(
            invalid(&version("other", &one)).is_some(),
            "an unknown kind"
        );
        assert_eq!(invalid(&version("terms_of_service", &json!([]))), None);
        assert!(
            invalid(&version("privacy_policy", &one)).is_some(),
            "a privacy policy with a recipient"
        );
        let mut minor = version("third_party", &one);
        minor["major"] = json!(false);
        assert!(invalid(&minor).is_some(), "a minor third-party version");
        let mut blank = version("marketing", &json!([]));
        blank["body"] = json!(" ");
        assert!(invalid(&blank).is_some(), "no body");
        let twice = json!([
            recipient("synthetic-recipient"),
            recipient("synthetic-recipient")
        ]);
        assert!(
            invalid(&version("third_party", &twice)).is_some(),
            "a recipient twice"
        );
        assert!(invalid(&version("third_party", &json!([recipient("Upper")]))).is_some());
        let mut dated = version("marketing", &json!([]));
        dated["effective_from"] = json!("2099-1-1");
        assert!(invalid(&dated).is_some(), "not a date");
        let mut extra = version("marketing", &json!([]));
        extra["other"] = json!(1);
        assert!(invalid(&extra).is_some(), "an unknown field");
    }
}
