//! The service's routes, each behind its door, and their document.

use std::{sync::Arc, time::Duration};

use anyhow::Context as _;
use async_trait::async_trait;
use axum::{extract::DefaultBodyLimit, extract::FromRef, Router};
use serde_json::Value;
use service_shell::{
    routes, Api, Behind, Identities, Limits, Member, Members, Public, Service, SignedIn, Staff,
    UtoipaMethodRouterExt as _,
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    business, business_document, business_review, certificate, consent, contract, document,
    enumerated, erasure, identity, inbox, inquiry, office, paper_review, schema, sign_in, staff,
    standing, suspension, title_deed, AppState, Queries,
};

/// The product's API, which signs members in on its own screens.
pub const GONGZZANG: &str = "gongzzang";
/// The listing service, which asks what a member may list as before it writes a listing.
pub const LISTING: &str = "listing";

/// For work that waits on others: the verification agency, the tax office, Zitadel, a mailbox. Longer than they are
/// waited for, so what they answered is not dropped.
const ASKS_OTHERS: Duration = Duration::from_secs(60);
/// For a photo: its upload over a slow line, and its reading.
const TAKES_A_PHOTO: Duration = Duration::from_secs(120);

/// The staff doors, each with the roles the contract names.
struct StaffDoors {
    terms: Staff,
    office: Staff,
    inquiry: Staff,
    suspension: Staff,
    /// Any of them.
    any: Staff,
}

impl StaffDoors {
    fn from_contract(contract: &Value) -> anyhow::Result<Self> {
        let roles = |name: &str| enumerated(contract, &format!("/x-member/{name}"));
        let (terms, office, inquiry, suspension) = (
            roles("terms_staff")?,
            roles("office_staff")?,
            roles("inquiry_staff")?,
            roles("suspension_staff")?,
        );
        let mut any = [
            terms.clone(),
            office.clone(),
            inquiry.clone(),
            suspension.clone(),
        ]
        .concat();
        any.sort_unstable();
        any.dedup();
        Ok(Self {
            terms: Staff::any_of(terms),
            office: Staff::any_of(office),
            inquiry: Staff::any_of(inquiry),
            suspension: Staff::any_of(suspension),
            any: Staff::any_of(any),
        })
    }
}

impl<D> FromRef<Behind<D, Self>> for AppState {
    fn from_ref(behind: &Behind<D, Self>) -> Self {
        behind.state.clone()
    }
}

/// The members of the store who may act now (`member.acting_member`).
pub struct ActingMembers {
    /// The store.
    pub pool: PgPool,
    /// Its statements.
    pub queries: Arc<Queries>,
}

#[async_trait]
impl Members for ActingMembers {
    async fn acting(&self, subject: &str) -> anyhow::Result<Option<Uuid>> {
        self.queries.member_id(&self.pool, subject).await
    }
}

