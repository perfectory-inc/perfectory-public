//! The service's routes, each behind its door, and their document.

use std::time::Duration;

use anyhow::Context as _;
use async_trait::async_trait;
use axum::{extract::DefaultBodyLimit, extract::FromRef, Router};
use foundation_shared_kernel::MemberId;
use serde_json::Value;
use service_shell::{
    routes, Api, At, Behind, Identities, Joined, Limits, Member, MemberEvenSuspended, Members,
    Public, Service, SignedIn, Staff, Standing, UtoipaMethodRouterExt as _, WithPass,
};
use sqlx::PgPool;

use crate::{
    access, account, claim, consent, contract, conversation, deal, document, enumerated, erasure,
    hosted_sign_in, identity, inbox, inquiry, live, me, membership, organization, papers::Takes,
    schema, sign_in, staff, staff_waiting, suspension, AppState,
};

/// The product's web, which signs members in on its own screens.
pub const GONGZZANG: &str = "gongzzang-web";
/// The listing service, which asks what a member may list as before it writes a listing.
pub const LISTING: &str = "listing-api";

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
    /// Reads the members' requests for help buying, and a contact.
    deals: Staff,
    /// Works on them: the agents of the brokerage.
    agents: Staff,
    /// Takes them back from an agent who leaves.
    managers: Staff,
    /// Who finds a member by their contact and opens them: the office's work and a suspension both start there.
    lookup: Staff,
    /// Any of them.
    any: Staff,
}

impl StaffDoors {
    fn from_contract(contract: &Value) -> anyhow::Result<Self> {
        let roles = |name: &str| enumerated(contract, &format!("/x-member/{name}"));
        let (terms, office, inquiry, suspension, deals, agents, managers) = (
            roles("terms_staff")?,
            roles("office_staff")?,
            roles("inquiry_staff")?,
            roles("suspension_staff")?,
            roles("deal_staff")?,
            roles("deal_agents")?,
            roles("deal_managers")?,
        );
        let mut any = [
            terms.clone(),
            office.clone(),
            inquiry.clone(),
            suspension.clone(),
            deals.clone(),
            agents.clone(),
            managers.clone(),
        ]
        .concat();
        any.sort_unstable();
        any.dedup();
        Ok(Self {
            terms: Staff::any_of(terms),
            lookup: Staff::any_of([office.clone(), suspension.clone()].concat()),
            office: Staff::any_of(office),
            inquiry: Staff::any_of(inquiry),
            suspension: Staff::any_of(suspension),
            deals: Staff::any_of(deals),
            agents: Staff::any_of(agents),
            managers: Staff::any_of(managers),
            any: Staff::any_of(any),
        })
    }
}

impl<D> FromRef<Behind<D, Self>> for AppState {
    fn from_ref(behind: &Behind<D, Self>) -> Self {
        behind.state.clone()
    }
}

/// The members of the store.
pub struct StoredMembers(pub PgPool);

#[async_trait]
impl Members for StoredMembers {
    async fn known(&self, subject: &str) -> anyhow::Result<Option<(MemberId, Standing)>> {
        let known = me::known(&self.0, subject).await?;
        Ok(known.map(|known| (known.member_id, known.standing)))
    }
}

/// `api` with the routes of a member's conversations; apart, for one function's stack holds only so many.
fn with_conversations(api: Api<AppState>, photo: DefaultBodyLimit) -> Api<AppState> {
    api.route(MemberEvenSuspended, routes!(conversation::http::mine))
        .route(MemberEvenSuspended, routes!(conversation::http::my_one))
        .route(MemberEvenSuspended, routes!(conversation::http::messages))
        .route(MemberEvenSuspended, routes!(conversation::http::search))
        .route(MemberEvenSuspended, routes!(conversation::http::read_up_to))
        .route(Member, routes!(conversation::http::start))
        .route(Member, routes!(conversation::http::say))
        .route(Member, routes!(conversation::http::unsay))
        .route(Member, routes!(conversation::typing::mine))
        .route(Member, routes!(conversation::report::file))
        .route(Member, routes!(conversation::visit::mine))
        .route(Member, routes!(conversation::visit::agree))
        .route(Member, routes!(conversation::visit::cancel))
        .route_within(
            TAKES_A_PHOTO,
            Member,
            routes!(conversation::photo::upload).layer(photo),
        )
        .route(MemberEvenSuspended, routes!(conversation::photo::mine))
        .route(Member, routes!(conversation::http::close))
        .route(Member, routes!(conversation::http::reopen))
        .route(Member, routes!(conversation::http::block))
        .route(Member, routes!(conversation::http::unblock))
        .route(MemberEvenSuspended, routes!(conversation::brokerage::mine))
        .route(Member, routes!(conversation::brokerage::change))
        .route(MemberEvenSuspended, routes!(conversation::alias::mine))
        .route(Member, routes!(conversation::alias::change))
        .route(MemberEvenSuspended, routes!(conversation::saved::mine))
        .route(Member, routes!(conversation::saved::change))
        .route(MemberEvenSuspended, routes!(live::pass::give))
        .route(WithPass, routes!(live::pass::open))
}

