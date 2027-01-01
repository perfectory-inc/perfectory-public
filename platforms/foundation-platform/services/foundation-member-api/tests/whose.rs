//! Every address of the member's API that names a thing by its number, read from the API's own document: what one member
//! holds answers another exactly as a number nobody holds does, and stays as it was. So with the conversations the staff
//! ask for: those of the brokerage alone are theirs.

mod shared;

use std::{collections::BTreeMap, sync::Arc};

use axum::http::Method;
use chrono::{SubsecRound as _, TimeDelta, Utc};
use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_member_api::{membership::Role, openapi_document, organization::Kind};
use foundation_shared_kernel::{NotificationId, OrganizationId};
use serde_json::{json, Value};
use shared::{
    claims::{business, person, CLAIMS},
    photo, rows,
    service::{code, member, send, written, Rig, TaxOffice},
    MemoryLedger,
};
use sqlx::PgPool;
use uuid::Uuid;

const BUYER: &str = "합성 손님";
const TALKS: &str = "/v1/me/conversations";

/// The addresses whose value names no one's thing, and why.
const OF_NO_ONE: [(&str, &str); 5] = [
    ("invitedTo", "the code itself is what lets its holder in"),
    ("join", "the code itself is what lets its holder in"),
    (
        "takeInterest",
        "it puts a public thing on the caller's own list",
    ),
    ("dropInterest", "it takes one off the caller's own list"),
    ("myActionConsentTerms", "it is an action's name"),
];

/// What a number that is not the caller's is answered with, in all these addresses.
const NOT_THEIRS: [&str; 7] = [
    "no_such_brokerage",
    "no_such_claim",
    "no_such_conversation",
    "no_such_document",
    "no_such_notification",
    "no_such_request",
    "not_representative",
];

/// An address of the API that names a thing.
struct Operation {
    id: String,
    method: Method,
    path: String,
}

/// The addresses that name a thing, for the callers of `token`.
fn addressed(token: &str) -> TestResult<Vec<Operation>> {
    let document = openapi_document()?;
    let mut found = Vec::new();
    for (path, operations) in document["paths"].as_object().ok_or("no paths")? {
        for (method, operation) in operations.as_object().ok_or("no operations")? {
            let id = operation["operationId"].as_str().unwrap_or_default();
            let theirs = operation["security"].to_string().contains(token);
            if theirs && path.contains('{') && OF_NO_ONE.iter().all(|(of, _)| *of != id) {
                found.push(Operation {
                    id: id.to_owned(),
                    method: method.to_uppercase().parse()?,
                    path: path.clone(),
                });
            }
        }
    }
    Ok(found)
}

/// A body each of them takes, so that nothing but whose it is can refuse it.
fn body(operation: &str) -> Value {
    match operation {
        "replaceClaimPapers" => json!({ "power_of_attorney_id": Uuid::now_v7() }),
        "sendMessage" | "staffSendMessage" => json!({ "text": "합성 남의 글" }),
        "reportMessage" => json!({ "reason": "other" }),
        "readConversation" | "staffReadConversation" => json!({ "number": 1 }),
        "proposeVisit" | "staffProposeVisit" => {
            json!({ "place": "합성 다른 곳", "starts_at": Utc::now() + TimeDelta::days(3) })
        }
        "changeDealRequest" => json!({ "purpose": "own_use", "conditions": {}, "note": null }),
        "agreeToDealBrokerage" => json!({ "notice_version": 1 }),
        "answerDealListing" => json!({ "listing_id": Uuid::now_v7(), "answer": "no" }),
        "setActivityAreas" => json!({ "areas": ["99999"] }),
        "setMemberRole" => json!({ "role": "assistant" }),
        _ => json!({}),
    }
}

/// The numbers of the things the addresses name, by the name of the parameter.
type Numbers = BTreeMap<&'static str, String>;

