//! Staff accounts at the console: who works here, what each may do, and the links that let them in.

use std::sync::Arc;

use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use staff_identity_application::VerifyStaffSessionInput;
use utoipa::{IntoParams, ToSchema};

use super::staff::{bearer_credential, map_staff_auth_error};
use crate::error::{ApiError, ApiErrorResponse};
use crate::staff_accounts::{Actor, Change, Done, Listed, StaffRole, StaffState};
use crate::state::AppState;

/// The most names one call asks for.
const NAMES: usize = 100;

/// One person of the staff.
#[derive(Serialize, ToSchema)]
pub struct StaffAccount {
    /// Their number at the login server.
    user_id: String,
    /// The name an administrator wrote. Null until one did.
    name: Option<String>,
    email: String,
    state: StaffState,
    /// The roles they hold now.
    roles: Vec<String>,
    /// What a change of these roles is decided on: sent back with it, and refused when it is no longer so.
    revision: String,
    /// Nobody else could do what they alone may do, so they are not let out.
    last_admin: bool,
}

impl From<Listed> for StaffAccount {
    fn from(listed: Listed) -> Self {
        Self {
            user_id: listed.user_id,
            name: listed.name,
            email: listed.email,
            state: listed.state,
            roles: listed.roles,
            revision: listed.revision,
            last_admin: listed.last_admin,
        }
    }
}

/// Everybody of the staff, and the roles there are.
#[derive(Serialize, ToSchema)]
pub struct StaffAccounts {
    roles: Vec<StaffRole>,
    items: Vec<StaffAccount>,
}

/// Whom to let in, as what and why.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InviteStaffRequest {
    email: String,
    name: String,
    roles: Vec<String>,
    reason: String,
}

/// Whether a step of an invitation is done.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepResult {
    /// It holds.
    Done,
    /// It does not: the same invitation again does it.
    Failed,
}

impl From<bool> for StepResult {
    fn from(done: bool) -> Self {
        if done {
            Self::Done
        } else {
            Self::Failed
        }
    }
}

/// The steps of an invitation.
#[derive(Serialize, ToSchema)]
pub struct InviteSteps {
    account: StepResult,
    console_access: StepResult,
    roles: StepResult,
}

/// What an invitation made.
#[derive(Serialize, ToSchema)]
pub struct InviteStaffResponse {
    account: StaffAccount,
    steps: InviteSteps,
    /// The link they set their password with: here once and nowhere again. Null when they have a password.
    invite_link: Option<String>,
    invite_expires_at: Option<DateTime<Utc>>,
}

/// The roles a person is to hold, and why.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeStaffRolesRequest {
    roles: Vec<String>,
    revision: String,
    reason: String,
}

/// What a person is called, and why.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameStaffRequest {
    name: String,
    reason: String,
}

/// Why it is done.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StaffChangeReason {
    reason: String,
}

/// A link to a new password: here once and nowhere again.
#[derive(Serialize, ToSchema)]
pub struct PasswordLinkResponse {
    link: String,
    expires_at: DateTime<Utc>,
}

/// Whose names to read.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StaffNamesQuery {
    /// Staff numbers, by commas: 100 at most.
    ids: String,
}

/// One person's name.
#[derive(Serialize, ToSchema)]
pub struct StaffName {
    user_id: String,
    name: String,
}

/// When the caller's own password was last set. A console session signed in before it is over.
#[derive(Serialize, ToSchema)]
pub struct StaffPassword {
    /// Null when none was ever set.
    #[schema(required = true)]
    changed_at: Option<DateTime<Utc>>,
}

/// The names found: a number that is nobody of the staff, or that no administrator named yet, is not there.
#[derive(Serialize, ToSchema)]
pub struct StaffNames {
    items: Vec<StaffName>,
}

#[utoipa::path(
    get,
    path = "/identity/v1/staff-accounts",
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "Everybody of the staff and the roles there are", body = StaffAccounts),
        (status = 401, description = "Credential is invalid, expired, or revoked", body = ApiErrorResponse),
        (status = 403, description = "Not a working administrator", body = ApiErrorResponse),
        (status = 503, description = "The login server or the record did not answer", body = ApiErrorResponse)
    )
)]
pub async fn list(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<StaffAccounts>, ApiError> {
    let actor = actor(&state, &headers).await?;
    let items = state.staff_accounts.list(&actor).await?;
    Ok(Json(StaffAccounts {
        roles: state.staff_accounts.roles().to_vec(),
        items: items.into_iter().map(StaffAccount::from).collect(),
    }))
}

#[utoipa::path(
    post,
    path = "/identity/v1/staff-accounts",
    request_body = InviteStaffRequest,
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "Let in, or by half: `steps` says which", body = InviteStaffResponse),
        (status = 400, description = "An address, a name, a role or a reason that cannot be", body = ApiErrorResponse),
        (status = 401, description = "Credential is invalid, expired, or revoked", body = ApiErrorResponse),
        (status = 403, description = "Not a working administrator, or one who may not give the data roles they hold", body = ApiErrorResponse),
        (status = 409, description = "`already_active`: they work here", body = ApiErrorResponse),
        (status = 503, description = "The login server or the record did not answer: nobody was let in", body = ApiErrorResponse)
    )
)]
pub async fn invite(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    request: Result<Json<InviteStaffRequest>, JsonRejection>,
) -> Result<Json<InviteStaffResponse>, ApiError> {
    let actor = actor(&state, &headers).await?;
    let Json(request) = request.map_err(|_| ApiError::BadRequest)?;
    let change = Change::Invite {
        email: request.email,
        name: request.name,
        roles: request.roles,
    };
    let done = state
        .staff_accounts
        .change(actor, change, request.reason)
        .await?;
    let steps = done.steps;
    let (invite_link, invite_expires_at) = done
        .link
        .clone()
        .map(|link| (link.url, link.expires_at))
        .unzip();
    Ok(Json(InviteStaffResponse {
        account: account(done)?,
        steps: InviteSteps {
            account: steps.account.into(),
            console_access: steps.console_access.into(),
            roles: steps.roles.into(),
        },
        invite_link,
        invite_expires_at,
    }))
}