/// `api` with the routes of a member's organizations; apart for the same reason.
fn with_organizations(api: Api<AppState>) -> Api<AppState> {
    api.route(Member, routes!(membership::http::mine))
        .route(Member, routes!(membership::http::people))
        .route(Member, routes!(membership::http::colleagues))
        .route(
            Member,
            routes!(membership::http::set_role, membership::http::end),
        )
        .route(
            Member,
            routes!(membership::http::invite, membership::http::remake_invite),
        )
        .route(Member, routes!(membership::http::invited_to))
        .route_within(ASKS_OTHERS, Member, routes!(membership::http::join))
}

/// `api` with the routes of the staff who work the requests, and of their conversations; apart for the same reason.
fn with_staff_deals(
    api: Api<AppState>,
    doors: &StaffDoors,
    photo: DefaultBodyLimit,
) -> Api<AppState> {
    api.route(doors.managers.clone(), routes!(deal::assignee::list))
        .route(doors.managers.clone(), routes!(deal::assignee::release))
        .route(doors.deals.clone(), routes!(deal::staff::list))
        .route_within(ASKS_OTHERS, doors.deals.clone(), routes!(deal::staff::one))
        .route(doors.deals.clone(), routes!(deal::staff::under_contract))
        .route(doors.deals.clone(), routes!(deal::staff::contact))
        .route(doors.deals.clone(), routes!(deal::seller::contact))
        .route(doors.deals.clone(), routes!(deal::staff::candidates))
        .route(doors.deals.clone(), routes!(conversation::staff::list))
        .route(doors.deals.clone(), routes!(conversation::staff::shown))
        .route(doors.deals.clone(), routes!(conversation::staff::messages))
        .route(doors.deals.clone(), routes!(conversation::staff::search))
        .route(doors.deals.clone(), routes!(conversation::photo::staffs))
        .route(
            doors
                .deals
                .clone()
                .unrecorded("바뀐 대화의 번호만 알리고, 그 대화는 읽을 때 남는다"),
            routes!(live::staff),
        )
        .route(doors.agents.clone(), routes!(conversation::staff::say))
        .route(doors.agents.clone(), routes!(conversation::staff::unsay))
        .route(
            doors
                .agents
                .clone()
                .unrecorded("입력하는 중이라고 알릴 뿐이고 답에 아무것도 없다"),
            routes!(conversation::typing::staffs),
        )
        .route(doors.agents.clone(), routes!(conversation::saved::staffs))
        .route(
            doors.agents.clone(),
            routes!(conversation::saved::staff_change),
        )
        .route(doors.agents.clone(), routes!(conversation::visit::staffs))
        .route(
            doors.agents.clone(),
            routes!(conversation::visit::staff_agree),
        )
        .route(
            doors.agents.clone(),
            routes!(conversation::visit::staff_cancel),
        )
        .route_within(
            TAKES_A_PHOTO,
            doors.agents.clone(),
            routes!(conversation::photo::staff_upload).layer(photo),
        )
        .route(
            doors.agents.clone(),
            routes!(conversation::staff::start_with_seller),
        )
        .route(
            doors.agents.clone(),
            routes!(conversation::staff::read_up_to),
        )
        .route_within(
            ASKS_OTHERS,
            doors.agents.clone(),
            routes!(deal::staff::send),
        )
        .route_within(
            ASKS_OTHERS,
            doors.agents.clone(),
            routes!(deal::staff::step),
        )
}