/// `who` asks `operation` of the things `numbers` name.
async fn asked(
    rig: &Rig,
    who: &str,
    operation: &Operation,
    numbers: &Numbers,
) -> TestResult<(u16, Value)> {
    let mut path = operation.path.clone();
    let of_visit = path.contains("/visits/");
    for (name, number) in numbers {
        let number = if of_visit && *name == "number" {
            &numbers["visit"]
        } else {
            number
        };
        path = path.replace(&format!("{{{name}}}"), number);
    }
    if path.contains('{') {
        return Err(format!("{path}: say here whose this is").into());
    }
    let method = operation.method.clone();
    match operation.id.as_str() {
        "uploadConversationPhoto" | "staffUploadConversationPhoto" => {
            let file = ("image/jpeg", photo(600, 300)?);
            return send(&rig.app, method, &path, who, file).await;
        }
        "searchMyConversation" | "staffSearchConversation" => path.push_str("?q=x"),
        _ => {}
    }
    let write = (method, path.as_str(), Some("1"), Some(Uuid::now_v7()));
    written(rig, who, write, &body(&operation.id)).await
}

/// An office with a representative and a broker, and a buyer who wrote to it, asked for help, claimed a business and
/// uploaded a paper.
struct Held {
    rig: Rig,
    office: OrganizationId,
    buyer: String,
    broker: String,
    numbers: Numbers,
}

impl Held {
    async fn new(store: PgPool) -> TestResult<Self> {
        let rig = Rig::new(store, |state| {
            let office = TaxOffice::of(&[BUYER]);
            state.ledger = Arc::new(MemoryLedger::default());
            state.registry = Some(office.clone());
            state.standing = Some(office);
        })
        .await?;
        let store = &rig.admin;
        let office = open(&rig, "99999-2099-00001", "sub-broker").await?;
        let colleague = member(store, "sub-colleague", "합성 동료").await?;
        rows::place(store, office, colleague, Role::Broker, "roster").await?;
        rows::fee(store, 1, (office, "recipient-a")).await?;
        let terms = json!([rows::third_party("third-party-now", "2001-01-01")]);
        rows::publish(store, &terms).await?;
        let (buyer, buyer_id) = person(&rig, "sub-buyer", BUYER).await?;
        let broker = rig.member("sub-broker")?;
        let mut held = Self {
            numbers: Numbers::from([
                ("organization_id", office.to_string()),
                ("member_id", colleague.to_string()),
            ]),
            office,
            buyer,
            broker,
            rig,
        };
        held.write().await?;
        held.ask().await?;
        let paper = rows::paper(&held.rig.admin, buyer_id, "power_of_attorney", None).await?;
        let told: NotificationId = sqlx::query_scalar(
            "SELECT notification_id FROM member.notification WHERE member_id = $1 AND read_at IS NULL LIMIT 1",
        )
        .bind(buyer_id)
        .fetch_one(&held.rig.admin)
        .await?;
        held.numbers.insert("document_id", paper.to_string());
        held.numbers.insert("notification_id", told.to_string());
        Ok(held)
    }

    /// `who` writes `body` at `path`: the answer, taken.
    async fn done(&self, who: &str, path: &str, body: &Value) -> TestResult<Value> {
        let write = (Method::POST, path, None, Some(Uuid::now_v7()));
        let (status, answer) = written(&self.rig, who, write, body).await?;
        assert!(matches!(status, 200 | 201), "{path}: {status} {answer}");
        Ok(answer)
    }

    /// The buyer writes to the office, which answers; a photo is sent and a visit proposed.
    async fn write(&mut self) -> TestResult {
        let whose = (self.office, "brokerage");
        let listing = rows::out(&self.rig.admin, whose, "public", ("factory", 1)).await?;
        let first = json!({ "listing_id": listing, "text": "합성 물음" });
        let begun = self.done(&self.buyer, TALKS, &first).await?;
        let talk = text(&begun["conversation_id"])?;
        let messages = format!("{TALKS}/{talk}/messages");
        let answer = json!({ "text": "합성 답" });
        self.done(&self.broker, &messages, &answer).await?;
        let (upload, file) = (format!("{TALKS}/{talk}/photos"), photo(600, 300)?);
        let file = ("image/jpeg", file);
        let (_, sent) = send(&self.rig.app, Method::POST, &upload, &self.buyer, file).await?;
        let picture = json!({ "text": "", "photo_ids": [sent["photo_id"]] });
        self.done(&self.buyer, &messages, &picture).await?;
        let starts_at = Utc::now().trunc_subsecs(0) + TimeDelta::days(2);
        let visit = json!({ "place": "합성 만날 곳", "starts_at": starts_at });
        let visits = format!("{TALKS}/{talk}/visits");
        let visit = self.done(&self.buyer, &visits, &visit).await?;
        self.numbers.extend([
            ("conversation_id", talk),
            ("photo_id", text(&sent["photo_id"])?),
            ("number", "1".to_owned()),
            ("visit", visit["number"].to_string()),
        ]);
        Ok(())
    }

