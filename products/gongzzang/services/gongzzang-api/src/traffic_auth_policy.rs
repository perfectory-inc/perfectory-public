//! Generated traffic/auth serving policy from contracts/traffic-auth-policy-registry.v1.json.
//! Run `cargo run -p gongzzang-api --bin generate-traffic-auth-policy` after editing the registry.

use crate::backend_rate_limit::{BackendRateKeyStrategy, BackendRateRule};
use crate::route_policy::BackendRoutePolicy;
use shared_kernel::member::UserRole;

pub const BACKEND_ROUTE_POLICIES: &[BackendRoutePolicy] = &[
    BackendRoutePolicy {
        method: "GET",
        path: "/healthz",
        rate: None,
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "GET",
        path: "/readyz",
        rate: None,
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "GET",
        path: "/readyz/db",
        rate: None,
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "GET",
        path: "/users/me",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:authenticated-read",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 240,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "POST",
        path: "/listings",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:privileged-write",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 60,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "POST",
        path: "/listings/{id}/photos",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:privileged-write",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 60,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "GET",
        path: "/listings/{listing_id}/photos/{photo_id}",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:authenticated-read",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 240,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "DELETE",
        path: "/listings/{listing_id}/photos/{photo_id}",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:privileged-write",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 60,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "POST",
        path: "/listings/{listing_id}/photos/{photo_id}/confirm",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:privileged-write",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 60,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "POST",
        path: "/listings/{id}/bookmark",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:authenticated-write",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 120,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "DELETE",
        path: "/listings/{id}/bookmark",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:authenticated-write",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 120,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "GET",
        path: "/me/bookmarks",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:authenticated-read",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 240,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "POST",
        path: "/admin/listings/{id}/approve",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:privileged-write",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 60,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[UserRole::Admin, UserRole::Operator],
    },
    BackendRoutePolicy {
        method: "POST",
        path: "/admin/listings/{id}/reject",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:privileged-write",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 60,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[UserRole::Admin, UserRole::Operator],
    },
    BackendRoutePolicy {
        method: "GET",
        path: "/me/notifications",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:authenticated-read",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 240,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "GET",
        path: "/me/notifications/unread-count",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:authenticated-read",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 240,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "PATCH",
        path: "/me/notifications/{id}/read",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:authenticated-write",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 120,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "POST",
        path: "/me/notifications/mark-all-read",
        rate: Some(BackendRateRule {
            key_prefix: "api-proxy:authenticated-write",
            key_strategy: BackendRateKeyStrategy::SessionSub,
            limit: 120,
            window_seconds: 60,
            problem_type: "proxy/too-many-requests",
        }),
        required_roles: &[],
    },
    BackendRoutePolicy {
        method: "POST",
        path: "/internal/auth/event",
        rate: None,
        required_roles: &[],
    },
];
