//! What the audit importer refuses, that it writes a row once, and that a service's role adds its own events alone.

use std::path::Path;

use serde_json::{json, Value};

use super::{append, check, vocabulary, EventsFile, SOURCES};

// Read at run time from the package directory cargo runs tests in: no compile-time read.
const CONTRACT: &str = "../../config/audit-events.contract.json";

fn event(source: &str, action: &str) -> Value {
    json!({
        "source": source, "source_event_id": format!("{source}:1"),
        "occurred_at": "2026-12-08T00:00:00Z", "action": action, "actor_kind": "unlinked",
        "actor_external": "aws-sso:99999999-9999", "object_type": "aws_resource",
        "object_id": "synthetic", "after": null, "applied_via_kind": "api",
        "applied_via_ref": "synthetic", "result": "succeeded", "error": null,
        "pull_request": 99999
    })
}

fn file(events: &[Value], cursors: Value) -> anyhow::Result<EventsFile> {
    Ok(serde_json::from_value(
        json!({"events": events, "cursors": cursors}),
    )?)
}

// A file's sources are the importer's own (SSOT 31): the contract's writers name them, so a source added to the
// file and not to the contract (or written by another role) fails here, not at the database's refusal.
#[test]
fn every_file_source_is_one_the_contract_lets_the_importer_write() -> anyhow::Result<()> {
    let contract: Value = serde_json::from_str(&std::fs::read_to_string(CONTRACT)?)?;
    let importer: Vec<&str> = contract["writers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|writer| writer["writer_role"] == "foundation_audit_importer")
        .filter_map(|writer| writer["source"].as_str())
        .collect();
    for source in SOURCES {
        assert!(
            importer.contains(&source),
            "{source} is no importer source of the contract"
        );
    }
    Ok(())
}

#[test]
fn a_word_the_contract_does_not_list_is_refused() -> anyhow::Result<()> {
    let contract = vocabulary(Path::new(CONTRACT))?;
    check(
        &file(&[event("aws", "aws.change")], json!({"aws": "x"}))?,
        &contract,
    )?;
    for (source, action) in [("dawneer", "aws.change"), ("aws", "aws.unlisted")] {
        let refused = check(&file(&[event(source, action)], json!({}))?, &contract);
        assert!(refused.is_err(), "{source} {action}");
    }
    for (field, value) in [
        ("actor_kind", "robot"),
        ("result", "maybe"),
        ("applied_via_kind", "email"),
    ] {
        let mut unlisted = event("aws", "aws.change");
        unlisted[field] = json!(value);
        assert!(
            check(&file(&[unlisted], json!({}))?, &contract).is_err(),
            "{field} {value}"
        );
    }
    assert!(check(&file(&[], json!({"host_command": "x"}))?, &contract).is_err());
    Ok(())
}

#[test]
fn a_field_the_importer_does_not_know_is_refused() {
    let mut unknown = event("aws", "aws.change");
    unknown["unknown"] = json!(1);
    assert!(file(&[unknown], json!({})).is_err());
}

/// More than one batch of a source, read twice: each row once, and the cursor with the last of them.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_file_read_twice_is_in_the_record_once() -> foundation_disposable_database::TestResult {
    foundation_disposable_database::run_in_production_database("audit_import", |admin| async move {
        let pool = foundation_disposable_database::login(&admin, "foundation_audit_importer").await?;
        let mut conn = pool.acquire().await?;
        let changes: Vec<Value> = (0..101)
            .map(|number| {
                let mut change = event("aws", "aws.change");
                change["source_event_id"] = json!(format!("cloudtrail:{number}"));
                change
            })
            .collect();
        let given = file(&changes, json!({"aws": "2026-12-08T00:00:00Z", "github": "2026-12-08T00:00:00Z"}))?;
        assert_eq!(append(&mut conn, &given).await?, 101);
        assert_eq!(append(&mut conn, &given).await?, 0);
        let kept: (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM audit.event WHERE source = 'aws'),
                    (SELECT count(DISTINCT source) FROM audit.import_cursor WHERE cursor = '2026-12-08T00:00:00Z')",
        )
        .fetch_one(&admin)
        .await?;
        assert_eq!(kept, (101, 2));
        Ok(())
    })
    .await
}

