//! Versioned HTTP contracts published by Identity Platform.
//!
//! These types define the stable v1 boundary between Identity Platform and its consumers. They do
//! not depend on Identity implementation crates or legacy staff-identity code.

#![deny(missing_docs)]

/// Versioned Identity HTTP routes and DTOs.
pub mod http;

pub use http::{
    AssignStaffRoleRequest, ExternalAccountChange, PolicyDecisionRequest, PolicyDecisionResponse,
    PrincipalId, ResourceAction, StaffExternalAccountRequest, StaffExternalAccountResponse,
    StaffRoleResponse, VerifyStaffSessionResponse, ASSIGN_STAFF_ROLE_ROUTE, POLICY_DECISION_ROUTE,
    REVOKE_STAFF_SESSION_ROUTE, STAFF_EXTERNAL_ACCOUNTS_ROUTE, VERIFY_STAFF_SESSION_ROUTE,
};
