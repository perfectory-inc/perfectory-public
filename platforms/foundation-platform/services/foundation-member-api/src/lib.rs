//! The members-and-customers domain of the API platform (root ADR-0655 domain 3, ADR-0664).
//!
//! `config/member.contract.json` declares the resources; the `OpenAPI` document publishes them. The
//! store is the `member` schema of the platform's `foundation` database, which only this service's
//! role reaches (root ADR-0664 §4). A broker office copies nothing from the national roster: each
//! read joins the roster's current row of the office's key (root ADR-0550), whose tables the contract
//! names (`x-member.roster`).

use std::{net::SocketAddr, sync::Arc, time::Duration};

use anyhow::{bail, Context};
use axum::{
    extract::{Path, State},
    http::{header::AUTHORIZATION, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use foundation_identity_token::{IdentityTokenVerificationError, IdentityTokenVerifier};
use foundation_shared_kernel::settings::non_blank;
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgPool};
use uuid::Uuid;

/// The one definition of the domain's resources (root ADR-0664 §2).
pub const CONTRACT: &str = include_str!("../../../config/member.contract.json");

/// The contract's `Contact` properties, the columns of `member.contact_version` a contact is read
/// from. The contract test holds the two equal: the only resource with personal values.
pub const CONTACT_COLUMNS: [&str; 5] = ["contact_id", "member_id", "name", "email", "phone"];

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
            .map(|column| format!("'{column}', c.{column}"))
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
        })
    }

    /// The member who signs in as `zitadel_sub`, or `None`: no such member, or they left. The answer
    /// holds their contact, so it is audited in the read's own transaction (root ADR-0664 §5): one
    /// `member.read` event, actor and object the member, or no answer.
    ///
    /// # Errors
    /// The store cannot be read, or the audit event cannot be written.
    pub async fn member(
        &self,
        pool: &PgPool,
        zitadel_sub: &str,
    ) -> Result<Option<Value>, PersonalReadError> {
        let mut tx = pool.begin().await.map_err(PersonalReadError::Store)?;
        let Some(member) = sqlx::query_scalar::<_, Value>(&self.me)
            .bind(zitadel_sub)
            .fetch_optional(&mut *tx)
            .await
            .map_err(PersonalReadError::Store)?
        else {
            return Ok(None);
        };
        let member_id = member["member_id"].as_str().unwrap_or_default().to_owned();
        let event_id = Uuid::now_v7();
        sqlx::query(
            "SELECT audit.append($1, now(), 'member', $2, 'member.read', 'access', 'unlinked', NULL, $3, NULL, \
             true, NULL, 'member', $4, NULL, $5, NULL, NULL, NULL, 'succeeded', NULL, NULL)",
        )
        .bind(event_id)
        .bind(event_id.to_string())
        .bind(format!("member:{member_id}"))
        .bind(&member_id)
        .bind(json!({ "attributes": ["contact"] }))
        .execute(&mut *tx)
        .await
        .map_err(PersonalReadError::Audit)?;
        tx.commit().await.map_err(PersonalReadError::Audit)?;
        Ok(Some(member))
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
    /// listing write asks before a broker writes an office's listing (root ADR-0658 §6).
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

/// Why a read of a person's values gave no answer.
#[derive(Debug)]
pub enum PersonalReadError {
    /// The store could not be read.
    Store(sqlx::Error),
    /// The read's audit event could not be written, so nothing is answered (root ADR-0664 §5).
    Audit(sqlx::Error),
}

impl std::fmt::Display for PersonalReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(error) => write!(f, "the member store could not be read: {error}"),
            Self::Audit(error) => write!(f, "the read's audit event could not be written: {error}"),
        }
    }
}

impl std::error::Error for PersonalReadError {}

/// What every request reads.
#[derive(Clone)]
pub struct AppState {
    /// The `foundation` database: the `member` schema and the roster.
    pub pool: PgPool,
    /// The statements.
    pub queries: Arc<Queries>,
    /// Verifies a member's sign-in token.
    pub verifier: Arc<IdentityTokenVerifier>,
}

/// The routes.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/members/me", get(me))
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

/// `GET /v1/members/me`: the member the sign-in token names (root ADR-0664 §8).
async fn me(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(token) = bearer(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let subject = match state.verifier.verify_subject(token).await {
        Ok(subject) => subject,
        Err(IdentityTokenVerificationError::Unauthorized) => {
            return StatusCode::UNAUTHORIZED.into_response()
        }
        Err(IdentityTokenVerificationError::Infrastructure) => {
            tracing::error!("the identity provider's keys could not be read");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    match state.queries.member(&state.pool, &subject).await {
        Ok(Some(member)) => Json(member).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(PersonalReadError::Store(error)) => {
            tracing::error!(error = %error, "a member read failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
        Err(PersonalReadError::Audit(error)) => {
            tracing::error!(error = %error, "a member read's audit event could not be written");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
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

/// The member API's `OpenAPI` 3.1 document (`docs/openapi/member.v1.json`): the contract's
/// resources with their `x-` keys and notes left out (root ADR-0664 §2).
///
/// # Errors
/// The contract is not JSON or has no `$defs`.
pub fn openapi_document() -> anyhow::Result<Value> {
    let Some(Value::Object(schemas)) = schema()?.get_mut("$defs").map(Value::take) else {
        bail!("config/member.contract.json has no $defs");
    };
    let uuid = json!({ "type": "string", "format": "uuid" });
    let path = |name: &str| json!({ "name": name, "in": "path", "required": true, "schema": uuid });
    let answer = |description: &str, schema: &str| {
        json!({
            "description": description,
            "content": { "application/json": { "schema": { "$ref": format!("#/components/schemas/{schema}") } } }
        })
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
                }
            },
            "/v1/brokerages/{brokerage_id}": {
                "get": {
                    "operationId": "brokerage",
                    "summary": "중개사무소 하나와 지금 소속된 회원. 상호와 영업 상태는 중개사 명부의 것.",
                    "parameters": [path("brokerage_id")],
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
                    "parameters": [path("brokerage_id"), path("member_id")],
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
    #[arg(long = "database-url", env = "FOUNDATION_PLATFORM_MEMBER_API_DATABASE_URL", value_parser = non_blank)]
    pub database_url: String,
    /// The identity provider that signs members' tokens.
    #[arg(long = "oidc-issuer", env = "FOUNDATION_PLATFORM_MEMBER_API_OIDC_ISSUER", value_parser = non_blank)]
    pub oidc_issuer: String,
    /// The audience a member's token must name.
    #[arg(long = "oidc-audience", env = "FOUNDATION_PLATFORM_MEMBER_API_OIDC_AUDIENCE", value_parser = non_blank)]
    pub oidc_audience: String,
}

/// Serves until the process is stopped.
///
/// # Errors
/// The store does not connect, the issuer is not a URL the platform may call, the address does not
/// parse or bind, or the server fails.
pub async fn serve(settings: &MemberApiSettings) -> anyhow::Result<()> {
    let pool = PgPoolOptions::new()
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
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(%address, "the member API listens");
    // shortcut: no graceful shutdown (a stop drops reads in flight), until the service is deployed.
    axum::serve(
        listener,
        router(AppState {
            pool,
            queries,
            verifier: Arc::new(verifier),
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