    /// The buyer asks for help and claims a business.
    async fn ask(&mut self) -> TestResult {
        let agreed = json!({ "terms_id": "third-party-now", "given": true });
        self.done(&self.buyer, "/v1/me/consents", &agreed).await?;
        let wanted = json!({
            "purpose": "own_use",
            "conditions": { "regions": ["99999"], "categories": ["factory"] },
            "note": "합성 부탁",
            "notice_version": 1,
        });
        let request = self
            .done(&self.buyer, "/v1/me/deal-requests", &wanted)
            .await?;
        let claim = business("9999900001", BUYER);
        let claim = self.done(&self.buyer, CLAIMS, &claim).await?;
        self.numbers.extend([
            ("request_id", text(&request["request"]["request_id"])?),
            ("claim_id", text(&claim["claim_id"])?),
        ]);
        Ok(())
    }

    /// Everything these addresses read, as those whose it is read it now.
    async fn read(&self, operations: &[Operation]) -> TestResult<Vec<Value>> {
        let mut read = Vec::new();
        for path in [CLAIMS, "/v1/me/notifications"] {
            read.push(self.rig.get(&self.buyer, path).await?.1);
        }
        for operation in operations.iter().filter(|one| one.method == Method::GET) {
            let whose = if operation.path.contains("/organizations/") {
                &self.broker
            } else {
                &self.buyer
            };
            let (status, answer) = asked(&self.rig, whose, operation, &self.numbers).await?;
            assert_eq!(status, 200, "{}: {answer}", operation.id);
            read.push(answer);
        }
        Ok(read)
    }
}

/// The office `number`, open, whose representative signs in as `sub`.
async fn open(rig: &Rig, number: &str, sub: &str) -> TestResult<OrganizationId> {
    let store = &rig.admin;
    let load = rows::load(store).await?;
    rows::roster_office(store, load, number, "영업중").await?;
    let office = rows::organization(store, Kind::Brokerage, number).await?;
    let (_, representative) = person(rig, sub, "합성 중개사").await?;
    rows::place(
        store,
        office,
        representative,
        Role::Representative,
        "roster",
    )
    .await?;
    Ok(office)
}

