//! What each role of an office or a business may do to its listings, route by route: what the database says of it
//! (`member.duties`) and no other.

use std::collections::BTreeSet;

use axum::http::{Method, StatusCode};
use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_listing_api::openapi_document;
use serde_json::{json, Value};
use service_shell::Duty;
use uuid::Uuid;

use crate::stage::{land, land_but, Answer, As, Stage};

/// What each route behind the member's door takes of them where the listing is. Nothing for a report and a photo: they are
/// the member's own.
const TAKES: [(&str, Option<Duty>); 17] = [
    ("createListing", Some(Duty::WriteListings)),
    ("editListing", Some(Duty::WriteListings)),
    ("submitListing", Some(Duty::WriteListings)),
    ("publishListing", Some(Duty::WriteListings)),
    ("withdrawListing", Some(Duty::WriteListings)),
    ("discardListing", Some(Duty::WriteListings)),
    ("closeListing", Some(Duty::WriteListings)),
    ("listingStillOffered", Some(Duty::WriteListings)),
    ("listingsStillOffered", Some(Duty::WriteListings)),
    ("postingRestriction", Some(Duty::WriteListings)),
    ("agreeToCoBrokerage", Some(Duty::Offer)),
    ("proposeListing", Some(Duty::Offer)),
    ("listingsInCharge", Some(Duty::Oversee)),
    ("handOverListings", Some(Duty::Oversee)),
    ("reportListing", None),
    ("uploadListingPhoto", None),
    ("confirmListingPhoto", None),
];

/// An office or a business: one of its people who writes its listings, and the one of the role that is asked about.
struct Theirs {
    organization: Uuid,
    brokerage: bool,
    writer: Uuid,
    who: Uuid,
    /// The office's word of a buyer.
    lead: Uuid,
}

/// `theirs.who` asks `operation` of a listing its writer brought to where it may be asked, or none when the organization
/// has no such step.
async fn asks(stage: &Stage, theirs: &Theirs, operation: &str) -> TestResult<Option<Answer>> {
    let (organization, writer, who) = (theirs.organization, theirs.writer, theirs.who);
    let (me, at) = (As::Member(who), format!("/v1/organizations/{organization}"));
    if matches!(
        (operation, theirs.brokerage),
        ("submitListing" | "withdrawListing", true)
            | ("publishListing" | "listingsStillOffered", false)
    ) {
        return Ok(None);
    }
    let listing = match operation {
        "editListing" | "submitListing" | "publishListing" | "withdrawListing"
        | "discardListing" => stage.draft(writer, organization, &land()).await?,
        _ => stage.shown(writer, organization, &land()).await?,
    };
    let of_it = format!("/v1/listings/{listing}");
    let answer = match operation {
        "createListing" => {
            let uri = format!("/v1/listings?organization_id={organization}");
            stage.post(me, &uri, &land()).await?
        }
        "editListing" => stage.edit(who, listing, &land()).await?,
        "submitListing" => stage.step(who, listing, "submit", None).await?,
        "publishListing" => stage.step(who, listing, "publish", None).await?,
        "withdrawListing" => {
            stage.step(writer, listing, "submit", None).await?.ok()?;
            stage.step(who, listing, "withdraw", None).await?
        }
        "discardListing" => stage.step(who, listing, "discard", None).await?,
        "closeListing" => {
            let sold = json!({ "reason": "sold" });
            stage.step(who, listing, "close", Some(&sold)).await?
        }
        "listingStillOffered" => {
            stage
                .post(me, &format!("{of_it}/still-offered"), &json!({}))
                .await?
        }
        "listingsStillOffered" => {
            stage
                .post(me, &format!("{at}/still-offered"), &json!({}))
                .await?
        }
        "postingRestriction" => stage.get(me, &format!("{at}/posting-restriction")).await?,
        "agreeToCoBrokerage" => {
            let (uri, agreed) = (format!("{of_it}/co-brokerage"), json!({ "agreed": true }));
            stage
                .send(me, Method::PUT, &uri, &[], Some(&agreed))
                .await?
        }
        "proposeListing" => {
            let lead = json!({ "lead_id": theirs.lead });
            stage.post(me, &format!("{of_it}/proposals"), &lead).await?
        }
        "listingsInCharge" => stage.get(me, &format!("{at}/listing-counts")).await?,
        "handOverListings" => {
            let over = json!({ "to": writer, "from": who });
            stage
                .post(me, &format!("{at}/listing-hand-overs"), &over)
                .await?
        }
        _ => return Err(format!("{operation} is not asked here").into()),
    };
    Ok(Some(answer))
}

