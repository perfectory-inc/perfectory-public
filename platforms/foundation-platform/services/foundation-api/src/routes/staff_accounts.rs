//! Staff accounts at the console: who works here, what each may do, and the links that let them in.
//!
//! The door asks the token for its role; [`crate::staff_accounts`] asks the login server again, whose word is the later
//! one.

use std::time::Duration;

use axum::{extract::State, http::StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use service_shell::{
    request::answering, routes, Api, At, Caller, Json, Path, Problem, Query, Staff,
};
use utoipa::{IntoParams, OpenApi, ToSchema};

use super::{bad_query, door, Answer};
use crate::{
    roles::{self, StaffRole},
    staff_accounts::{Actor, Change, Done, Listed, Refusal, StaffState},
    state::AppState,
};

/// How long a change may take: the login server is asked until it lists what it was told. The console waits a second
/// longer.
const WITHIN: Duration = Duration::from_secs(14);

pub(super) fn api() -> Api<AppState> {
    let accounts = door::staff_accounts;
    Api::new()
        .route_within(WITHIN, accounts(), routes!(list, invite))
        .route_within(WITHIN, accounts(), routes!(change_roles))
        .route_within(WITHIN, accounts(), routes!(rename))
        .route_within(WITHIN, accounts(), routes!(deactivate))
        .route_within(WITHIN, accounts(), routes!(password_link))
        .route(door::any_staff(), routes!(names))
        .route(door::any_staff(), routes!(password))
}

#[derive(OpenApi)]
#[openapi(info(
    title = "Foundation Platform staff accounts API",
    version = "1.0.0",
    description = "Let staff in and out, give them their roles and their names, and read the names of staff."
))]
struct Document;

/// The deterministic `OpenAPI` document of the staff accounts API.
#[must_use]
pub fn staff_accounts_openapi_document() -> utoipa::openapi::OpenApi {
    Document::openapi().merge_from(api().openapi(At::Console))
}

impl From<Refusal> for Problem {
    fn from(refusal: Refusal) -> Self {
        let conflict = |code: &'static str, detail: &'static str| {
            Self::new(StatusCode::CONFLICT, code, detail)
        };
        match refusal {
            Refusal::Forbidden => Self::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                "지금 일하는 관리자만 할 수 있습니다.",
            ),
            Refusal::Invalid => Self::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "적은 것이 맞지 않습니다.",
            ),
            Refusal::NotFound => {
                Self::new(StatusCode::NOT_FOUND, "staff_not_found", "없는 직원입니다.")
            }
            Refusal::Changed => {
                conflict("changed", "그 사이에 다른 관리자가 이 직원을 바꿨습니다.")
            }
            Refusal::LastAdmin => conflict("last_admin", "마지막 관리자입니다."),
            Refusal::AlreadyActive => conflict("already_active", "이미 일하는 직원입니다."),
            Refusal::NotActive => conflict("not_active", "지금 일하는 직원이 아닙니다."),
            Refusal::Unavailable(cause) => Self::unavailable(anyhow::Error::msg(cause)),
        }
    }
}

/// The most names one call asks for.
const NAMES: usize = 100;

/// One person of the staff.
#[derive(Serialize, ToSchema)]
pub(super) struct StaffAccount {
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
pub(super) struct StaffAccounts {
    roles: Vec<StaffRole>,
    items: Vec<StaffAccount>,
}

/// Whom to let in, as what and why.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct InviteStaffRequest {
    email: String,
    name: String,
    roles: Vec<String>,
    reason: String,
}

/// Whether a step of an invitation is done.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum StepResult {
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
pub(super) struct InviteSteps {
    account: StepResult,
    console_access: StepResult,
    roles: StepResult,
}

/// What an invitation made.
#[derive(Serialize, ToSchema)]
pub(super) struct InviteStaffResponse {
    account: StaffAccount,
    steps: InviteSteps,
    /// The link they set their password with: here once and nowhere again. Null when they have a password.
    invite_link: Option<String>,
    invite_expires_at: Option<DateTime<Utc>>,
}

/// The roles a person is to hold, and why.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ChangeStaffRolesRequest {
    roles: Vec<String>,
    revision: String,
    reason: String,
}

/// What a person is called, and why.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct RenameStaffRequest {
    name: String,
    reason: String,
}

/// Why it is done.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct StaffChangeReason {
    reason: String,
}

/// A link to a new password: here once and nowhere again.
#[derive(Serialize, ToSchema)]
pub(super) struct PasswordLinkResponse {
    link: String,
    expires_at: DateTime<Utc>,
}

/// Whose names to read.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct StaffNamesQuery {
    /// Staff numbers, by commas: 100 at most.
    ids: String,
}

/// One person's name.
#[derive(Serialize, ToSchema)]
pub(super) struct StaffName {
    user_id: String,
    name: String,
}

/// When the caller's own password was last set. A console session signed in before it is over.
#[derive(Serialize, ToSchema)]
pub(super) struct StaffPassword {
    /// Null when none was ever set.
    #[schema(required = true)]
    changed_at: Option<DateTime<Utc>>,
}

/// The names found: a number that is nobody of the staff, or that no administrator named yet, is not there.
#[derive(Serialize, ToSchema)]
pub(super) struct StaffNames {
    items: Vec<StaffName>,
}

