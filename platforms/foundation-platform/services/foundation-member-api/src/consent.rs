//! Consent (root ADR-0664 §6): the terms versions `config/member-consent-terms.contract.json` publishes, each kept as
//! published, and the ledger of each member's consent to or withdrawal from one version, only ever added to. No
//! answer here holds a person's values; a change of consent is audited as `member.consent`.

use std::collections::HashSet;

use anyhow::{bail, ensure, Context};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    answer, audit, body,
    inbox::{list, me, no_member, unavailable, unsigned},
    AppState, Queries,
};

/// The published terms versions (root ADR-0664 §6).
pub const TERMS_CONTRACT: &str = include_str!("../../../config/member-consent-terms.contract.json");

/// A terms version, in the shape of the member contract's `ConsentTerms`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Terms {
    #[serde(rename = "terms_id")]
    id: String,
    kind: String,
    effective_from: String,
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

/// An id of a version or a recipient: what the store's check and the key ledger accept.
fn is_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && id.len() <= 63
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// The terms versions of `contract`, each checked: a known kind, an id the store takes, a date, one version per
/// id, and recipients (unique) for a third-party version and none for marketing.
///
/// # Errors
/// The contract is not JSON or a version breaks one of those.
pub fn terms(contract: &str) -> anyhow::Result<Vec<Value>> {
    let contract: Value = serde_json::from_str(contract)
        .context("config/member-consent-terms.contract.json is not JSON")?;
    let versions = contract["terms"]
        .as_array()
        .context("config/member-consent-terms.contract.json has no terms")?;
    let mut seen = HashSet::new();
    for version in versions {
        let terms: Terms = serde_json::from_value(version.clone())
            .context("a consent terms version is not in the shape of ConsentTerms")?;
        let id = &terms.id;
        ensure!(is_id(id), "consent terms {id:?} is not an id");
        ensure!(
            seen.insert(id.clone()),
            "consent terms {id} is published twice"
        );
        ensure!(
            terms.effective_from.len() == 10
                && terms.effective_from.bytes().enumerate().all(|(at, byte)| {
                    if at == 4 || at == 7 {
                        byte == b'-'
                    } else {
                        byte.is_ascii_digit()
                    }
                }),
            "consent terms {id}: effective_from is not YYYY-MM-DD"
        );
        let mut recipients = HashSet::new();
        for recipient in &terms.recipients {
            ensure!(
                is_id(&recipient.id),
                "consent terms {id}: recipient {:?} is not an id",
                recipient.id
            );
            ensure!(
                recipients.insert(&recipient.id),
                "consent terms {id} lists recipient {} twice",
                recipient.id
            );
        }
        match terms.kind.as_str() {
            "third_party" => ensure!(
                !recipients.is_empty(),
                "third-party terms {id} lists no recipient"
            ),
            "marketing" => ensure!(
                recipients.is_empty(),
                "marketing terms {id} lists recipients"
            ),
            other => bail!("consent terms {id} is of no kind the contract knows: {other}"),
        }
    }
    Ok(versions.clone())
}