/// `api` with the routes of the staff who suspend a member, and decide the reports of messages; apart for the same reason.
fn with_suspensions(api: Api<AppState>, doors: &StaffDoors) -> Api<AppState> {
    let door = || doors.suspension.clone();
    api.route(door(), routes!(suspension::suspend))
        .route(door(), routes!(suspension::end))
        .route(door(), routes!(conversation::report::waiting))
        .route(door(), routes!(conversation::report::case))
        .route(door(), routes!(conversation::report::picture))
        .route(door(), routes!(conversation::report::decide))
}

/// Every route of the service.
// One table: splitting it would only scatter the routes.
#[allow(clippy::too_many_lines)]
fn api(contract: &Value) -> anyhow::Result<Api<AppState>> {
    let staff_doors = StaffDoors::from_contract(contract)?;
    let public = |because| Public { because };
    let anyone_of_them = Joined {
        even_suspended: true,
    };
    let at_most =
        |upload| Takes::of(contract, upload).map(|takes| DefaultBodyLimit::max(takes.max_bytes));
    let (paper, photo) = (at_most("paper_upload")?, at_most("photo_upload")?);
    let apart = with_staff_deals(
        with_organizations(with_conversations(Api::new(), photo)),
        &staff_doors,
        photo,
    );
    let apart = with_suspensions(apart, &staff_doors);
    Ok(apart
        // A person who signed in, a member or not yet one.
        .route(SignedIn, routes!(me::standing))
        .route_within(ASKS_OTHERS, SignedIn, routes!(me::come_back))
        .route_within(ASKS_OTHERS, SignedIn, routes!(crate::sign_up))
        .route_within(ASKS_OTHERS, SignedIn, routes!(identity::start))
        // A member, verified or not and suspended or not: who they are, what they agree to, and leaving.
        .route(anyone_of_them, routes!(crate::me))
        .route(anyone_of_them, routes!(erasure::leave))
        .route(anyone_of_them, routes!(consent::my_action_terms))
        .route(anyone_of_them, routes!(consent::consents, consent::consent))
        .route_within(
            ASKS_OTHERS,
            Joined {
                even_suspended: false,
            },
            routes!(identity::record_verification),
        )
        // A member who may act.
        .route_within(
            ASKS_OTHERS,
            Member,
            routes!(claim::http::new, claim::http::mine),
        )
        .route(Member, routes!(claim::http::replace_papers))
        .route(Member, routes!(claim::http::withdraw))
        .route_within(
            TAKES_A_PHOTO,
            Member,
            routes!(document::http::upload).layer(paper),
        )
        .route(Member, routes!(document::http::mine))
        .route(Member, routes!(inbox::interests))
        .route(Member, routes!(inbox::take_interest, inbox::drop_interest))
        .route(Member, routes!(inbox::notifications))
        .route(Member, routes!(inbox::unread))
        .route(Member, routes!(inbox::read_all))
        .route(Member, routes!(inbox::read))
        .route(MemberEvenSuspended, routes!(deal::http::mine))
        .route(MemberEvenSuspended, routes!(deal::http::my_one))
        .route(MemberEvenSuspended, routes!(deal::http::end))
        .route(Member, routes!(deal::http::ask))
        .route(Member, routes!(deal::http::change))
        .route(Member, routes!(deal::http::agree))
        .route(Member, routes!(deal::http::still_looking))
        .route(Member, routes!(deal::http::see))
        .route(Member, routes!(deal::http::answer))
        .route(Member, routes!(deal::office::leads))
        .route(
            Member,
            routes!(deal::office::areas, deal::office::set_areas),
        )
        // Anyone.
        .route(
            public("의뢰하기 전에, 로그인하기 전에도 요율과 중개법인을 본다"),
            routes!(deal::http::notice),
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
            public("지난 약관도 누구나 본다"),
            routes!(consent::terms_version),
        )
        .route(
            public("가입 화면이 회원이 되기 전에 읽는다"),
            routes!(consent::action_terms),
        )
        .route(
            public("중개 매물의 광고에 법으로 있어야 하는 사무소의 표시다"),
            routes!(organization::notice::read),
        )
        // Staff.
        .route(staff_doors.any, routes!(staff::session))
        .route_within(
            ASKS_OTHERS,
            Staff::any().unrecorded("몇이 기다리는지 수만 답한다"),
            routes!(staff_waiting::count),
        )
        .route(
            staff_doors.terms.clone(),
            routes!(consent::drafts, consent::new_draft),
        )
        .route(staff_doors.terms.clone(), routes!(consent::one_draft))
        .route(staff_doors.terms.clone(), routes!(consent::revise))
        .route(staff_doors.terms, routes!(consent::decide))
        .route(staff_doors.lookup.clone(), routes!(staff::lookup))
        .route(staff_doors.lookup, routes!(membership::http::staff_list))
        .route_within(
            ASKS_OTHERS,
            staff_doors.office.clone(),
            routes!(document::http::staff_ownership),
        )
        .route(
            staff_doors.office.clone(),
            routes!(membership::http::staff_place),
        )
        .route(
            staff_doors.office.clone(),
            routes!(membership::http::staff_end),
        )
        .route(
            staff_doors.office.clone(),
            routes!(membership::http::staff_broker_offices),
        )
        .route(staff_doors.office.clone(), routes!(claim::http::staff_list))
        .route(
            staff_doors.office.clone(),
            routes!(claim::http::staff_one, claim::http::staff_decide),
        )
        .route_within(
            ASKS_OTHERS,
            staff_doors.office.clone(),
            routes!(claim::http::staff_ask),
        )
        .route(
            staff_doors.office.clone(),
            routes!(document::http::staff_list),
        )
        .route(
            staff_doors.office.clone(),
            routes!(document::http::staff_one),
        )
        .route(
            staff_doors.office.clone(),
            routes!(document::http::staff_read_again),
        )
        .route_within(
            TAKES_A_PHOTO,
            staff_doors.office.clone(),
            routes!(document::http::staff_mask),
        )
        .route_within(
            ASKS_OTHERS,
            staff_doors.office,
            routes!(document::http::staff_of_member),
        )
        .route_within(
            ASKS_OTHERS,
            staff_doors.inquiry.clone(),
            routes!(inquiry::staff_list),
        )
        .route_within(
            ASKS_OTHERS,
            staff_doors.inquiry.clone(),
            routes!(inquiry::staff_read),
        )
        .route_within(
            ASKS_OTHERS,
            staff_doors.inquiry,
            routes!(inquiry::staff_done),
        )
        // Our own services.
        .route_within(ASKS_OTHERS, Service(GONGZZANG), routes!(sign_in::options))
        .route_within(ASKS_OTHERS, Service(GONGZZANG), routes!(sign_in::password))
        .route_within(ASKS_OTHERS, Service(GONGZZANG), routes!(account::start))
        .route_within(ASKS_OTHERS, Service(GONGZZANG), routes!(account::finish))
        .route_within(ASKS_OTHERS, Service(GONGZZANG), routes!(account::set))
        .route_within(ASKS_OTHERS, Service(GONGZZANG), routes!(sign_in::start))
        .route_within(ASKS_OTHERS, Service(GONGZZANG), routes!(sign_in::finish))
        .route(Service(GONGZZANG), routes!(access::signed_out))
        .route_within(
            ASKS_OTHERS,
            Service(LISTING),
            routes!(membership::http::for_listing),
        )
        .route(Service(LISTING), routes!(document::http::ownership_opened)))
}

/// What is served and is in no document.
fn beside() -> Api<AppState> {
    let door = Public {
        because: "Zitadel signs what it says, its body with it, and no door reads a body",
    };
    Api::new().route(door, routes!(hosted_sign_in::hear))
}

/// The service, its callers known by `identities`.
///
/// # Errors
/// The contract names no roles for a staff route, or `identities` lack what a door asks.
pub fn router(state: &AppState, identities: Identities) -> anyhow::Result<Router> {
    api(&schema()?)?
        .beside(beside())
        .router(state, identities, Limits::default())
}

/// The member API's `OpenAPI` 3.1 document (`generated/openapi/member.v1.json`).
///
/// # Errors
/// The contract is not JSON, or defines no resource a route names.
pub fn openapi_document() -> anyhow::Result<Value> {
    let contract = schema()?;
    let document = serde_json::to_value(api(&contract)?.openapi(At::Edge))
        .context("the routes' document is not JSON")?;
    contract::document(document, &contract)
}
