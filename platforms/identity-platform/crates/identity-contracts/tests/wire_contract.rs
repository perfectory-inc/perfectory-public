//! Identity v1 wire contract compatibility tests.

use chrono::Utc;
use identity_contracts::{
    AssignStaffRoleRequest, PolicyDecisionRequest, PolicyDecisionResponse, PrincipalId,
    ResourceAction, StaffRoleResponse, VerifyStaffSessionResponse, ASSIGN_STAFF_ROLE_ROUTE,
    POLICY_DECISION_ROUTE, STAFF_EXTERNAL_ACCOUNTS_ROUTE, VERIFY_STAFF_SESSION_ROUTE,
};
use uuid::Uuid;

#[test]
fn policy_decision_contract_round_trips_without_bearer_token(
) -> Result<(), Box<dyn std::error::Error>> {
    let request = PolicyDecisionRequest {
        resource: "foundation.catalog".to_owned(),
        action: "write".to_owned(),
        resource_id: None,
        trace_id: "trace-1".to_owned(),
    };
    let json = serde_json::to_value(&request)?;
    assert!(json.get("bearer_token").is_none());
    assert_eq!(json["resource"], "foundation.catalog");

    let response = PolicyDecisionResponse {
        principal_id: PrincipalId::new(Uuid::nil()),
        decision: ResourceAction::Allow,
        reason_code: "role_grant".to_owned(),
        evaluated_at: Utc::now(),
    };
    assert_eq!(
        serde_json::from_value::<PolicyDecisionResponse>(serde_json::to_value(&response)?)?,
        response
    );
    Ok(())
}

#[test]
fn staff_contracts_publish_v1_routes_without_credentials() -> Result<(), Box<dyn std::error::Error>>
{
    assert_eq!(
        VERIFY_STAFF_SESSION_ROUTE,
        "/identity/v1/staff/sessions/verify"
    );
    assert_eq!(
        ASSIGN_STAFF_ROLE_ROUTE,
        "/identity/v1/staff/{staff_id}/roles"
    );
    assert_eq!(POLICY_DECISION_ROUTE, "/identity/v1/policy/decisions");
    assert_eq!(
        STAFF_EXTERNAL_ACCOUNTS_ROUTE,
        "/identity/v1/staff/{staff_id}/external-accounts"
    );

    let principal_id = PrincipalId::new(Uuid::nil());
    let session = VerifyStaffSessionResponse {
        principal_id,
        email: "staff@example.test".to_owned(),
        display_name: "Staff".to_owned(),
        roles: vec!["MASTER_ADMIN".to_owned()],
        expires_at: Utc::now(),
    };
    let role_request = AssignStaffRoleRequest {
        role_code: "COMPLEX_EDITOR".to_owned(),
    };
    let role_response = StaffRoleResponse {
        principal_id,
        role_code: role_request.role_code.clone(),
        granted_at: Utc::now(),
        granted_by: principal_id,
    };

    for value in [
        serde_json::to_value(session)?,
        serde_json::to_value(role_request)?,
        serde_json::to_value(role_response)?,
    ] {
        assert!(value.get("bearer_token").is_none());
        assert!(value.get("id_token").is_none());
    }
    Ok(())
}
