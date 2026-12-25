//! The migration that gives each version its two words and its new fields, run on a store that holds old ones.

use std::{borrow::Cow, collections::BTreeMap, path::Path};

use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_listing_api::{
    fields::{Contract, Fields},
    listing::store::load,
};
use serde_json::{json, Value};
use sqlx::{migrate::Migrator, types::Json, PgPool};
use uuid::Uuid;

use crate::stage::{OTHER_PNU, PNU};

const THE_MOVE: i64 = 20_270_101_113_000;

/// A listing, its publication and revision, why it is closed, and the version that is out.
type Moved = (Uuid, String, String, Option<String>, Option<i32>);

/// The migrations of this repository up to `last`.
async fn migrations_up_to(last: i64) -> TestResult<Migrator> {
    let mut all =
        Migrator::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations")).await?;
    let kept: Vec<_> = all
        .iter()
        .filter(|migration| migration.version <= last)
        .cloned()
        .collect();
    all.migrations = Cow::Owned(kept);
    Ok(all)
}

/// The versions of one listing as the release before wrote them, each a status, an action and its fields.
async fn old(
    pool: &PgPool,
    versions: &[(&str, Option<&str>)],
    fields: &Value,
    (brokerage, business): (Option<Uuid>, Option<Uuid>),
) -> TestResult<Uuid> {
    let listing = Uuid::now_v7();
    for (version, (status, action)) in (1..).zip(versions) {
        sqlx::query(
            "INSERT INTO listing.listing_version (listing_id, version, status, published_at, updated_at, brokerage_id, \
                 business_id, primary_pnu, place_id, contract, attributes, action, written_as) \
             VALUES ($1, $2, $3, now(), now(), $4, $5, $6, 'p1', 'c', $7, $8, 'system')",
        )
        .bind(listing)
        .bind(version)
        .bind(status)
        .bind(brokerage)
        .bind(business)
        .bind(PNU)
        .bind(fields)
        .bind(action)
        .execute(pool)
        .await?;
    }
    Ok(listing)
}