#[utoipa::path(
    put,
    path = "/identity/v1/staff-accounts/{user_id}/roles",
    params(("user_id" = String, Path, description = "Their number at the login server")),
    request_body = ChangeStaffRolesRequest,
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "They hold exactly these roles", body = StaffAccount),
        (status = 400, description = "A role or a reason that cannot be", body = ApiErrorResponse),
        (status = 401, description = "Credential is invalid, expired, or revoked", body = ApiErrorResponse),
        (status = 403, description = "Not a working administrator", body = ApiErrorResponse),
        (status = 404, description = "Nobody of the staff", body = ApiErrorResponse),
        (status = 409, description = "`changed`, `last_admin` or `not_active`", body = ApiErrorResponse),
        (status = 503, description = "The login server or the record did not answer", body = ApiErrorResponse)
    )
)]
pub async fn change_roles(
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<String>,
    headers: HeaderMap,
    request: Result<Json<ChangeStaffRolesRequest>, JsonRejection>,
) -> Result<Json<StaffAccount>, ApiError> {
    let actor = actor(&state, &headers).await?;
    let Json(request) = request.map_err(|_| ApiError::BadRequest)?;
    let change = Change::Roles {
        user_id,
        roles: request.roles,
        revision: request.revision,
    };
    let done = state
        .staff_accounts
        .change(actor, change, request.reason)
        .await?;
    account(done).map(Json)
}

#[utoipa::path(
    put,
    path = "/identity/v1/staff-accounts/{user_id}/name",
    params(("user_id" = String, Path, description = "Their number at the login server")),
    request_body = RenameStaffRequest,
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "They are called this, in the tokens they are given from now on too", body = StaffAccount),
        (status = 400, description = "A name or a reason that cannot be", body = ApiErrorResponse),
        (status = 401, description = "Credential is invalid, expired, or revoked", body = ApiErrorResponse),
        (status = 403, description = "Not a working administrator", body = ApiErrorResponse),
        (status = 404, description = "Nobody of the staff", body = ApiErrorResponse),
        (status = 503, description = "The login server or the record did not answer", body = ApiErrorResponse)
    )
)]
pub async fn rename(
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<String>,
    headers: HeaderMap,
    request: Result<Json<RenameStaffRequest>, JsonRejection>,
) -> Result<Json<StaffAccount>, ApiError> {
    let actor = actor(&state, &headers).await?;
    let Json(request) = request.map_err(|_| ApiError::BadRequest)?;
    let change = Change::Name {
        user_id,
        name: request.name,
    };
    let done = state
        .staff_accounts
        .change(actor, change, request.reason)
        .await?;
    account(done).map(Json)
}

#[utoipa::path(
    post,
    path = "/identity/v1/staff-accounts/{user_id}/deactivate",
    params(("user_id" = String, Path, description = "Their number at the login server")),
    request_body = StaffChangeReason,
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "Every door is shut to them", body = StaffAccount),
        (status = 400, description = "A reason that cannot be", body = ApiErrorResponse),
        (status = 401, description = "Credential is invalid, expired, or revoked", body = ApiErrorResponse),
        (status = 403, description = "Not a working administrator", body = ApiErrorResponse),
        (status = 404, description = "Nobody of the staff", body = ApiErrorResponse),
        (status = 409, description = "`last_admin`: nobody else could do what they may", body = ApiErrorResponse),
        (status = 503, description = "Perhaps by half: asked again, it does the rest", body = ApiErrorResponse)
    )
)]
pub async fn deactivate(
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<String>,
    headers: HeaderMap,
    request: Result<Json<StaffChangeReason>, JsonRejection>,
) -> Result<Json<StaffAccount>, ApiError> {
    let actor = actor(&state, &headers).await?;
    let Json(request) = request.map_err(|_| ApiError::BadRequest)?;
    let done = state
        .staff_accounts
        .change(actor, Change::Deactivate { user_id }, request.reason)
        .await?;
    account(done).map(Json)
}

