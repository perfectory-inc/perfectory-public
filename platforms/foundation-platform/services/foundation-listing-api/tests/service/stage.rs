//! One test's stage: the service's router as its own login, members and organizations written as the member service
//! writes them, and a stand-in for the token issuer and for the services this one asks.

use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};

use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderMap, Method, Request, StatusCode},
    Router,
};
use foundation_disposable_database::{
    issuer::{issuer, role_tokens, token},
    login, TestResult,
};
use foundation_identity_token::IdentityTokenVerifier;
use foundation_listing_api::{
    fields::{schema, Contract},
    list::filter::Properties,
    members::{MemberService, StoredMembers},
    place::Places,
    router, AppState, Kept,
};
use foundation_shared_kernel::industry_codes::industry_codes;
use serde_json::{json, Value};
use service_shell::{Identities, RoleToken};
use sqlx::PgPool;
use tower::ServiceExt as _;
use uuid::Uuid;
use wiremock::{
    matchers::{header as with_header, method, path, path_regex, query_param},
    Mock, MockServer, ResponseTemplate,
};

/// The login production gives the listing service.
pub const LISTING: &str = "foundation_listing";
/// The erasure run's.
pub const ERASER: &str = "foundation_listing_eraser";
/// The daily standing run's.
pub const HOLDER: &str = "foundation_listing_holder";

const MEMBERS: &str = "synthetic-members";
const STAFF: &str = "synthetic-staff";
/// The token AWS gives this service's role, by which the member service knows it.
const ROLE_TOKEN: &str = "synthetic-role-token";
/// The one reviewer.
pub const REVIEWER: &str = "staff-1";
/// The brokerage's agent.
pub const AGENT: &str = "agent-1";

/// The parcel every synthetic listing is at, and another.
pub const PNU: &str = "9999910100100010000";
pub const OTHER_PNU: &str = "9999910100100020000";

const TERMS: &str = "third-party-now";

/// Who asks.
#[derive(Clone, Copy, Debug)]
pub enum As {
    Guest,
    Member(Uuid),
    /// Staff who may review.
    Reviewer,
    /// Staff who sell for the platform's brokerage.
    Agent,
}

/// What was answered.
#[derive(Debug)]
pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub bytes: Vec<u8>,
    pub body: Value,
}

impl Answer {
    /// The status and the refusal's code.
    pub fn refused(&self) -> (u16, &str) {
        (
            self.status.as_u16(),
            self.body["code"].as_str().unwrap_or_default(),
        )
    }

    /// The body, of an answer that is no refusal.
    pub fn ok(self) -> TestResult<Value> {
        if self.status.is_success() {
            Ok(self.body)
        } else {
            Err(format!("{}: {}", self.status, self.body).into())
        }
    }

    /// The listings of a page, in its order.
    pub fn listed(&self) -> Vec<Uuid> {
        let items = self.body["items"].as_array().into_iter().flatten();
        items
            .filter_map(|item| item["listing"]["listing_id"].as_str()?.parse().ok())
            .collect()
    }
}

pub struct Stage {
    /// The administrator's: what another service would have written, and the test's own reading.
    pub admin: PgPool,
    /// The service's own login.
    pub pool: PgPool,
    pub app: Router,
    /// The member service, the data API and the served documents.
    pub others: MockServer,
    state: AppState,
    identities: Identities,
    issuer: MockServer,
    /// The roster load every office is on.
    roster: i64,
    numbers: AtomicU32,
}