/// Publishes `versions` to the store: each one not yet there is added, and one that is must say the same.
///
/// # Errors
/// The store cannot be read or written, or a published version says something else now: a change is a new
/// `terms_id`, never an edit (an old version's consent is not the new one's).
pub async fn publish_terms(pool: &PgPool, versions: &[Value]) -> anyhow::Result<()> {
    for version in versions {
        let id = version["terms_id"].as_str().unwrap_or_default();
        sqlx::query(
            "INSERT INTO member.consent_terms (terms_id, kind, effective_from, body) \
             VALUES ($1, $2, $3::date, $4) ON CONFLICT (terms_id) DO NOTHING",
        )
        .bind(id)
        .bind(version["kind"].as_str())
        .bind(version["effective_from"].as_str())
        .bind(version)
        .execute(pool)
        .await
        .with_context(|| format!("consent terms {id} could not be published"))?;
        let same: bool =
            sqlx::query_scalar("SELECT body = $2 FROM member.consent_terms WHERE terms_id = $1")
                .bind(id)
                .bind(version)
                .fetch_one(pool)
                .await
                .with_context(|| format!("consent terms {id} could not be read back"))?;
        ensure!(
            same,
            "consent terms {id} was published saying something else: publish a new terms_id"
        );
    }
    Ok(())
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
    /// transaction. A consent is given only to a current version; a withdrawal from any published one.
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
        let known: Option<bool> = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM member.consent_terms_current c WHERE c.terms_id = t.terms_id) \
             FROM member.consent_terms t WHERE t.terms_id = $1",
        )
        .bind(&new.terms_id)
        .fetch_optional(&mut *tx)
        .await?;
        match known {
            Some(current) if current || !new.given => {}
            _ => return Ok(Consented::NotCurrent),
        }
        sqlx::query("INSERT INTO member.consent (consent_id, member_id, terms_id, given) VALUES ($1, $2, $3, $4)")
            .bind(Uuid::now_v7())
            .bind(member_id)
            .bind(&new.terms_id)
            .bind(new.given)
            .execute(&mut *tx)
            .await?;
        audit(
            &mut tx,
            "member.consent",
            &format!("member:{member_id}"),
            &member_id.to_string(),
            &json!({ "terms_id": new.terms_id, "given": new.given }),
        )
        .await?;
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
        Err(error) => failed(&error, "consent"),
    }
}

/// The consent routes of the `OpenAPI` document.
pub fn openapi_paths() -> serde_json::Map<String, Value> {
    let (unsigned, no_member, unavailable) = (unsigned(), no_member(), unavailable());
    let Value::Object(paths) = json!({
        "/v1/consents/terms": {
            "get": {
                "operationId": "consentTerms",
                "summary": "지금의 동의서 판, 종류마다 하나. 받는 자·목적·항목·보유 기간과 거부할 권리·불이익.",
                "responses": { "200": list("지금의 판들.", "ConsentTerms") }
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
                "summary": "동의 또는 철회. 동의는 지금의 판에만 주고, 철회는 낸 판 어디에나 한다. 옛 판의 동의는 새 판의 동의가 아니다.",
                "security": [{ "memberToken": [] }],
                "requestBody": body("NewConsent"),
                "responses": {
                    "201": answer("기록한 지금의 동의.", "Consent"),
                    "401": unsigned, "404": no_member,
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
    use super::terms;

    fn version(kind: &str, recipients: &str) -> String {
        format!(
            r#"{{ "terms": [{{ "terms_id": "third-party-2099-01", "kind": "{kind}", "effective_from": "2099-01-01",
            "recipients": [{recipients}], "refusal_right": "", "refusal_consequence": "" }}] }}"#
        )
    }

    const RECIPIENT: &str = r#"{ "recipient_id": "synthetic-recipient", "name": "", "purpose": "", "items": [], "retention": "" }"#;

    #[test]
    fn a_terms_version_is_checked_before_it_is_published() {
        assert_eq!(
            terms(&version("third_party", RECIPIENT))
                .map(|t| t.len())
                .ok(),
            Some(1)
        );
        assert!(
            terms(&version("third_party", "")).is_err(),
            "third party without a recipient"
        );
        assert!(
            terms(&version("marketing", RECIPIENT)).is_err(),
            "marketing with a recipient"
        );
        assert!(
            terms(&version("other", RECIPIENT)).is_err(),
            "an unknown kind"
        );
        assert!(
            terms(&version(
                "third_party",
                &format!("{RECIPIENT}, {RECIPIENT}")
            ))
            .is_err(),
            "a recipient twice"
        );
        assert!(terms(&version(
            "third_party",
            &RECIPIENT.replace("synthetic-recipient", "Upper")
        ))
        .is_err());
        assert!(
            terms(super::TERMS_CONTRACT).is_ok(),
            "the committed contract"
        );
    }
}