#[utoipa::path(
    post,
    path = "/identity/v1/staff-accounts/{user_id}/password-link",
    params(("user_id" = String, Path, description = "Their number at the login server")),
    request_body = StaffChangeReason,
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "The link they set a new password with; an earlier one is dead", body = PasswordLinkResponse),
        (status = 400, description = "A reason that cannot be", body = ApiErrorResponse),
        (status = 401, description = "Credential is invalid, expired, or revoked", body = ApiErrorResponse),
        (status = 403, description = "Not a working administrator, or one who may not give the data roles they hold", body = ApiErrorResponse),
        (status = 404, description = "Nobody of the staff", body = ApiErrorResponse),
        (status = 409, description = "`not_active`: they are invited instead", body = ApiErrorResponse),
        (status = 503, description = "The login server or the record did not answer", body = ApiErrorResponse)
    )
)]
pub async fn password_link(
    State(state): State<Arc<AppState>>,
    Path(user_id): Path<String>,
    headers: HeaderMap,
    request: Result<Json<StaffChangeReason>, JsonRejection>,
) -> Result<Json<PasswordLinkResponse>, ApiError> {
    let actor = actor(&state, &headers).await?;
    let Json(request) = request.map_err(|_| ApiError::BadRequest)?;
    let done = state
        .staff_accounts
        .change(actor, Change::PasswordLink { user_id }, request.reason)
        .await?;
    let link = done
        .link
        .ok_or_else(|| ApiError::internal("password_link", &"a change without its link"))?;
    Ok(Json(PasswordLinkResponse {
        link: link.url,
        expires_at: link.expires_at,
    }))
}

#[utoipa::path(
    get,
    path = "/identity/v1/staff-names",
    params(StaffNamesQuery),
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "The names, of those let out too", body = StaffNames),
        (status = 400, description = "No number, one that is none, or more than 100", body = ApiErrorResponse),
        (status = 401, description = "Credential is invalid, expired, or revoked", body = ApiErrorResponse),
        (status = 503, description = "The login server did not answer", body = ApiErrorResponse)
    )
)]
pub async fn names(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<StaffNamesQuery>, QueryRejection>,
) -> Result<Json<StaffNames>, ApiError> {
    actor(&state, &headers).await?;
    let Query(query) = query.map_err(|_| ApiError::BadRequest)?;
    let ids = numbers(&query.ids).ok_or(ApiError::BadRequest)?;
    let names = state.staff_accounts.names(&ids).await?;
    Ok(Json(StaffNames {
        items: names
            .into_iter()
            .map(|(user_id, name)| StaffName { user_id, name })
            .collect(),
    }))
}

#[utoipa::path(
    get,
    path = "/identity/v1/staff/password",
    security(("bearerAuth" = [])),
    responses(
        (status = 200, description = "When the caller's own password was last set", body = StaffPassword),
        (status = 401, description = "Credential is invalid, expired, or revoked", body = ApiErrorResponse),
        (status = 404, description = "The caller is nobody of the staff", body = ApiErrorResponse),
        (status = 503, description = "The login server did not answer", body = ApiErrorResponse)
    )
)]
pub async fn password(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<StaffPassword>, ApiError> {
    let actor = actor(&state, &headers).await?;
    let changed_at = state
        .staff_accounts
        .password_changed_at(&actor.subject)
        .await?;
    Ok(Json(StaffPassword { changed_at }))
}

fn numbers(ids: &str) -> Option<Vec<String>> {
    let ids: Vec<String> = ids.split(',').map(str::to_owned).collect();
    let number = |id: &String| {
        (1..=40).contains(&id.len()) && id.bytes().all(|digit| digit.is_ascii_digit())
    };
    (ids.len() <= NAMES && ids.iter().all(number)).then_some(ids)
}

fn account(done: Done) -> Result<StaffAccount, ApiError> {
    done.account
        .map(StaffAccount::from)
        .ok_or_else(|| ApiError::internal("staff_accounts", &"a change without its account"))
}

async fn actor(state: &AppState, headers: &HeaderMap) -> Result<Actor, ApiError> {
    let bearer = bearer_credential(headers)?;
    let verified = state
        .verify_staff_session
        .execute(VerifyStaffSessionInput {
            bearer_token: bearer.into_inner(),
        })
        .await
        .map_err(|error| map_staff_auth_error(&error))?;
    Ok(Actor {
        staff_id: verified.context.staff_id.as_uuid(),
        subject: verified.subject,
    })
}

#[cfg(test)]
mod tests {
    use super::numbers;

    #[test]
    fn names_are_asked_by_a_hundred_numbers_at_most() {
        assert_eq!(
            numbers("12,34"),
            Some(vec!["12".to_owned(), "34".to_owned()])
        );
        assert!(numbers(&vec!["1"; 100].join(",")).is_some());
        for refused in ["", "12,", "a", "1 2", &vec!["1"; 101].join(",")] {
            assert!(numbers(refused).is_none(), "{refused}");
        }
    }
}