impl Stage {
    pub async fn new(admin: PgPool) -> TestResult<Self> {
        let pool = login(&admin, LISTING).await?;
        let (issuer, others) = (issuer().await, MockServer::start().await);
        let roster = roster_load(&admin).await?;
        let service = AppState {
            pool: pool.clone(),
            contract: Arc::new(Contract::load()?),
            industries: Arc::new(industry_codes()?),
            properties: Arc::new(Properties::declared(&schema()?)?),
            members: Arc::new(MemberService::new(
                &others.uri(),
                RoleToken::new(role_tokens(&others, ROLE_TOKEN, 300).await, "member-api"),
                "synthetic-secret-of-the-listing-service".to_owned(),
            )?),
            places: Some(Arc::new(Places::new(&others.uri(), Some(&others.uri()))?)),
            photos: None,
            kept: Kept::new("the release under test"),
        };
        let identities = identities(&issuer.uri(), &pool)?;
        let stage = Self {
            admin,
            pool,
            app: router(&service, identities.clone())?,
            others,
            state: service,
            identities,
            issuer,
            roster,
            numbers: AtomicU32::new(1),
        };
        // Its title deed is opened, one owner's, unless a test says otherwise.
        stage
            .papers(
                &json!({ "title_deed": true, "unpainted": false, "owners": 1,
                         "powers_of_attorney": [], "seal_certificates": [] }),
                5,
            )
            .await;
        Ok(stage)
    }