/// What the services' release before this one wrote reaches the log once, without what a person wrote in it, and its own
/// row is only ever marked chained.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_service_s_audit_event_is_chained_once_and_its_row_only_marked(
) -> foundation_disposable_database::TestResult {
    foundation_disposable_database::run_in_production_database("service_audit_chain", |admin| async move {
        let listing = foundation_disposable_database::login(&admin, "foundation_listing").await?;
        let importer = foundation_disposable_database::login(&admin, "foundation_audit_importer").await?;
        let write = |source: &'static str| {
            let listing = listing.clone();
            async move {
                let id = uuid::Uuid::now_v7();
                sqlx::query(
                    "SELECT listing.audit($1, now(), $2, $1::text, 'listing.create', 'create', 'unlinked', NULL, \
                     'synthetic-sub', NULL, true, NULL, 'listing', 'synthetic-listing', NULL, \
                     '{\"version\": 1, \"note\": \"합성 글\"}', E'합성\\n글', NULL, NULL, 'succeeded', NULL, NULL)",
                )
                .bind(id)
                .bind(source)
                .execute(&listing)
                .await
            }
        };
        write("listing").await?;
        write("listing").await?;
        // A source the role is not a writer of is refused at the door.
        assert!(write("erasure").await.is_err());

        let mut conn = importer.acquire().await?;
        assert_eq!(super::chain_service_events(&mut conn).await?, 2);
        assert_eq!(super::chain_service_events(&mut conn).await?, 0);
        let chained: i64 =
            sqlx::query_scalar(
                "SELECT count(*) FROM audit.event \
                  WHERE source = 'listing' AND reason IS NULL AND after = '{\"version\": 1}'",
            )
            .fetch_one(&admin)
            .await?;
        assert_eq!(chained, 2);
        let unmarked: i64 =
            sqlx::query_scalar("SELECT count(*) FROM listing.audit_event WHERE chained_at IS NULL")
                .fetch_one(&admin)
                .await?;
        assert_eq!(unmarked, 0);
        for change in [
            "UPDATE listing.audit_event SET reason = 'rewritten'",
            "UPDATE listing.audit_event SET chained_at = now()",
            "DELETE FROM listing.audit_event",
            "TRUNCATE listing.audit_event",
        ] {
            assert!(sqlx::query(change).execute(&admin).await.is_err(), "{change}");
        }
        Ok(())
    })
    .await
}

/// The services' roles add their own events to the one log, and read, change and remove none.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_service_adds_its_own_events_to_the_log_and_does_nothing_else_there(
) -> foundation_disposable_database::TestResult {
    foundation_disposable_database::run_in_production_database("service_audit_door", |admin| async move {
        for (role, source) in [
            ("foundation_listing", "listing"),
            ("foundation_listing_eraser", "erasure"),
            ("foundation_listing_holder", "standing"),
            ("foundation_member", "member"),
            ("foundation_member_erase", "erasure"),
            ("foundation_member_import", "member_import"),
        ] {
            let pool = foundation_disposable_database::login(&admin, role).await?;
            let event = |door: &str, source: &str| {
                format!(
                    "SELECT audit.{door}(gen_random_uuid(), now(), '{source}', gen_random_uuid()::text, 'member.synthetic', \
                     'access', 'system', NULL, 'synthetic', NULL, false, NULL, 'member', 'synthetic', NULL, NULL, NULL, \
                     NULL, NULL, 'succeeded', NULL, NULL, 'synthetic-request')"
                )
            };
            sqlx::query(&event("append", source)).execute(&pool).await?;
            for refused in [
                event("append", "dawneer"),
                event("record", source),
                "SELECT FROM audit.event".to_owned(),
                "UPDATE audit.event SET reason = NULL".to_owned(),
                "DELETE FROM audit.event".to_owned(),
                "TRUNCATE audit.event".to_owned(),
            ] {
                let answer = sqlx::query(&refused).execute(&pool).await;
                let code = answer.as_ref().err().and_then(|error| error.as_database_error()?.code());
                assert_eq!(code.as_deref(), Some("42501"), "{role}: {refused}: {answer:?}");
            }
        }
        Ok(())
    })
    .await
}