#[utoipa::path(
    get,
    path = "/identity/v1/staff-accounts",
    operation_id = "listStaffAccounts",
    responses(
        (status = 200, description = "Everybody of the staff and the roles there are", body = StaffAccounts),
    )
)]
async fn list(caller: Caller<Staff>, State(state): State<AppState>) -> Answer<Json<StaffAccounts>> {
    let actor = actor(&caller);
    let items = state.staff_accounts.list(&actor).await?;
    Ok(Json(StaffAccounts {
        roles: roles::ALL.to_vec(),
        items: items.into_iter().map(StaffAccount::from).collect(),
    }))
}

#[utoipa::path(
    post,
    path = "/identity/v1/staff-accounts",
    operation_id = "inviteStaff",
    request_body = InviteStaffRequest,
    responses(
        (status = 200, description = "Let in, or by half: `steps` says which", body = InviteStaffResponse),
    )
)]
async fn invite(
    caller: Caller<Staff>,
    State(state): State<AppState>,
    Json(request): Json<InviteStaffRequest>,
) -> Answer<Json<InviteStaffResponse>> {
    let actor = actor(&caller);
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
    operation_id = "changeStaffRoles",
    params(("user_id" = String, Path, description = "Their number at the login server")),
    request_body = ChangeStaffRolesRequest,
    responses(
        (status = 200, description = "They hold exactly these roles", body = StaffAccount),
    )
)]
async fn change_roles(
    caller: Caller<Staff>,
    State(state): State<AppState>,
    Path(user_id): Path<String>,
    Json(request): Json<ChangeStaffRolesRequest>,
) -> Answer<Json<StaffAccount>> {
    let actor = actor(&caller);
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
    operation_id = "renameStaff",
    params(("user_id" = String, Path, description = "Their number at the login server")),
    request_body = RenameStaffRequest,
    responses(
        (status = 200, description = "They are called this, in the tokens they are given from now on too", body = StaffAccount),
    )
)]
async fn rename(
    caller: Caller<Staff>,
    State(state): State<AppState>,
    Path(user_id): Path<String>,
    Json(request): Json<RenameStaffRequest>,
) -> Answer<Json<StaffAccount>> {
    let actor = actor(&caller);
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
    operation_id = "deactivateStaff",
    params(("user_id" = String, Path, description = "Their number at the login server")),
    request_body = StaffChangeReason,
    responses(
        (status = 200, description = "Every door is shut to them", body = StaffAccount),
    )
)]
async fn deactivate(
    caller: Caller<Staff>,
    State(state): State<AppState>,
    Path(user_id): Path<String>,
    Json(request): Json<StaffChangeReason>,
) -> Answer<Json<StaffAccount>> {
    let actor = actor(&caller);
    let done = state
        .staff_accounts
        .change(actor, Change::Deactivate { user_id }, request.reason)
        .await?;
    account(done).map(Json)
}

#[utoipa::path(
    post,
    path = "/identity/v1/staff-accounts/{user_id}/password-link",
    operation_id = "makeStaffPasswordLink",
    params(("user_id" = String, Path, description = "Their number at the login server")),
    request_body = StaffChangeReason,
    responses(
        (status = 200, description = "The link they set a new password with; an earlier one is dead", body = PasswordLinkResponse),
    )
)]
async fn password_link(
    caller: Caller<Staff>,
    State(state): State<AppState>,
    Path(user_id): Path<String>,
    Json(request): Json<StaffChangeReason>,
) -> Answer<Json<PasswordLinkResponse>> {
    let actor = actor(&caller);
    let done = state
        .staff_accounts
        .change(actor, Change::PasswordLink { user_id }, request.reason)
        .await?;
    let link = done
        .link
        .ok_or_else(|| Problem::internal("a change without its link"))?;
    Ok(Json(PasswordLinkResponse {
        link: link.url,
        expires_at: link.expires_at,
    }))
}

#[utoipa::path(
    get,
    path = "/identity/v1/staff-names",
    operation_id = "staffNames",
    params(StaffNamesQuery),
    responses(
        (status = 200, description = "The names, of those let out too", body = StaffNames),
    )
)]
async fn names(
    State(state): State<AppState>,
    Query(query): Query<StaffNamesQuery>,
) -> Answer<Json<StaffNames>> {
    let ids = numbers(&query.ids)
        .ok_or_else(|| bad_query("ids", "쉼표로 이은 직원 번호 1개에서 100개까지."))?;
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
    operation_id = "staffPasswordChangedAt",
    responses(
        (status = 200, description = "When the caller's own password was last set", body = StaffPassword),
    )
)]
async fn password(
    caller: Caller<Staff>,
    State(state): State<AppState>,
) -> Answer<Json<StaffPassword>> {
    let changed_at = state
        .staff_accounts
        .password_changed_at(&caller.staff_id)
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

fn account(done: Done) -> Answer<StaffAccount> {
    done.account
        .map(StaffAccount::from)
        .ok_or_else(|| Problem::internal("a change without its account"))
}

/// Who asks, and the request's number: the change goes on where the request is no longer at hand.
fn actor(caller: &Caller<Staff>) -> Actor {
    Actor {
        number: caller.staff_id.clone(),
        request: answering(),
    }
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