    /// What the member service says staff opened of any listing, at wiremock's `priority` (1 before 5).
    pub async fn papers(&self, said: &Value, priority: u8) {
        Mock::given(method("GET"))
            .and(path_regex("^/v1/listings/[0-9a-f-]{36}/ownership/opened$"))
            .and(with_header(
                "authorization",
                format!("Bearer {ROLE_TOKEN}").as_str(),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(said))
            .with_priority(priority)
            .mount(&self.others)
            .await;
    }

    /// The data API's answer that `pnu` is `place`'s number.
    pub async fn placed(&self, pnu: &str, place: &str) {
        Mock::given(method("GET"))
            .and(path("/v1/places:lookup"))
            .and(query_param("pnu", pnu))
            .respond_with(
                ResponseTemplate::new(303)
                    .insert_header("location", format!("/v1/places/{place}").as_str()),
            )
            .mount(&self.others)
            .await;
    }

    /// A member who signed up and may act.
    pub async fn member(&self) -> TestResult<Uuid> {
        let member = self.unverified().await?;
        self.verifies(member).await?;
        Ok(member)
    }

    /// `member` verified who they are.
    pub async fn verifies(&self, member: Uuid) -> TestResult {
        sqlx::query(
            "INSERT INTO member.identity_verification (member_id, ci_hmac, verified_at) \
             VALUES ($1, sha256(uuid_send($1)), now())",
        )
        .bind(member)
        .execute(&self.admin)
        .await?;
        Ok(())
    }

    /// A member brought from the old service, who has yet to verify who they are.
    pub async fn unverified(&self) -> TestResult<Uuid> {
        let member = Uuid::now_v7();
        for sql in [
            "INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $1::text)",
            "INSERT INTO member.member_version (member_id, version, kind) VALUES ($1, 1, 'person')",
        ] {
            sqlx::query(sql).bind(member).execute(&self.admin).await?;
        }
        Ok(member)
    }

    /// `member` left so many days ago, or with `None` came back.
    pub async fn leaves(&self, member: Uuid, days_ago: Option<i32>) -> TestResult {
        sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind, left_at) \
             SELECT member_id, max(version) + 1, 'person', now() - make_interval(days => $2) \
               FROM member.member_version WHERE member_id = $1 GROUP BY member_id",
        )
        .bind(member)
        .bind(days_ago)
        .execute(&self.admin)
        .await?;
        Ok(())
    }

    /// Staff's next decision on `member`: suspended for a week, or not any more.
    pub async fn suspend(&self, member: Uuid, suspended: bool) -> TestResult {
        sqlx::query(
            "INSERT INTO member.member_suspension (member_id, version, suspended, suspended_until, rule, staff_subject, reason) \
             SELECT $1, coalesce(max(version), 0) + 1, $2, CASE WHEN $2 THEN now() + interval '7 days' END, \
                    CASE WHEN $2 THEN 'other' END, 'staff-sub', 'a test' \
               FROM member.member_suspension WHERE member_id = $1",
        )
        .bind(member)
        .bind(suspended)
        .execute(&self.admin)
        .await?;
        Ok(())
    }

    /// An office on the roster, open, its people `held` in their roles.
    pub async fn office(&self, held: &[(Uuid, &str)]) -> TestResult<Uuid> {
        let number = format!(
            "99999-2099-{:05}",
            self.numbers.fetch_add(1, Ordering::Relaxed)
        );
        let office = self
            .organization("brokerage", Some("99999"), &number, held)
            .await?;
        sqlx::query(
            "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, \
                 office_name, status_code, status_name, loaded_by_load_id) \
             VALUES ('99999', $1, replace($1, '-', ''), '합성 중개사무소', '1', '영업중', $2)",
        )
        .bind(&number)
        .bind(self.roster)
        .execute(&self.admin)
        .await?;
        roster_read_again(&self.admin).await?;
        Ok(office)
    }

    /// A business the tax office says is open, `held` by its representatives.
    pub async fn business(&self, held: &[Uuid]) -> TestResult<Uuid> {
        let number = format!("99999{:05}", self.numbers.fetch_add(1, Ordering::Relaxed));
        let held: Vec<(Uuid, &str)> = held
            .iter()
            .map(|member| (*member, "representative"))
            .collect();
        let business = self.organization("business", None, &number, &held).await?;
        self.stands(business, "open").await?;
        Ok(business)
    }

    async fn organization(
        &self,
        kind: &str,
        district: Option<&str>,
        number: &str,
        held: &[(Uuid, &str)],
    ) -> TestResult<Uuid> {
        let organization = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO member.organization (organization_id, kind, sigungu_code, registration_number) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(organization)
        .bind(kind)
        .bind(district)
        .bind(district.map(|_| number))
        .execute(&self.admin)
        .await?;
        if district.is_none() {
            sqlx::query("INSERT INTO member.workplace (registration_number, organization_id) VALUES ($1, $2)")
                .bind(number)
                .bind(organization)
                .execute(&self.admin)
                .await?;
        }
        for (member, role) in held {
            self.joins(*member, organization, role).await?;
        }
        Ok(organization)
    }

    pub async fn joins(&self, member: Uuid, organization: Uuid, role: &str) -> TestResult {
        sqlx::query(
            "INSERT INTO member.membership_version (organization_id, member_id, version, role, active, verified_through) \
             VALUES ($1, $2, 1, $3, true, 'staff')",
        )
        .bind(organization)
        .bind(member)
        .bind(role)
        .execute(&self.admin)
        .await?;
        Ok(())
    }

    /// `member` resigns from `organization`.
    pub async fn resigns(&self, member: Uuid, organization: Uuid) -> TestResult {
        sqlx::query(
            "INSERT INTO member.membership_version \
                 (organization_id, member_id, version, role, active, ended_reason, verified_through) \
             SELECT organization_id, member_id, version + 1, role, false, 'resigned', verified_through \
               FROM member.membership WHERE organization_id = $1 AND member_id = $2",
        )
        .bind(organization)
        .bind(member)
        .execute(&self.admin)
        .await?;
        Ok(())
    }

    /// The tax office or the roster says from now on that `organization` is `open`, `paused` or `closed`.
    pub async fn stands(&self, organization: Uuid, standing: &str) -> TestResult {
        sqlx::query(
            "INSERT INTO member.workplace_standing (registration_number, standing, checked_at) \
             SELECT registration_number, $2, clock_timestamp() FROM member.workplace WHERE organization_id = $1",
        )
        .bind(organization)
        .bind(standing)
        .execute(&self.admin)
        .await?;
        // The roster keeps what it said: its next load retires the row and adds another.
        let load = roster_load(&self.admin).await?;
        sqlx::query(
            "UPDATE member.real_estate_broker_office f SET retired_by_load_id = $2 \
               FROM member.organization o WHERE o.organization_id = $1 AND o.sigungu_code = f.sigungu_code \
                AND o.registration_number = f.registration_no AND f.retired_by_load_id IS NULL",
        )
        .bind(organization)
        .bind(load)
        .execute(&self.admin)
        .await?;
        sqlx::query(
            "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, \
                 office_name, status_code, status_name, loaded_by_load_id) \
             SELECT sigungu_code, registration_no, registration_key, office_name, status_code, \
                    CASE $2 WHEN 'open' THEN '영업중' WHEN 'closed' THEN '폐업' ELSE '휴업' END, $1 \
               FROM member.real_estate_broker_office WHERE retired_by_load_id = $1",
        )
        .bind(load)
        .bind(standing)
        .execute(&self.admin)
        .await?;
        Ok(roster_read_again(&self.admin).await?)
    }

    /// One request, with `headers` beside the caller's token.
    pub async fn send(
        &self,
        who: As,
        method: Method,
        uri: &str,
        headers: &[(header::HeaderName, &str)],
        body: Option<&Value>,
    ) -> TestResult<Answer> {
        let app = self.app.clone();
        self.send_to(app, who, method, uri, headers, body).await
    }

    async fn send_to(
        &self,
        app: Router,
        who: As,
        method: Method,
        uri: &str,
        headers: &[(header::HeaderName, &str)],
        body: Option<&Value>,
    ) -> TestResult<Answer> {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json");
        let issuer = self.issuer.uri();
        let token = match who {
            As::Guest => None,
            As::Member(member) => Some(token(&issuer, MEMBERS, &member.to_string(), &[])?),
            As::Reviewer => Some(token(&issuer, STAFF, REVIEWER, &["Operator"])?),
            As::Agent => Some(token(&issuer, STAFF, AGENT, &["DealAgent"])?),
        };
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        for (name, value) in headers {
            request = request.header(name, *value);
        }
        let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
        let response = app.oneshot(request.body(body)?).await?;
        let (parts, body) = response.into_parts();
        let bytes = to_bytes(body, 1 << 20).await?.to_vec();
        Ok(Answer {
            status: parts.status,
            headers: parts.headers,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            bytes,
        })
    }

    /// What `who` is answered at `uri`. Of the listings that are out it must be what a service that answered nothing yet
    /// says: an answer kept is never an old one.
    pub async fn get(&self, who: As, uri: &str) -> TestResult<Answer> {
        // A listing's land is read behind the answers, and may come between the two.
        for _ in 0..5 {
            let answer = self.send(who, Method::GET, uri, &[], None).await?;
            if matches!(who, As::Reviewer | As::Agent) || !uri.starts_with("/v1/listings") {
                return Ok(answer);
            }
            let state = AppState {
                kept: Kept::new("one just started"),
                ..self.state.clone()
            };
            let anew = router(&state, self.identities.clone())?;
            let anew = self.send_to(anew, who, Method::GET, uri, &[], None).await?;
            if (answer.status, &answer.bytes) == (anew.status, &anew.bytes) {
                return Ok(answer);
            }
        }
        Err(format!("{who:?} {uri}: an old answer").into())
    }

    pub async fn post(&self, who: As, uri: &str, body: &Value) -> TestResult<Answer> {
        self.send(who, Method::POST, uri, &[], Some(body)).await
    }

    /// Whether `who` sees `listing` as the public's.
    pub async fn sees(&self, who: As, listing: Uuid) -> TestResult<bool> {
        let answer = self.get(who, &format!("/v1/listings/{listing}")).await?;
        Ok(answer.status == StatusCode::OK)
    }

    /// `member` uploaded the photos `fields` names, as the confirm writes it.
    pub async fn puts_up(&self, member: Uuid, fields: &Value) -> TestResult {
        sqlx::query(
            "INSERT INTO listing.photo_upload (upload_id, member_id, photo) \
             SELECT gen_random_uuid(), $1, photo FROM jsonb_array_elements_text(coalesce($2::jsonb, '[]')) AS photo",
        )
        .bind(member)
        .bind(fields.get("photos"))
        .execute(&self.admin)
        .await?;
        Ok(())
    }

    /// A new draft of `member`'s for `organization`, its photos their uploads.
    pub async fn draft(
        &self,
        member: Uuid,
        organization: Uuid,
        fields: &Value,
    ) -> TestResult<Uuid> {
        self.puts_up(member, fields).await?;
        let made = self
            .post(
                As::Member(member),
                &format!("/v1/listings?organization_id={organization}"),
                fields,
            )
            .await?
            .ok()?;
        Ok(made["listing"]["listing_id"]
            .as_str()
            .ok_or("no listing_id")?
            .parse()?)
    }

    /// The newest version of `listing`.
    pub async fn version(&self, listing: Uuid) -> TestResult<i32> {
        Ok(
            sqlx::query_scalar("SELECT version FROM listing.listing WHERE listing_id = $1")
                .bind(listing)
                .fetch_one(&self.admin)
                .await?,
        )
    }

    /// `member` takes a step (`submit`, `publish`, `close` …) of `listing` from its newest version.
    pub async fn step(
        &self,
        member: Uuid,
        listing: Uuid,
        step: &str,
        body: Option<&Value>,
    ) -> TestResult<Answer> {
        let tag = format!("\"{}\"", self.version(listing).await?);
        self.send(
            As::Member(member),
            Method::POST,
            &format!("/v1/listings/{listing}/{step}"),
            &[(header::IF_MATCH, &tag)],
            body,
        )
        .await
    }

    /// `member` edits `listing` from its newest version.
    pub async fn edit(&self, member: Uuid, listing: Uuid, fields: &Value) -> TestResult<Answer> {
        let tag = format!("\"{}\"", self.version(listing).await?);
        self.send(
            As::Member(member),
            Method::PUT,
            &format!("/v1/listings/{listing}"),
            &[(header::IF_MATCH, &tag)],
            Some(fields),
        )
        .await
    }

    /// The reviewer reads the case of `listing` and decides on it.
    pub async fn decide(
        &self,
        listing: Uuid,
        decision: &Value,
        note: Option<&str>,
    ) -> TestResult<Answer> {
        let uri = format!("/v1/staff/cases/listing/{listing}");
        let case = self.get(As::Reviewer, &uri).await?.ok()?;
        let said =
            json!({ "fingerprint": case["fingerprint"], "decision": decision, "note": note });
        self.post(As::Reviewer, &uri, &said).await
    }

    /// A listing of `member`'s office or business, out.
    pub async fn shown(
        &self,
        member: Uuid,
        organization: Uuid,
        fields: &Value,
    ) -> TestResult<Uuid> {
        let listing = self.draft(member, organization, fields).await?;
        let kind: String =
            sqlx::query_scalar("SELECT kind FROM member.organization WHERE organization_id = $1")
                .bind(organization)
                .fetch_one(&self.admin)
                .await?;
        if kind == "brokerage" {
            self.step(member, listing, "publish", None).await?.ok()?;
        } else {
            self.step(member, listing, "submit", None).await?.ok()?;
            self.decide(listing, &approve(), None).await?.ok()?;
        }
        Ok(listing)
    }

    /// `office` takes the members' requests from now on, and the terms in force name it.
    pub async fn takes_requests(&self, office: Uuid) -> TestResult {
        let terms = json!({ "terms_id": TERMS, "kind": "third_party", "title": "합성 제3자 제공", "effective_from": "2001-01-01",
            "major": true, "body": "합성 전문", "refusal_right": "", "refusal_consequence": "",
            "recipients": [{ "recipient_id": "recipient-a", "name": "", "purpose": "", "items": ["이름"], "retention": "" }] });
        let draft = Uuid::now_v7();
        for sql in [
            "INSERT INTO member.consent_terms_draft (draft_id, revision, terms_id, kind, effective_from, body, written_by) \
             VALUES ($1, 1, $2->>'terms_id', $2->>'kind', ($2->>'effective_from')::date, $2, 'synthetic-writer')",
            "INSERT INTO member.consent_terms_decision (draft_id, revision, decision, decided_by) \
             SELECT $1, 1, 'approved', 'synthetic-approver' WHERE $2::jsonb IS NOT NULL",
            "INSERT INTO member.consent_terms (terms_id, kind, effective_from, body) \
             SELECT $2->>'terms_id', $2->>'kind', ($2->>'effective_from')::date, $2 WHERE $1::uuid IS NOT NULL",
        ] {
            sqlx::query(sql).bind(draft).bind(&terms).execute(&self.admin).await?;
        }
        sqlx::query(
            "INSERT INTO member.deal_notice (version, organization_id, recipient_id, fee_percent) VALUES (1, $1, 'recipient-a', 0.5)",
        )
        .bind(office)
        .execute(&self.admin)
        .await?;
        Ok(())
    }

    /// `member`'s request to have `listing` sold, as the member service writes it once they agreed to the terms.
    pub async fn asks_to_sell(&self, member: Uuid, listing: Uuid) -> TestResult<Uuid> {
        self.asks(member, "plain", Some(listing)).await
    }

    /// `member`'s request to find them a place, of which the agent told `offices`: the lead of each.
    pub async fn told_of(&self, member: Uuid, offices: &[Uuid]) -> TestResult<(Uuid, Vec<Uuid>)> {
        let request = self.asks(member, "own_use", None).await?;
        let mut leads = Vec::new();
        for office in offices {
            let lead = Uuid::now_v7();
            sqlx::query("INSERT INTO member.deal_lead (lead_id, request_id, organization_id) VALUES ($1, $2, $3)")
                .bind(lead)
                .bind(request)
                .bind(office)
                .execute(&self.admin)
                .await?;
            leads.push(lead);
        }
        Ok((request, leads))
    }

    async fn asks(&self, member: Uuid, purpose: &str, listing: Option<Uuid>) -> TestResult<Uuid> {
        sqlx::query("INSERT INTO member.consent (consent_id, member_id, terms_id, given) VALUES ($1, $2, $3, true)")
            .bind(Uuid::now_v7())
            .bind(member)
            .bind(TERMS)
            .execute(&self.admin)
            .await?;
        let request = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO member.deal_request (request_id, member_id, version, purpose, conditions, status, notice_version, \
                 terms_id, listing_id) \
             VALUES ($1, $2, 1, $5, '{}', 'received', 1, $3, $4)",
        )
        .bind(request)
        .bind(member)
        .bind(TERMS)
        .bind(listing)
        .bind(purpose)
        .execute(&self.admin)
        .await?;
        Ok(request)
    }

    /// The agent writes down the contract of `request` for `listing`, from its newest version.
    pub async fn entrust(
        &self,
        listing: Uuid,
        request: Uuid,
        runs: (&str, &str),
    ) -> TestResult<Answer> {
        let version = self.version(listing).await?;
        self.entrust_from((listing, version), request, runs).await
    }

    /// [`Self::entrust`] from the version the agent had read.
    pub async fn entrust_from(
        &self,
        (listing, version): (Uuid, i32),
        request: Uuid,
        (starts_on, ends_on): (&str, &str),
    ) -> TestResult<Answer> {
        let contract = json!({ "request_id": request, "contract_starts_on": starts_on, "contract_ends_on": ends_on });
        self.send(
            As::Agent,
            Method::POST,
            &format!("/v1/staff/listings/{listing}/entrust"),
            &[(header::IF_MATCH, &format!("\"{version}\""))],
            Some(&contract),
        )
        .await
    }

    /// The agent gives `listing` back, from its newest version.
    pub async fn release(&self, listing: Uuid) -> TestResult<Answer> {
        let tag = format!("\"{}\"", self.version(listing).await?);
        self.send(
            As::Agent,
            Method::POST,
            &format!("/v1/staff/listings/{listing}/release"),
            &[(header::IF_MATCH, &tag)],
            None,
        )
        .await
    }

    /// The last day of the contract `listing` is under was yesterday.
    pub async fn contract_ends(&self, listing: Uuid) -> TestResult {
        sqlx::query(
            "WITH ended AS (UPDATE listing.entrustment SET ends_on = listing.today() - 1 WHERE listing_id = $1 RETURNING ends_on) \
             UPDATE listing.listing SET contract_ends_on = ended.ends_on FROM ended WHERE listing_id = $1",
        )
        .bind(listing)
        .execute(&self.admin)
        .await?;
        Ok(())
    }

    /// `reporter`'s report of `listing`.
    pub async fn report(&self, reporter: Uuid, listing: Uuid, reason: &str) -> TestResult<Uuid> {
        let filed = self
            .post(
                As::Member(reporter),
                &format!("/v1/listings/{listing}/reports"),
                &json!({ "reason": reason }),
            )
            .await?
            .ok()?;
        Ok(filed["report_id"].as_str().ok_or("no report_id")?.parse()?)
    }

    /// Where `listing` stands: what is out, what is being changed, why it ended.
    pub async fn state(&self, listing: Uuid) -> TestResult<(String, String, Option<String>)> {
        Ok(sqlx::query_as(
            "SELECT publication, revision, closed_reason FROM listing.listing WHERE listing_id = $1",
        )
        .bind(listing)
        .fetch_one(&self.admin)
        .await?)
    }

    /// The audit log, whose rows never leave, holds none of `words`.
    pub async fn keeps_no_word(&self, words: &[&str]) -> TestResult {
        let log: String = sqlx::query_scalar("SELECT string_agg(e::text, '') FROM audit.event e")
            .fetch_one(&self.admin)
            .await?;
        for word in words {
            assert!(!log.contains(word), "{word}");
        }
        Ok(())
    }

    /// The actions of the audit log that are no reading, the first first.
    pub async fn audited(&self) -> TestResult<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT action FROM audit.event WHERE operation <> 'access' ORDER BY event_id",
        )
        .fetch_all(&self.admin)
        .await?)
    }
}