/// Every route of the service.
// One table: splitting it would only scatter the routes.
#[allow(clippy::too_many_lines)]
fn api(contract: &Value) -> anyhow::Result<Api<AppState>> {
    let staff_doors = StaffDoors::from_contract(contract)?;
    let public = |because| Public { because };
    let photo = || DefaultBodyLimit::max(certificate::MAX_BYTES);
    Ok(Api::new()
        // A person who signed in, a member or not yet one.
        .route(SignedIn, routes!(crate::me))
        .route_within(ASKS_OTHERS, SignedIn, routes!(crate::sign_up))
        .route(SignedIn, routes!(crate::me_id))
        .route_within(ASKS_OTHERS, SignedIn, routes!(identity::start))
        // A member.
        .route(Member, routes!(erasure::leave))
        .route_within(ASKS_OTHERS, Member, routes!(identity::record_verification))
        .route(Member, routes!(office::memberships))
        .route_within(ASKS_OTHERS, Member, routes!(office::claim))
        .route(
            Member,
            routes!(office::current_invite, office::remake_invite),
        )
        .route(Member, routes!(office::office_members))
        .route(Member, routes!(office::set_member_role))
        .route(Member, routes!(office::remove_member))
        .route(Member, routes!(office::invited))
        .route_within(ASKS_OTHERS, Member, routes!(office::join))
        .route(Member, routes!(business::memberships))
        .route_within(ASKS_OTHERS, Member, routes!(business::claim))
        .route(Member, routes!(business::claims))
        .route_within(
            TAKES_A_PHOTO,
            Member,
            routes!(certificate::upload).layer(photo()),
        )
        .route_within(
            TAKES_A_PHOTO,
            Member,
            routes!(business_document::upload).layer(photo()),
        )
        .route(Member, routes!(inbox::interests))
        .route(Member, routes!(inbox::take_interest, inbox::drop_interest))
        .route(Member, routes!(inbox::notifications))
        .route(Member, routes!(inbox::unread))
        .route(Member, routes!(inbox::read_all))
        .route(Member, routes!(inbox::read))
        .route(Member, routes!(consent::my_action_terms))
        .route(Member, routes!(consent::consents, consent::consent))
        // Anyone.
        .route(
            public("중개사무소의 공개 화면이 읽는다"),
            routes!(office::brokerage),
        )
        .route(
            public("시행 중인 약관은 누구나 본다"),
            routes!(consent::current_terms),
        )
        .route(
            public("지난 약관도 누구나 본다"),
            routes!(consent::terms_versions),
        )
        .route(
            public("가입 화면이 회원이 되기 전에 읽는다"),
            routes!(consent::action_terms),
        )
        // Staff.
        .route(staff_doors.any, routes!(staff::session))
        .route(
            staff_doors.terms.clone(),
            routes!(consent::drafts, consent::new_draft),
        )
        .route(staff_doors.terms.clone(), routes!(consent::revise))
        .route(staff_doors.terms, routes!(consent::decide))
        .route(staff_doors.office.clone(), routes!(staff::lookup))
        .route(
            staff_doors.office.clone(),
            routes!(staff::brokerages, staff::place),
        )
        .route(staff_doors.office.clone(), routes!(staff::remove))
        .route(staff_doors.office.clone(), routes!(certificate::staff_list))
        .route(
            staff_doors.office.clone(),
            routes!(business_document::staff_list),
        )
        .route_within(
            ASKS_OTHERS,
            staff_doors.office.clone(),
            routes!(title_deed::staff_ownership),
        )
        .route(
            staff_doors.office.clone(),
            routes!(business::staff_memberships, business::staff_place),
        )
        .route(staff_doors.office.clone(), routes!(business::staff_remove))
        .route(
            staff_doors.office.clone(),
            routes!(business_review::staff_requests),
        )
        .route(
            staff_doors.office.clone(),
            routes!(business_review::staff_decide),
        )
        .route(
            staff_doors.office.clone(),
            routes!(paper_review::staff_waiting),
        )
        .route_within(
            ASKS_OTHERS,
            staff_doors.office.clone(),
            routes!(document::http::staff_list),
        )
        .route_within(
            ASKS_OTHERS,
            staff_doors.office.clone(),
            routes!(document::http::staff_one),
        )
        .route_within(
            TAKES_A_PHOTO,
            staff_doors.office,
            routes!(paper_review::staff_mask),
        )
        .route_within(
            ASKS_OTHERS,
            staff_doors.suspension,
            routes!(suspension::suspend),
        )
        .route_within(
            ASKS_OTHERS,
            staff_doors.inquiry.clone(),
            routes!(inquiry::staff_list),
        )
        .route_within(
            ASKS_OTHERS,
            staff_doors.inquiry,
            routes!(inquiry::staff_read),
        )
        // Our own services.
        .route_within(ASKS_OTHERS, Service(GONGZZANG), routes!(sign_in::options))
        .route_within(ASKS_OTHERS, Service(GONGZZANG), routes!(sign_in::password))
        .route_within(ASKS_OTHERS, Service(GONGZZANG), routes!(sign_in::start))
        .route_within(ASKS_OTHERS, Service(GONGZZANG), routes!(sign_in::finish))
        .route(Service(LISTING), routes!(office::membership))
        .route(Service(LISTING), routes!(business::membership))
        .route_within(
            ASKS_OTHERS,
            Service(LISTING),
            routes!(standing::business_standing),
        )
        .route(Service(LISTING), routes!(title_deed::opened)))
}

/// The service, its callers known by `identities`.
///
/// # Errors
/// The contract names no roles for a staff route, or `identities` lack what a door asks.
pub fn router(state: &AppState, identities: Identities) -> anyhow::Result<Router> {
    Ok(api(&schema()?)?
        .router(state, identities, Limits::default())?
        .layer(axum::middleware::from_fn(staff::from_address)))
}

/// The member API's `OpenAPI` 3.1 document (`generated/openapi/member.v1.json`).
///
/// # Errors
/// The contract is not JSON, or defines no resource a route names.
pub fn openapi_document() -> anyhow::Result<Value> {
    let contract = schema()?;
    let document = serde_json::to_value(api(&contract)?.openapi())
        .context("the routes' document is not JSON")?;
    contract::document(document, &contract)
}