/// Each role does what the database says it may and is refused the rest, on every route a member writes by. A route that is
/// not in [`TAKES`] fails the test: whoever adds one says what it takes.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn each_role_does_what_the_database_says_it_may() -> TestResult {
    let document = openapi_document()?;
    let paths = document["paths"].as_object().into_iter().flatten();
    let members: BTreeSet<&str> = paths
        .flat_map(|(_, methods)| methods.as_object().into_iter().flatten())
        .filter(|(_, route)| route["security"] == json!([{ "memberToken": [] }]))
        .filter_map(|(_, route)| route["operationId"].as_str())
        .collect();
    assert_eq!(members, TAKES.iter().map(|(route, _)| *route).collect());

    run_in_production_database("listing_duties", |admin| async move {
        let stage = Stage::new(admin).await?;
        let platforms = stage.member().await?;
        let platform = stage.office(&[(platforms, "representative")]).await?;
        stage.takes_requests(platform).await?;
        for (kind, role) in [
            ("brokerage", "representative"),
            ("brokerage", "broker"),
            ("brokerage", "assistant"),
            ("business", "representative"),
        ] {
            let may: Vec<Duty> = sqlx::query_scalar("SELECT member.duties($1, $2)")
                .bind(kind)
                .bind(role)
                .fetch_one(&stage.admin)
                .await?;
            let (writer, who, buyer) =
                (stage.member().await?, stage.member().await?, stage.member().await?);
            let brokerage = kind == "brokerage";
            let organization = if brokerage {
                stage.office(&[(writer, "broker"), (who, role)]).await?
            } else {
                stage.business(&[writer, who]).await?
            };
            let (_, leads) = stage.told_of(buyer, &[organization]).await?;
            let theirs = Theirs { organization, brokerage, writer, who, lead: leads[0] };
            for (operation, duty) in TAKES.iter().filter_map(|(name, duty)| Some((name, (*duty)?))) {
                let Some(answer) = asks(&stage, &theirs, operation).await? else {
                    continue;
                };
                let asked = format!("{kind} {role} {operation}");
                if may.contains(&duty) {
                    answer.ok().map_err(|error| format!("{asked}: {error}"))?;
                    continue;
                }
                let refused = match duty {
                    Duty::Oversee | Duty::ManagePeople => (403, "not_its_representative"),
                    _ if brokerage => (403, "brokers_only"),
                    _ => (409, "not_an_offices"),
                };
                assert_eq!(answer.refused(), refused, "{asked}");
            }
        }
        // What was refused was not done.
        let shared: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT written_as FROM listing.listing_version WHERE action = 'co_broker' ORDER BY 1",
        )
        .fetch_all(&stage.admin)
        .await?;
        assert_eq!(shared, ["broker", "representative"]);
        Ok(())
    })
    .await
}

/// A listing a 중개보조원 wrote is out as its office's, and its 대표 answers for it: nothing anyone outside reads says who
/// wrote it. With no one left who may answer for it, it is out no more.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn what_an_assistant_wrote_is_out_as_the_offices_and_names_them_nowhere() -> TestResult {
    run_in_production_database("listing_assistants", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (head, broker, assistant, stranger) = (
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
        );
        let office = stage
            .office(&[
                (head, "representative"),
                (assistant, "assistant"),
                (broker, "broker"),
            ])
            .await?;
        let listing = stage.shown(assistant, office, &land()).await?;
        let cheaper = land_but(&json!({ "sale_price_krw": 900 }));
        stage.edit(assistant, listing, &cheaper).await?.ok()?;

        let one = format!("/v1/listings/{listing}");
        let answers_for_it = async |reader: Uuid| -> TestResult<Value> {
            let mine = stage
                .get(As::Member(reader), &format!("{one}?view=mine"))
                .await?
                .ok()?;
            Ok(mine["state"]["owner_member_id"].clone())
        };
        let nowhere = async || -> TestResult {
            for who in [As::Guest, As::Member(stranger)] {
                for uri in [
                    one.as_str(),
                    "/v1/listings",
                    "/v1/listings/count",
                    "/v1/listings/complex-counts",
                ] {
                    let answer = stage.get(who, uri).await?;
                    assert_eq!(answer.status, StatusCode::OK, "{who:?} {uri}");
                    let said = answer.body.to_string();
                    for person in [assistant, head, broker] {
                        assert!(!said.contains(&person.to_string()), "{who:?} {uri}: {said}");
                    }
                }
                let shown = stage.get(who, &one).await?.ok()?;
                assert_eq!(shown["organization_id"], json!(office));
            }
            Ok(())
        };
        nowhere().await?;
        assert_eq!(answers_for_it(assistant).await?, json!(head));
        stage.resigns(head, office).await?;
        nowhere().await?;
        assert_eq!(answers_for_it(assistant).await?, json!(broker));

        stage.resigns(broker, office).await?;
        assert!(!stage.sees(As::Guest, listing).await?);
        let mine = stage
            .get(As::Member(assistant), &format!("{one}?view=mine"))
            .await?
            .ok()?;
        assert_eq!(mine["state"]["hidden"], "nobody_acting");
        let another = format!("/v1/listings?organization_id={office}");
        let refused = stage.post(As::Member(assistant), &another, &land()).await?;
        assert_eq!(refused.refused(), (403, "organization_not_open"));
        Ok(())
    })
    .await
}