/// A load of the broker roster's next file.
async fn roster_load(admin: &PgPool) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "INSERT INTO member.real_estate_broker_lookup_load (office_snapshot_id, member_snapshot_id, \
             office_watermark, member_watermark, changed_offices, inserted_rows, retired_rows, completes_load, \
             office_file) \
         SELECT 1, 1, day, day, 1, 1, 0, true, day \
           FROM (SELECT to_char(timestamp '2099-01-01' + count(*) * interval '1 day', 'YYYY-MM-DD HH24:MI:SS') AS day \
                   FROM member.real_estate_broker_lookup_load) next \
         RETURNING id",
    )
    .fetch_one(admin)
    .await
}

/// Reads the newest file again, whole: what a load says of each office once its rows are written.
async fn roster_read_again(admin: &PgPool) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.real_estate_broker_lookup_load (office_snapshot_id, member_snapshot_id, office_watermark, \
             member_watermark, changed_offices, inserted_rows, retired_rows, completes_load, office_file) \
         SELECT office_snapshot_id, member_snapshot_id, office_watermark, member_watermark, 0, 0, 0, true, office_file \
           FROM member.real_estate_broker_lookup_load ORDER BY id DESC LIMIT 1",
    )
    .execute(admin)
    .await?;
    Ok(())
}