/// A listing's fields before, with `assets` and `beside` them.
fn was(assets: &Value, beside: &Value) -> Value {
    let mut fields = json!({
        "transaction_method": "direct", "deal_type": "sale", "visibility": "public", "sale_price_krw": 1, "assets": assets,
        "asset_type": "building", "description": null,
    });
    for (name, value) in beside.as_object().into_iter().flatten() {
        fields[name] = value.clone();
    }
    fields
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_old_status_is_two_words_and_is_shown_as_it_was() -> TestResult {
    run_in_disposable_database("listing_moved_states", |pool| async move {
        migrations_up_to(THE_MOVE - 1).await?.run(&pool).await?;
        let land = was(&json!([{ "asset_type": "land", "is_primary": true, "order_number": 0, "pnu": PNU }]), &json!({}));
        let firm = Uuid::now_v7();
        let direct = (None, Some(firm));
        // Its versions, what it is after, why it ended, and which version is out.
        let mut expected = BTreeMap::new();
        for (versions, now, ended, out) in [
            (vec![("draft", Some("create"))], ("unpublished", "draft"), None, None),
            (vec![("published", None)], ("published", "none"), None, Some(1)),
            // One the daily run paused is out again when its office is: that is asked at each read.
            (vec![("published", None), ("paused", None)], ("published", "none"), None, Some(2)),
            (vec![("published", None), ("in_review", Some("edit"))], ("published", "in_review"), None, Some(1)),
            (
                vec![("published", None), ("in_review", Some("edit")), ("rejected", Some("reject")), ("draft", Some("edit"))],
                ("published", "draft"),
                None,
                Some(1),
            ),
            (vec![("published", None), ("closed", Some("close"))], ("closed", "none"), Some("withdrawn"), None),
            (vec![("published", None), ("closed", Some("erase"))], ("closed", "none"), Some("member_left"), None),
            (vec![("draft", None), ("closed", Some("wind_up"))], ("closed", "none"), Some("organization_closed"), None),
            (vec![("draft", None), ("closed", Some("close"))], ("closed", "none"), Some("discarded"), None),
            (vec![("published", None), ("closed", None), ("draft", Some("edit"))], ("closed", "draft"), Some("withdrawn"), None),
        ] {
            let listing = old(&pool, &versions, &land, direct).await?;
            expected.insert(listing, (now.0.to_owned(), now.1.to_owned(), ended.map(str::to_owned), out));
        }
        migrations_up_to(THE_MOVE).await?.run(&pool).await?;
        let moved: Vec<Moved> = sqlx::query_as(
            "SELECT listing_id, publication, revision, closed_reason, published_version FROM listing.listing",
        )
        .fetch_all(&pool)
        .await?;
        let moved: BTreeMap<_, _> = moved.into_iter().map(|(id, out, now, why, version)| (id, (out, now, why, version))).collect();
        assert_eq!(moved, expected);

        // The service, of the schema it is built with, reads each, and its versions make its row again.
        migrations_up_to(i64::MAX).await?.run(&pool).await?;
        let mut reads = pool.acquire().await?;
        for listing in expected.keys() {
            let read = load(&mut reads, *listing).await?.ok_or("not read")?;
            assert_eq!(read.organization_id(), Some(firm));
        }
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn old_fields_are_the_contracts_new_ones() -> TestResult {
    run_in_disposable_database("listing_moved_fields", |pool| async move {
        migrations_up_to(THE_MOVE - 1).await?.run(&pool).await?;
        let line = |kind: &str, pnu: &str, beside: Value| {
            let mut line = json!({ "asset_type": kind, "is_primary": kind != "land", "order_number": 0, "pnu": pnu });
            for (name, value) in beside.as_object().into_iter().flatten() {
                line[name] = value.clone();
            }
            line
        };
        let land = |pnu: &str| line("land", pnu, json!({ "place_id": "p1", "land_options": { "water_available": true } }));
        let building = |pnu: &str| line("building", pnu, json!({ "building_register_key": "7", "facility_type": "warehouse" }));
        let part = json!({ "part": { "unit_name": "203", "area_m2": 84.5 } });
        let here = |place: &str| json!({ "pnu": PNU, "place_id": place });
        let watered = json!({ "pnu": PNU, "place_id": "p1", "water_available": true });
        let whole = json!({ "pnu": PNU, "building_register_key": "7", "facility_type": "warehouse" });
        let mut expected = BTreeMap::new();
        for (assets, beside, scope, parcels, spaces) in [
            (json!([land(PNU)]), json!({ "category": "land", "scope": "all" }), Some("all"), json!([watered]), json!([])),
            // The land was a line of its own: all of it goes. Without one, no one said.
            (json!([building(PNU), land(PNU)]), json!({}), Some("all"), json!([watered]), json!([whole])),
            (json!([building(PNU)]), json!({}), None, json!([here("p1")]), json!([whole])),
            // A building beside the listing's own parcel, whose land is no line.
            (
                json!([building(OTHER_PNU), land(PNU)]),
                json!({}),
                None,
                json!([watered, { "pnu": OTHER_PNU, "place_unresolved_reason": "pending" }]),
                json!([{ "pnu": OTHER_PNU, "building_register_key": "7", "facility_type": "warehouse" }]),
            ),
            (
                json!([line("building", PNU, part)]),
                json!({ "scope": "part", "occupancy_status": "vacant" }),
                Some("part"),
                json!([here("p1")]),
                json!([{ "pnu": PNU, "name": "203", "area_m2": 84.5 }]),
            ),
            (
                json!([line("unit", PNU, json!({ "unit_id": "00000000-0000-8000-8000-000000000711" }))]),
                json!({}),
                Some("part"),
                json!([here("p1")]),
                json!([{ "pnu": PNU, "unit_id": "00000000-0000-8000-8000-000000000711" }]),
            ),
        ] {
            let listing = old(&pool, &[("published", None)], &was(&assets, &beside), (None, None)).await?;
            expected.insert(listing, (scope, parcels, spaces, beside));
        }
        migrations_up_to(THE_MOVE).await?.run(&pool).await?;
        let contract = Contract::load()?;
        let moved: Vec<(Uuid, Json<Fields>)> = sqlx::query_as("SELECT listing_id, body FROM listing.listing").fetch_all(&pool).await?;
        assert_eq!(moved.len(), expected.len());
        for (listing, Json(body)) in moved {
            let (scope, parcels, spaces, beside) = &expected[&listing];
            assert_eq!(contract.violations(&body), [], "{body:?}");
            assert_eq!(body.get("scope").and_then(Value::as_str), *scope, "{body:?}");
            assert_eq!(body["parcels"], *parcels);
            let mut said = body["spaces"].clone();
            for space in said.as_array_mut().into_iter().flatten() {
                let id = space.as_object_mut().and_then(|space| space.remove("space_id"));
                // A reader that checks a UUID's version and variant (zod does) takes it.
                let id: Uuid = serde_json::from_value(id.ok_or("a space without its id")?)?;
                assert_eq!((id.get_version_num(), id.get_variant()), (8, uuid::Variant::RFC4122));
            }
            assert_eq!(said, *spaces);
            assert!(!body.contains_key("description"), "a null is left out");
            if beside["occupancy_status"].is_string() {
                assert_eq!(body["occupancy"], json!({ "kind": "vacant" }));
            }
            // The row says what the filters read of it as the service would write it.
            let filterable: Value = sqlx::query_scalar("SELECT filterable FROM listing.listing WHERE listing_id = $1")
                .bind(listing)
                .fetch_one(&pool)
                .await?;
            assert_eq!(filterable, contract.filterable(&body));
        }
        Ok(())
    })
    .await
}

/// Only a review of ours says the owner was checked.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_mark_no_review_made_is_taken_off() -> TestResult {
    run_in_disposable_database("listing_moved_marks", |pool| async move {
        migrations_up_to(THE_MOVE - 1).await?.run(&pool).await?;
        let checked = was(&json!([]), &json!({ "real_ownership_verified": true }));
        let imported = old(&pool, &[("published", None)], &checked, (None, None)).await?;
        let reviewed = [("draft", None), ("in_review", None), ("published", None)];
        let reviewed = old(&pool, &reviewed, &checked, (None, Some(Uuid::now_v7()))).await?;
        migrations_up_to(THE_MOVE).await?.run(&pool).await?;
        for (listing, version, marked) in [(imported, 2, false), (reviewed, 3, true)] {
            let now: (i32, bool) = sqlx::query_as(
                "SELECT version, body ? 'real_ownership_verified' FROM listing.listing WHERE listing_id = $1",
            )
            .bind(listing)
            .fetch_one(&pool)
            .await?;
            assert_eq!(now, (version, marked));
        }
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_store_that_would_not_read_back_is_not_moved() -> TestResult {
    run_in_disposable_database("listing_not_moved", |pool| async move {
        migrations_up_to(THE_MOVE - 1).await?.run(&pool).await?;
        // Of an office and of a business at once: the new shape has one word for both.
        let both = (Some(Uuid::now_v7()), Some(Uuid::now_v7()));
        old(
            &pool,
            &[("published", None)],
            &was(&json!([]), &json!({})),
            both,
        )
        .await?;
        assert!(migrations_up_to(THE_MOVE).await?.run(&pool).await.is_err());
        let moved: bool = sqlx::query_scalar("SELECT to_regclass('listing.listing') IS NOT NULL")
            .fetch_one(&pool)
            .await?;
        assert!(!moved);
        Ok(())
    })
    .await
}
