//! Deterministic `OpenAPI` document for Identity v1.

use utoipa::openapi::info::LicenseBuilder;
use utoipa::openapi::security::{Http, HttpAuthScheme, SecurityScheme};
use utoipa::openapi::OpenApi;
use utoipa::{Modify, OpenApi as OpenApiDerive};

use crate::error::ApiErrorResponse;
use crate::routes::staff_accounts::{
    ChangeStaffRolesRequest, InviteStaffRequest, InviteStaffResponse, InviteSteps,
    PasswordLinkResponse, RenameStaffRequest, StaffAccount, StaffAccounts, StaffChangeReason,
    StaffName, StaffNames, StaffPassword, StepResult,
};
use crate::routes::staff_audit::StaffAuditEvents;
use crate::routes::{HealthResponse, ReadinessResponse};
use crate::staff_accounts::{StaffAuditEvent, StaffRole, StaffState};
use identity_contracts::{
    AssignStaffRoleRequest, ExternalAccountChange, PolicyDecisionRequest, PolicyDecisionResponse,
    PrincipalId, ResourceAction, StaffExternalAccountRequest, StaffExternalAccountResponse,
    StaffRoleResponse, VerifyStaffSessionResponse,
};

#[derive(OpenApiDerive)]
#[openapi(
    info(
        title = "Identity Platform API",
        version = "1.0.0",
        description = "Versioned staff identity, role assignment, and policy decision API.",
        contact(name = "Perfectory", email = "engineering@perfectory.invalid")
    ),
    paths(
        crate::routes::live,
        crate::routes::ready,
        crate::routes::policy::decide,
        crate::routes::staff::verify_session,
        crate::routes::staff::revoke_session,
        crate::routes::staff::assign_role,
        crate::routes::staff::change_external_account,
        crate::routes::staff_accounts::list,
        crate::routes::staff_accounts::invite,
        crate::routes::staff_accounts::change_roles,
        crate::routes::staff_accounts::rename,
        crate::routes::staff_accounts::deactivate,
        crate::routes::staff_accounts::password_link,
        crate::routes::staff_accounts::names,
        crate::routes::staff_accounts::password,
        crate::routes::staff_audit::since
    ),
    components(schemas(
        ApiErrorResponse,
        AssignStaffRoleRequest,
        ChangeStaffRolesRequest,
        ExternalAccountChange,
        HealthResponse,
        InviteStaffRequest,
        InviteStaffResponse,
        InviteSteps,
        PasswordLinkResponse,
        PolicyDecisionRequest,
        PolicyDecisionResponse,
        PrincipalId,
        ReadinessResponse,
        RenameStaffRequest,
        ResourceAction,
        StaffAccount,
        StaffAccounts,
        StaffAuditEvent,
        StaffAuditEvents,
        StaffChangeReason,
        StaffExternalAccountRequest,
        StaffExternalAccountResponse,
        StaffName,
        StaffNames,
        StaffPassword,
        StaffRole,
        StaffRoleResponse,
        StaffState,
        StepResult,
        VerifyStaffSessionResponse
    )),
    modifiers(&BearerSecurity, &IdentityLicense)
)]
struct IdentityApiDoc;

const PROPRIETARY_LICENSE_ID: &str = "LicenseRef-Proprietary";

struct IdentityLicense;

impl Modify for IdentityLicense {
    fn modify(&self, openapi: &mut OpenApi) {
        openapi.info.license = Some(
            LicenseBuilder::new()
                .name(PROPRIETARY_LICENSE_ID)
                .identifier(Some(PROPRIETARY_LICENSE_ID))
                .build(),
        );
    }
}

struct BearerSecurity;

impl Modify for BearerSecurity {
    fn modify(&self, openapi: &mut OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "bearerAuth",
                SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)),
            );
        }
    }
}

/// Returns the deterministic Identity v1 `OpenAPI` model.
#[must_use]
pub fn openapi_document() -> OpenApi {
    IdentityApiDoc::openapi()
}
