//! What every HTTP service of the platform is behind.
//!
//! A service writes its routes, each with the [`Door`] its callers come through, and its handlers; the rest is here
//! once: who the caller is ([`access`]), the one error every refusal is ([`problem`]), one log line a request
//! ([`request`]), the one door to the audit log ([`audit`]), the one way out ([`outward`]), the one way to its database
//! ([`store`]), a write sent again done once ([`once`]), what it does again and again
//! beside its requests ([`rounds`]), the limits and the start ([`run`]). A route without a door,
//! and a handler that takes a caller its door does not let in, do not compile.
//!
//! ```compile_fail
//! # use service_shell::{routes, Api};
//! #[utoipa::path(get, path = "/v1/things", responses((status = 200)))]
//! async fn things() -> &'static str { "things" }
//! let api = Api::<()>::new().route(routes!(things));
//! ```
//!
//! ```compile_fail
//! # use service_shell::{routes, Api, Caller, Member, Public};
//! #[utoipa::path(get, path = "/v1/me", responses((status = 200)))]
//! async fn me(caller: Caller<Member>) -> String { caller.member_id.to_string() }
//! let api = Api::<()>::new().route(Public { because: "it is not" }, routes!(me));
//! ```
//!
//! ```
//! # use service_shell::{routes, Api, Caller, Member};
//! #[utoipa::path(get, path = "/v1/me", responses((status = 200)))]
//! async fn me(caller: Caller<Member>) -> String { caller.member_id.to_string() }
//! let api = Api::<()>::new().route(Member, routes!(me));
//! ```

// The traits' own signatures are `async`; a door or an extractor that waits for nothing keeps their shape.
#![allow(clippy::unused_async_trait_impl)]

pub mod access;
pub mod api;
pub mod audit;
pub mod duty;
pub mod once;
pub mod outward;
pub mod page;
pub mod problem;
pub mod request;
pub mod role_token;
pub mod rounds;
pub mod run;
pub mod store;

pub use access::{
    Caller, Door, GuestOrMember, Identities, Joined, Member, MemberEvenSuspended, Members, Passes,
    Public, Service, Services, SignedIn, Staff, Standing, Tokens, WithPass,
};
pub use api::{Api, At, Behind};
pub use duty::Duty;
pub use once::{commit, commit_so_far, Answers};
pub use outward::{inward, outward, Inward};
pub use page::{Page, PageQuery};
pub use problem::{Bytes, Json, Path, Problem, Query, Refused, Violation};
pub use request::RequestId;
pub use role_token::RoleToken;
pub use rounds::{Deadline, Round};
pub use run::{healthy, log, serve, Limits};
pub use store::{store, store_with};
pub use utoipa_axum::{router::UtoipaMethodRouterExt, routes};