/// Who calls, by the stand-in issuer.
fn identities(issuer: &str, pool: &PgPool) -> TestResult<Identities> {
    let verifier = |audience: &str| {
        IdentityTokenVerifier::new(
            issuer,
            audience,
            std::time::Duration::from_secs(2),
            std::time::Duration::from_secs(5),
        )
        .map_err(|error| error.to_string())
    };
    Ok(Identities {
        member_tokens: Some(Arc::new(verifier(MEMBERS)?)),
        staff_tokens: Some(Arc::new(verifier(STAFF)?)),
        members: Some(Arc::new(StoredMembers(pool.clone()))),
        looks: Some(Arc::new(foundation_listing_api::audit::looks(pool.clone()))),
        answers: Some(service_shell::Answers {
            store: pool.clone(),
            seal: None,
        }),
        ..Identities::default()
    })
}

/// A reviewer's word that lets a listing out: the title deed's one owner is who lists.
pub fn approve() -> Value {
    json!({ "action": "approve", "owners": ["self"] })
}

/// A listing of one piece of land, for sale.
pub fn land() -> Value {
    json!({
        "category": "land",
        "transaction_method": "direct",
        "deal_type": "sale",
        "visibility": "public",
        "scope": "all",
        "sale_price_krw": 1_000_000_000,
        "parcels": [{ "pnu": PNU }],
        "spaces": [],
    })
}

/// [`land`] with `changed` said instead.
pub fn land_but(changed: &Value) -> Value {
    let mut fields = land();
    for (name, value) in changed.as_object().into_iter().flatten() {
        fields[name] = value.clone();
    }
    fields
}