fn text(value: &Value) -> TestResult<String> {
    Ok(value.as_str().ok_or("no text")?.to_owned())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn what_a_member_holds_is_no_ones_to_another_at_every_address() -> TestResult {
    run_in_production_database("member_whose", |admin| async move {
        let held = Held::new(admin).await?;
        let rig = &held.rig;
        // Another office's representative, and one who was a broker of this office until today.
        open(rig, "99999-2099-00002", "sub-rival").await?;
        let (former, former_id) = person(rig, "sub-former", "합성 옛 동료").await?;
        rows::place(&rig.admin, held.office, former_id, Role::Broker, "roster").await?;
        rows::end(&rig.admin, held.office, former_id).await?;

        let operations = addressed("memberToken")?;
        assert!(operations.len() > 30, "{} addresses", operations.len());
        let nobodys: Numbers = held
            .numbers
            .keys()
            .map(|name| match *name {
                "number" | "visit" => (*name, "1".to_owned()),
                _ => (*name, Uuid::now_v7().to_string()),
            })
            .collect();
        let before = held.read(&operations).await?;
        for who in [&rig.member("sub-rival")?, &former] {
            for operation in &operations {
                let answer = asked(rig, who, operation, &held.numbers).await?;
                let (status, refused) = code(&answer);
                assert!(
                    matches!(status, 403 | 404) && NOT_THEIRS.contains(&refused),
                    "{}: {answer:?}",
                    operation.id
                );
                let none = asked(rig, who, operation, &nobodys).await?;
                assert_eq!(code(&none), (status, refused), "{}", operation.id);
            }
            // Nor do their own lists hold any of it.
            for list in [
                TALKS,
                CLAIMS,
                "/v1/me/deal-requests",
                "/v1/me/notifications",
                "/v1/me/memberships",
            ] {
                let (status, listed) = rig.get(who, list).await?;
                assert_eq!(status, 200, "{list}: {listed}");
                let listed = listed.to_string();
                for (name, number) in held.numbers.iter().filter(|(_, number)| number.len() > 30) {
                    assert!(!listed.contains(number), "{list} holds {name}: {listed}");
                }
            }
        }
        assert_eq!(held.read(&operations).await?, before);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn staff_reach_the_brokerages_conversations_alone_and_take_back_their_own_words() -> TestResult
{
    run_in_production_database("staff_whose", |admin| async move {
        let mut held = Held::new(admin).await?;
        let agent = held.rig.staff_as("agent-1", "DealAgent")?;
        let colleague = held.rig.staff_as("agent-2", "DealAgent")?;
        let administrator = held.rig.staff_as("admin-1", "Admin")?;

        // Both agents answer in one of the brokerage's; what one wrote or uploaded is not the other's to undo or send.
        let list = "/v1/staff/conversations";
        let messages = format!("{list}/{}/messages", held.numbers["conversation_id"]);
        let answer = json!({ "text": "합성 안내" });
        let said = held.done(&agent, &messages, &answer).await?;
        let theirs = held.done(&colleague, &messages, &answer).await?;
        let one = format!("{messages}/{}", said["number"]);
        let take_back = || (Method::DELETE, one.as_str(), None, None);
        let refused = written(&held.rig, &colleague, take_back(), &json!({})).await?;
        assert_eq!(code(&refused), (404, "no_such_message"));
        let photos = format!("{list}/{}/photos", held.numbers["conversation_id"]);
        let file = ("image/jpeg", photo(600, 300)?);
        let (status, sent) = send(&held.rig.app, Method::POST, &photos, &agent, file).await?;
        assert_eq!(status, 200, "{sent}");
        let picture = json!({ "text": "", "photo_ids": [sent["photo_id"]] });
        let write = (Method::POST, messages.as_str(), None, Some(Uuid::now_v7()));
        let refused = written(&held.rig, &colleague, write, &picture).await?;
        assert_eq!(code(&refused), (422, "photo_not_ready"));
        held.done(&agent, &messages, &picture).await?;
        let taken = written(&held.rig, &agent, take_back(), &json!({})).await?;
        assert_eq!(taken.0, 204, "{taken:?}");

        // Whoever wrote what the buyer reports leaves the decision to another, and the report waits for them.
        let report = format!(
            "{TALKS}/{}/messages/{}/report",
            held.numbers["conversation_id"], theirs["number"]
        );
        let filed = held
            .done(&held.buyer, &report, &json!({ "reason": "other" }))
            .await?;
        let decide = format!(
            "/v1/staff/conversation-reports/{}/decision",
            text(&filed["report_id"])?
        );
        let verdict = json!({ "decision": "no_problem" });
        let writer = held.rig.staff_as("agent-2", "Operator")?;
        let refused = held.rig.post(&writer, &decide, verdict.clone()).await?;
        assert_eq!(code(&refused), (409, "report_of_own_message"));
        let decided = held.done(&administrator, &decide, &verdict).await?;
        assert_eq!(decided["decision"]["decided_by"], "admin-1");

        // The buyer writes to another office: no staff member reads or answers there.
        held.office = open(&held.rig, "99999-2099-00002", "sub-rival").await?;
        held.broker = held.rig.member("sub-rival")?;
        held.write().await?;
        let talks = |token| -> TestResult<Vec<Operation>> {
            let mut operations = addressed(token)?;
            operations.retain(|one| one.path.contains("{conversation_id}"));
            Ok(operations)
        };
        let (theirs, staffs) = (talks("memberToken")?, talks("staffToken")?);
        assert!(staffs.len() > 10, "{} addresses", staffs.len());
        let before = held.read(&theirs).await?;
        for operation in &staffs {
            let answer = asked(&held.rig, &agent, operation, &held.numbers).await?;
            let none = (404, "no_such_conversation");
            assert_eq!(code(&answer), none, "{}: {answer:?}", operation.id);
            let answer = asked(&held.rig, &administrator, operation, &held.numbers).await?;
            let reads = operation.method == Method::GET;
            let expected = if reads { none } else { (403, "role_missing") };
            assert_eq!(code(&answer), expected, "{}: {answer:?}", operation.id);
        }
        for who in [&agent, &administrator] {
            let (status, listed) = held.rig.get(who, list).await?;
            assert_eq!(status, 200, "{listed}");
            assert!(!listed
                .to_string()
                .contains(&held.numbers["conversation_id"]));
        }
        assert_eq!(held.read(&theirs).await?, before);
        Ok(())
    })
    .await
}
