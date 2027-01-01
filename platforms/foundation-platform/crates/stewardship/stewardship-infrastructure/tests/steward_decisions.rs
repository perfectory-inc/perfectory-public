//! `PostgreSQL` behaviour of the steward store, against the real migrations.

use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

use async_trait::async_trait;
use chrono::{DateTime, Duration, TimeZone, Utc};
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_outbox::{
    object_storage::PutObjectRequest, FileObjectStorage, ObjectStorageService, PublishError,
};
use sqlx::PgPool;
use stewardship_application::{
    DecideCommand, DecideOutcome, LineageStewardshipStore, ReviewItemFilter,
};
use stewardship_domain::{
    evidence_etag, DecisionDraft, Outcome, ReasonCode, ReviewStatus, StewardshipError,
};
use stewardship_infrastructure::{PgLineageReviewLists, PgLineageStewardshipStore};
use uuid::Uuid;

// Synthetic parcels in the repository-reserved 99999 namespace (public-repository-safety).
const NEW_A: &str = "9999930100100010000";
const NEW_B: &str = "9999930100100020000";
const OLD: &str = "9999910100100010000";

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2099, 9, 30, 12, 0, 0)
        .single()
        .unwrap_or_default()
}

/// The review as its two sides have it, each under its own login: the lanes put the lists in place and read what was
/// decided, staff read the lists and decide. What they decide is kept under `kept`.
async fn sides(
    admin: &PgPool,
    kept: &Path,
) -> TestResult<(
    PgPool,
    PgLineageReviewLists,
    PgPool,
    PgLineageStewardshipStore,
)> {
    let (lanes, staff) = (
        login(admin, "foundation_api").await?,
        login(admin, "foundation_staff").await?,
    );
    let originals: Arc<dyn ObjectStorageService> = Arc::new(FileObjectStorage::new(kept)?);
    Ok((
        lanes.clone(),
        PgLineageReviewLists::new(lanes),
        staff.clone(),
        PgLineageStewardshipStore::new(staff, Some(originals)),
    ))
}

fn candidates(in_effect: bool) -> String {
    format!(
        "[{{\"evidence_kind\": \"area+category\", \"evidence_ref\": \"\", \"grade\": \"needs_review\", \
         \"in_effect\": {in_effect}, \"predecessor_pnu\": \"{OLD}\", \"relation\": \"jurisdiction_transfer\"}}]"
    )
}

async fn item(
    pool: &PgPool,
    subject: &str,
    status: ReviewStatus,
    in_effect: bool,
) -> TestResult<(Uuid, String)> {
    let id = Uuid::new_v4();
    let json = candidates(in_effect);
    let etag = evidence_etag(status, &json);
    let wire = status.to_string();
    sqlx::query(
        "INSERT INTO lineage.review_item
         (item_id, unit, subject_code, status, candidates_json, evidence_etag, queue_published_at)
         VALUES ($1, 'parcel', $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(subject)
    .bind(wire)
    .bind(&json)
    .bind(&etag)
    .bind(now())
    .execute(pool)
    .await?;
    Ok((id, etag))
}

fn decide(item_id: Uuid, etag: &str, decider: &str, key: &str, outcome: Outcome) -> DecideCommand {
    DecideCommand {
        item_id,
        draft: DecisionDraft {
            outcome,
            candidate_code: (outcome == Outcome::Link).then(|| OLD.to_owned()),
            reason_code: outcome
                .writes_lineage()
                .then_some(ReasonCode::BuildingRegister),
            note: String::new(),
            evidence_etag: etag.to_owned(),
            supersedes_decision_id: None,
        },
        decider: decider.to_owned(),
        idempotency_key: key.to_owned(),
        dry_run: false,
        now: now(),
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_claimed_item_is_decided_once_and_a_retry_replays() -> TestResult {
    run_in_production_database("steward_decide", |admin| async move {
        let kept = tempfile::tempdir()?;
        let (pool, _lists, _staff, store) = sides(&admin, kept.path()).await?;
        let (id, etag) = item(&pool, NEW_A, ReviewStatus::NeedsReview, false).await?;
        let (alice, bob) = ("1", "2");

        store.claim(id, alice, now()).await?;
        let blocked = store
            .decide(decide(id, &etag, bob, "bob-decides-0001", Outcome::Link))
            .await;
        assert!(
            matches!(blocked, Err(StewardshipError::ClaimedByAnother { .. })),
            "{blocked:?}"
        );

        let mut dry = decide(id, &etag, alice, "", Outcome::Link);
        dry.dry_run = true;
        assert_eq!(
            store.decide(dry).await?,
            DecideOutcome::WouldRecord {
                requires_approval: false
            }
        );
        assert!(
            store.get_item(id, now()).await?.decisions.is_empty(),
            "a dry run stores nothing"
        );

        let first = store
            .decide(decide(
                id,
                &etag,
                alice,
                "alice-decides-0001",
                Outcome::Link,
            ))
            .await?;
        let DecideOutcome::Recorded(record) = first else {
            return Err("expected a recorded decision".into());
        };
        let again = store
            .decide(decide(
                id,
                &etag,
                alice,
                "alice-decides-0001",
                Outcome::Link,
            ))
            .await?;
        assert_eq!(again, DecideOutcome::Replayed(record.clone()));
        let other_body = store
            .decide(decide(
                id,
                &etag,
                alice,
                "alice-decides-0001",
                Outcome::Unsure,
            ))
            .await;
        assert_eq!(other_body, Err(StewardshipError::IdempotencyConflict));

        let view = store.get_item(id, now()).await?;
        assert_eq!(view.decisions.len(), 1);
        assert!(
            view.claim.is_none(),
            "deciding releases the decider's claim"
        );
        let open = store
            .list_items(
                ReviewItemFilter {
                    undecided_only: true,
                    limit: 10,
                    ..ReviewItemFilter::default()
                },
                now(),
            )
            .await?;
        assert!(open.is_empty(), "a linked item is no longer open");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn stale_evidence_and_a_taken_predecessor_are_refused() -> TestResult {
    run_in_production_database("steward_refusals", |admin| async move {
        let kept = tempfile::tempdir()?;
        let (pool, _lists, _staff, store) = sides(&admin, kept.path()).await?;
        let (a, etag_a) = item(&pool, NEW_A, ReviewStatus::NeedsReview, false).await?;
        let (b, etag_b) = item(&pool, NEW_B, ReviewStatus::NeedsReview, false).await?;
        let alice = "1";

        let stale = store
            .decide(decide(
                a,
                &"0".repeat(64),
                alice,
                "stale-evidence-01",
                Outcome::Link,
            ))
            .await;
        assert!(
            matches!(stale, Err(StewardshipError::StaleEvidence { .. })),
            "{stale:?}"
        );

        store
            .decide(decide(a, &etag_a, alice, "link-a-to-old-01", Outcome::Link))
            .await?;
        let twice = store
            .decide(decide(b, &etag_b, alice, "link-b-to-old-01", Outcome::Link))
            .await;
        assert!(
            matches!(twice, Err(StewardshipError::PredecessorTaken { .. })),
            "{twice:?}"
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn overturning_a_link_in_effect_waits_for_a_second_person() -> TestResult {
    run_in_production_database("steward_four_eyes", |admin| async move {
        let kept = tempfile::tempdir()?;
        let (pool, _lists, staff, store) = sides(&admin, kept.path()).await?;
        let (id, etag) = item(&pool, NEW_A, ReviewStatus::Sample, true).await?;
        let (alice, bob) = ("1", "2");

        let DecideOutcome::Recorded(decision) =
            store.decide(decide(id, &etag, alice, "overturn-sample-01", Outcome::NotALink)).await?
        else {
            return Err("expected a recorded decision".into());
        };
        assert!(decision.requires_approval);
        let own = store.approve(decision.decision_id, alice, true, String::new()).await;
        assert_eq!(own, Err(StewardshipError::SelfApproval));

        // The table refuses it too, whoever writes to it.
        let direct = sqlx::query(
            "INSERT INTO staff.lineage_steward_approval (approval_id, decision_id, verdict, approved_by)
             VALUES ($1, $2, 'approved', $3)",
        )
        .bind(Uuid::new_v4())
        .bind(decision.decision_id)
        .bind(alice)
        .execute(&staff)
        .await;
        assert!(direct.is_err(), "the four-eyes trigger must refuse a self-approval");

        let approved = store.approve(decision.decision_id, bob, true, String::new()).await?;
        assert_eq!(approved.approval.as_deref(), Some("approved"));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn decisions_cannot_be_rewritten_and_claims_expire() -> TestResult {
    run_in_production_database("steward_append_only", |admin| async move {
        let kept = tempfile::tempdir()?;
        let (pool, _lists, staff, store) = sides(&admin, kept.path()).await?;
        let (id, etag) = item(&pool, NEW_A, ReviewStatus::Pending, false).await?;
        let (alice, bob) = ("1", "2");

        store.claim(id, alice, now()).await?;
        let later = now() + Duration::minutes(31);
        assert_eq!(
            store.claim(id, bob, later).await?.claimed_by,
            bob,
            "an expired claim returns to the queue"
        );

        let mut command = decide(id, &etag, bob, "no-predecessor-01", Outcome::NotALink);
        command.now = later;
        store.decide(command).await?;
        for statement in [
            "UPDATE staff.lineage_steward_decision SET note = 'rewritten'",
            "DELETE FROM staff.lineage_steward_decision",
        ] {
            assert!(
                sqlx::query(statement).execute(&staff).await.is_err(),
                "{statement} must be refused"
            );
        }
        for statement in [
            "DELETE FROM staff.lineage_review_claim",
            "INSERT INTO staff.lineage_steward_approval (approval_id, decision_id, verdict, approved_by)
             SELECT gen_random_uuid(), decision_id, 'approved', '9' FROM staff.lineage_steward_decision",
        ] {
            assert!(
                sqlx::query(statement).execute(&pool).await.is_err(),
                "a lane writes nothing of staff's: {statement}"
            );
        }
        Ok(())
    })
    .await
}

fn handoff_text(at: &str, subjects: &[(u128, &str)]) -> String {
    let items = subjects
        .iter()
        .map(|(id, code)| {
            format!(
                "{{\"item_id\": \"{}\", \"subject_code\": \"{code}\", \"status\": \"pending\", \
                 \"candidates_json\": \"[]\", \"evidence_etag\": \"{}\", \"from_snapshot_id\": null, \
                 \"to_snapshot_id\": null}}",
                Uuid::from_u128(*id),
                evidence_etag(ReviewStatus::Pending, "[]")
            )
        })
        .collect::<Vec<_>>();
    format!(
        "{{\"schema_version\": \"foundation-platform.lineage_review_handoff.v1\", \"unit\": \"parcel\", \
         \"published_at_utc\": \"{at}\", \"item_count\": {}, \"items\": [{}]}}",
        items.len(),
        items.join(",")
    )
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_handoff_replaces_the_queue_whole_and_never_goes_back() -> TestResult {
    use stewardship_domain::handoff::parse_handoff;

    run_in_production_database("steward_handoff", |admin| async move {
        let kept = tempfile::tempdir()?;
        let (_pool, lists, staff, store) = sides(&admin, kept.path()).await?;
        let both = [(101, NEW_A), (102, NEW_B)];
        let first = lists
            .replace_review_items(&parse_handoff(&handoff_text(
                "2099-09-01T00:00:00Z",
                &both,
            ))?)
            .await?;
        assert_eq!(
            (first.previous, first.loaded, first.added, first.removed),
            (0, 2, 2, 0)
        );
        store.claim(Uuid::from_u128(102), "1", now()).await?;
        let second = lists
            .replace_review_items(&parse_handoff(&handoff_text(
                "2099-09-02T00:00:00Z",
                &both[..1],
            ))?)
            .await?;
        assert_eq!(
            (second.previous, second.loaded, second.added, second.removed),
            (2, 1, 0, 1)
        );
        let older = lists
            .replace_review_items(&parse_handoff(&handoff_text(
                "2099-08-01T00:00:00Z",
                &both,
            ))?)
            .await;
        assert!(
            matches!(older, Err(StewardshipError::InvalidState(_))),
            "{older:?}"
        );
        let listed = store
            .list_items(
                ReviewItemFilter {
                    limit: 10,
                    ..ReviewItemFilter::default()
                },
                now(),
            )
            .await?;
        let codes: Vec<&str> = listed
            .iter()
            .map(|v| v.item.subject_code.as_str())
            .collect();
        assert_eq!(codes, [NEW_A]);
        let claims: i64 = sqlx::query_scalar("SELECT count(*) FROM staff.lineage_review_claim")
            .fetch_one(&staff)
            .await?;
        assert_eq!(claims, 1, "what staff hold is not the lane's to end");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn only_standing_decisions_in_effect_fold_and_without_the_list_they_were_made_on(
) -> TestResult {
    run_in_production_database("steward_fold", |admin| async move {
        let kept = tempfile::tempdir()?;
        let (pool, lists, _staff, store) = sides(&admin, kept.path()).await?;
        for (subject, status) in [(NEW_A, ReviewStatus::NeedsReview), (NEW_B, ReviewStatus::Sample)] {
            let (id, _) = item(&pool, subject, status, status == ReviewStatus::Sample).await?;
            sqlx::query("UPDATE lineage.review_item SET from_snapshot_id = 's1', to_snapshot_id = 's2' WHERE item_id = $1")
                .bind(id)
                .execute(&admin)
                .await?;
        }
        let items = store.list_items(ReviewItemFilter { limit: 10, ..ReviewItemFilter::default() }, now()).await?;
        let (a, b) = (&items[0].item, &items[1].item);
        let alice = "1";
        store.decide(decide(a.item_id, &a.evidence_etag(), alice, "fold-link-a-0001", Outcome::Link)).await?;
        // Overturning the sample's link waits for a second person, so it does not fold yet.
        store.decide(decide(b.item_id, &b.evidence_etag(), alice, "fold-overturn-b-01", Outcome::NotALink)).await?;
        store.decide(decide(a.item_id, &a.evidence_etag(), alice, "fold-unsure-a-0001", Outcome::Unsure)).await?;

        let foldable = lists.foldable_decisions().await?;
        assert_eq!(foldable.iter().map(|d| d.subject_code.as_str()).collect::<Vec<_>>(), [NEW_A]);
        let row = stewardship_domain::fold::lineage_row(&foldable[0])?;
        assert_eq!((row.grade.as_str(), row.from_snapshot_id.as_str()), ("official", "s1"));

        // The list goes as the item is settled, and a lineage built again from nothing takes the decision back.
        sqlx::query("DELETE FROM lineage.review_item").execute(&pool).await?;
        assert_eq!(lists.foldable_decisions().await?, foldable);
        Ok(())
    })
    .await
}

// Synthetic 법정동 codes in the repository-reserved 99999 namespace (public-repository-safety).
const OLD_DONG_A: &str = "9999910100";
const OLD_DONG_B: &str = "9999910200";
const OLD_DONG_SPLIT: &str = "9999910300";
const NEW_DONG: &str = "9999930100";
const OTHER_DONG: &str = "9999930200";

/// The steward list as the pairing run hands it off (`legal_dong_code_change_pairs.py`).
fn legal_dong_handoff(at: &str) -> String {
    let offered = format!(
        r#"[{{"code": "{NEW_DONG}", "name": "합성시 합성동", "created_date": "2099-07-01"}}]"#
    );
    let items = [(201, OLD_DONG_A, "steward"), (202, OLD_DONG_B, "steward"), (203, OLD_DONG_SPLIT, "split")]
        .iter()
        .map(|(id, code, status)| {
            serde_json::json!({
                "item_id": Uuid::from_u128(*id), "subject_code": code, "status": status,
                "candidates_json": offered,
                "evidence_etag": evidence_etag(stewardship_domain::status_from_wire(status).unwrap_or(ReviewStatus::Steward), &offered),
                "from_snapshot_id": null, "to_snapshot_id": null,
                "evidence_json": serde_json::json!({
                    "name": "합성시 옛동", "level": "eupmyeondong", "abolished_date": "2099-06-30",
                    "rule": "ambiguous_name_match", "jibun": "", "split_into": {}, "waiting_for": "",
                    "official_history": "read", "official_partial_moves": 0,
                }).to_string(),
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "schema_version": "foundation-platform.lineage_review_handoff.v1", "unit": "legal_dong",
        "published_at_utc": at, "item_count": items.len(), "items": items,
    })
    .to_string()
}

fn pair(
    item: &stewardship_domain::ReviewItem,
    decider: &str,
    key: &str,
    code: Option<&str>,
) -> DecideCommand {
    DecideCommand {
        item_id: item.item_id,
        draft: DecisionDraft {
            outcome: if code.is_some() {
                Outcome::Link
            } else {
                Outcome::NotALink
            },
            candidate_code: code.map(ToOwned::to_owned),
            // One click: a 법정동 decision carries neither a reason nor a note.
            reason_code: None,
            note: String::new(),
            evidence_etag: item.evidence_etag(),
            supersedes_decision_id: None,
        },
        decider: decider.to_owned(),
        idempotency_key: key.to_owned(),
        dry_run: false,
        now: now(),
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn legal_dong_pairs_are_decided_on_the_same_tables_and_exported_for_the_pairing_run(
) -> TestResult {
    use stewardship_domain::handoff::parse_handoff;
    use stewardship_domain::ItemKind;

    run_in_production_database("steward_legal_dong", |admin| async move {
        let kept = tempfile::tempdir()?;
        let (pool, lists, _staff, store) = sides(&admin, kept.path()).await?;
        lists.replace_review_items(&parse_handoff(&legal_dong_handoff("2099-09-01T00:00:00Z"))?).await?;
        // A parcel item beside them: the kind filter keeps the two apart.
        let (parcel, parcel_etag) = item(&pool, NEW_A, ReviewStatus::Pending, false).await?;
        let dongs = store
            .list_items(ReviewItemFilter { kind: Some(ItemKind::LegalDong), limit: 10, ..ReviewItemFilter::default() }, now())
            .await?;
        assert_eq!(dongs.iter().map(|v| v.item.subject_code.as_str()).collect::<Vec<_>>(), [OLD_DONG_A, OLD_DONG_B, OLD_DONG_SPLIT]);
        let (a, b, split) = (&dongs[0].item, &dongs[1].item, &dongs[2].item);
        let actionable = store
            .list_items(ReviewItemFilter { kind: Some(ItemKind::LegalDong), actionable_only: true, limit: 10, ..ReviewItemFilter::default() }, now())
            .await?;
        assert_eq!(
            actionable.iter().map(|v| v.item.subject_code.as_str()).collect::<Vec<_>>(),
            [OLD_DONG_A, OLD_DONG_B],
            "the default list hides what the data decides; the split stays in the table"
        );
        assert!(a.evidence_json.is_some());

        let alice = "1";
        assert!(
            matches!(store.decide(pair(a, alice, "dong-not-offered-01", Some(OTHER_DONG))).await, Err(StewardshipError::NotACandidate(_))),
            "a code the run did not offer is refused"
        );
        assert!(
            matches!(store.decide(pair(split, alice, "dong-split-000001", Some(NEW_DONG))).await, Err(StewardshipError::DataDecides { .. })),
            "a split is the data's to decide"
        );
        // Two abolished codes into one new code is a merger, not a taken predecessor.
        let DecideOutcome::Recorded(first) = store.decide(pair(a, alice, "dong-approve-a-001", Some(NEW_DONG))).await? else {
            return Err("the approval was not recorded".into());
        };
        store.decide(pair(b, alice, "dong-approve-b-001", Some(NEW_DONG))).await?;
        // B is then rejected: its latest lineage-writing decision is no approval, so it is not exported.
        let mut rejected = pair(b, alice, "dong-reject-b-0001", None);
        rejected.now = now() + Duration::minutes(1);
        store.decide(rejected).await?;

        let export = lists.legal_dong_decisions().await?;
        assert_eq!(export.decision_count, 1);
        let decision = &export.decisions[0];
        assert_eq!((decision.decision_id, decision.old_code.as_str(), decision.new_code.as_str(), decision.note.as_str()),
                   (first.decision_id, OLD_DONG_A, NEW_DONG, ""));
        assert_eq!(decision.evidence_etag, a.evidence_etag());
        assert_eq!((decision.decided_by.as_str(), decision.decided_at, decision.reason_code), (alice, now(), None), "who and when are recorded");

        // A parcel decision may omit its reason too; the table no longer refuses it.
        let mut bare = decide(parcel, &parcel_etag, alice, "parcel-bare-00001", Outcome::NotALink);
        bare.draft.reason_code = None;
        let DecideOutcome::Recorded(parcel_decision) = store.decide(bare).await? else {
            return Err("the parcel decision was not recorded".into());
        };
        assert_eq!((parcel_decision.reason_code, parcel_decision.decided_by.as_str()), (None, alice));
        assert!(lists.foldable_decisions().await?.is_empty(), "a 법정동 decision never folds into parcel lineage");

        let wrong_unit = sqlx::query(
            "INSERT INTO lineage.review_item (item_id, unit, subject_code, status, candidates_json, evidence_etag, queue_published_at)
             VALUES ($1, 'legal_dong', $2, 'pending', '[]', $3, now())",
        )
        .bind(Uuid::from_u128(299))
        .bind(OLD_DONG_A)
        .bind("0".repeat(64))
        .execute(&pool)
        .await;
        assert!(wrong_unit.is_err(), "the table refuses a parcel status and a missing evidence document on a 법정동 item");
        Ok(())
    })
    .await
}

/// The list of `source`'s unplaced rows, read at the snapshot `read_at`: an item a subject.
fn place_reference_handoff(source: &str, read_at: &str, items: &[(&str, &str, u128)]) -> String {
    use stewardship_domain::handoff::HANDOFF_SCHEMA_VERSION;

    let item = |subject: &str, status: &str, n: u128| {
        let mut parts = subject.split('|');
        let (source, reason, dong) = (
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
        );
        let evidence = serde_json::json!({"source": source, "reason": reason, "legal_dong_code": (dong != "-").then_some(dong),
                                          "rows": 7, "sample_row_keys": ["99999-a"]})
        .to_string();
        let etag = stewardship_domain::status_from_wire(status)
            .map(|s| stewardship_domain::evidence_etag(s, &evidence))
            .unwrap_or_default();
        serde_json::json!({"item_id": Uuid::from_u128(n), "subject_code": subject, "status": status,
                           "candidates_json": evidence, "evidence_etag": etag, "from_snapshot_id": null, "to_snapshot_id": read_at})
    };
    serde_json::json!({
        "schema_version": HANDOFF_SCHEMA_VERSION, "unit": "place_reference", "source": source,
        "published_at_utc": "2099-09-01T00:00:00Z", "item_count": items.len(),
        "items": items.iter().map(|(subject, status, n)| item(subject, status, *n)).collect::<Vec<_>>()
    })
    .to_string()
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn place_references_load_beside_the_other_kinds_and_take_only_notes() -> TestResult {
    use stewardship_domain::handoff::parse_handoff;
    use stewardship_domain::ItemKind;

    run_in_production_database("steward_place_reference", |admin| async move {
        let kept = tempfile::tempdir()?;
        let (pool, lists, _staff, store) = sides(&admin, kept.path()).await?;
        for (source, subject, status, n) in [
            ("silver.real_transaction", "silver.real_transaction|jibun_masked|9999910100", "awaiting_data", 401),
            ("silver.registered_factory", "silver.registered_factory|road_not_found|-", "steward", 402),
        ] {
            let list = parse_handoff(&place_reference_handoff(source, "1", &[(subject, status, n)]))?;
            assert_eq!(lists.replace_review_items(&list).await?.removed, 0, "the other source's item stays");
        }
        let (_parcel, _) = item(&pool, NEW_A, ReviewStatus::Pending, false).await?;
        let listed = store
            .list_items(ReviewItemFilter { kind: Some(ItemKind::PlaceReference), limit: 10, ..ReviewItemFilter::default() }, now())
            .await?;
        assert_eq!(
            listed.iter().map(|v| v.item.subject_code.as_str()).collect::<Vec<_>>(),
            ["silver.real_transaction|jibun_masked|9999910100", "silver.registered_factory|road_not_found|-"]
        );
        let actionable = store
            .list_items(ReviewItemFilter { kind: Some(ItemKind::PlaceReference), actionable_only: true, limit: 10, ..ReviewItemFilter::default() }, now())
            .await?;
        assert_eq!(actionable.len(), 1, "a masked lot waits for the source; the default list hides it");
        let factory = &listed[1].item;
        assert_eq!(factory.place_reference()?.map(|e| e.rows), Some(7));

        let alice = "1";
        let mut link = decide(factory.item_id, &factory.evidence_etag(), alice, "reference-link-0001", Outcome::Link);
        link.draft.candidate_code = Some(NEW_A.to_owned());
        assert!(matches!(store.decide(link).await, Err(StewardshipError::InvalidInput(_))), "a place reference takes no link");
        let mut note = decide(factory.item_id, &factory.evidence_etag(), alice, "reference-note-0001", Outcome::Escalate);
        note.draft.note = "해석기 규칙 필요".to_owned();
        assert!(matches!(store.decide(note).await?, DecideOutcome::Recorded(_)), "a note is recorded");
        assert!(lists.foldable_decisions().await?.is_empty(), "a place-reference note never folds into parcel lineage");

        let wrong = sqlx::query(
            "INSERT INTO lineage.review_item (item_id, unit, subject_code, status, candidates_json, evidence_etag, queue_published_at)
             VALUES ($1, 'place_reference', 'real_transaction|x|-', 'steward', '{}', $2, now())",
        )
        .bind(Uuid::from_u128(499))
        .bind("0".repeat(64))
        .execute(&pool)
        .await;
        assert!(wrong.is_err(), "the table refuses a place reference without its silver. table");
        Ok(())
    })
    .await
}

/// A list is one source's: a load puts it in the place of that source's items alone, an empty list
/// leaves none, and a source nothing was loaded for keeps its own, with the snapshot it was read at.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_source_s_list_replaces_that_source_s_items_alone() -> TestResult {
    use stewardship_domain::handoff::parse_handoff;

    run_in_production_database("steward_source_lists", |admin| async move {
        let store = PgLineageReviewLists::new(login(&admin, "foundation_api").await?);
        let (deals, factories) = ("silver.real_transaction", "silver.registered_factory");
        let masked = (
            "silver.real_transaction|jibun_masked|9999910100",
            "awaiting_data",
            501,
        );
        let other = (
            "silver.real_transaction|jibun_masked|9999910200",
            "awaiting_data",
            502,
        );
        let factory = ("silver.registered_factory|road_not_found|-", "steward", 503);
        for (source, read_at, items) in [
            (deals, "7", &[masked, other][..]),
            (factories, "8", &[factory]),
            (deals, "9", &[other]),
        ] {
            store
                .replace_review_items(&parse_handoff(&place_reference_handoff(
                    source, read_at, items,
                ))?)
                .await?;
        }
        assert_eq!(
            store.sources_read().await?.into_iter().collect::<Vec<_>>(),
            [
                (deals.to_owned(), Some("9".to_owned())),
                (factories.to_owned(), Some("8".to_owned()))
            ]
        );
        let emptied = store
            .replace_review_items(&parse_handoff(&place_reference_handoff(deals, "10", &[]))?)
            .await?;
        assert_eq!(
            (emptied.previous, emptied.loaded, emptied.removed),
            (1, 0, 1)
        );
        assert_eq!(
            store.sources_read().await?.into_keys().collect::<Vec<_>>(),
            [factories]
        );
        Ok(())
    })
    .await
}

/// The tables without what was decided, as they are when the database was lost, or an answer cut short before its row was
/// kept.
const LOSE: &str = "ALTER TABLE staff.lineage_steward_decision DISABLE TRIGGER USER;
                    ALTER TABLE staff.lineage_steward_approval DISABLE TRIGGER USER;
                    DELETE FROM staff.lineage_steward_approval;
                    DELETE FROM staff.lineage_steward_decision;
                    ALTER TABLE staff.lineage_steward_decision ENABLE TRIGGER USER;
                    ALTER TABLE staff.lineage_steward_approval ENABLE TRIGGER USER;";

/// What was decided is in Bronze before the table says it: a table that lost its rows has them again from there, and a row
/// older than that is written there once.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_lost_decision_comes_back_from_bronze() -> TestResult {
    run_in_production_database("steward_bronze", |admin| async move {
        let kept = tempfile::tempdir()?;
        let (pool, lists, _staff, store) = sides(&admin, kept.path()).await?;
        let (id, etag) = item(&pool, NEW_A, ReviewStatus::Sample, true).await?;
        let DecideOutcome::Recorded(first) = store
            .decide(decide(id, &etag, "1", "kept-overturn-01", Outcome::NotALink))
            .await?
        else {
            return Err("expected a recorded decision".into());
        };
        let approved = store
            .approve(first.decision_id, "2", true, String::new())
            .await?;
        let mut replaced = decide(id, &etag, "1", "kept-replace-001", Outcome::Link);
        replaced.draft.supersedes_decision_id = Some(first.decision_id);
        replaced.now = now() + Duration::minutes(1);
        store.decide(replaced).await?;
        let before = store.get_item(id, now()).await?;
        assert_eq!(store.reconcile().await?, (0, 0), "both sides have all");

        sqlx::raw_sql(LOSE).execute(&admin).await?;
        assert_eq!(store.reconcile().await?, (3, 0));
        let after = store.get_item(id, now()).await?;
        assert_eq!(after.decisions, before.decisions);
        assert!(after.decisions.contains(&approved));

        // A row of before the originals were written first.
        let (other, other_etag) = item(&pool, NEW_B, ReviewStatus::Pending, false).await?;
        sqlx::query(
            "INSERT INTO staff.lineage_steward_decision
             (decision_id, item_id, unit, subject_code, outcome, evidence_etag, idempotency_key, request_sha256,
              decided_by, requires_approval)
             VALUES ($1, $2, 'parcel', $3, 'not_a_link', $4, 'before-bronze-01', $4, '1', false)",
        )
        .bind(Uuid::from_u128(901))
        .bind(other)
        .bind(NEW_B)
        .bind(&other_etag)
        .execute(&admin)
        .await?;
        assert_eq!(store.reconcile().await?, (0, 1));
        assert_eq!(store.reconcile().await?, (0, 0));
        assert!(lists.foldable_decisions().await?.is_empty(), "none says the editions it was made between");

        let unkept = PgLineageStewardshipStore::new(login(&admin, "foundation_staff").await?, None);
        let refused = unkept
            .decide(decide(other, &other_etag, "1", "kept-nowhere-001", Outcome::Unsure))
            .await;
        assert!(matches!(refused, Err(StewardshipError::Persistence(_))), "{refused:?}");
        assert_eq!(
            unkept.get_item(other, now()).await?.decisions.len(),
            1,
            "what Bronze does not have was not decided"
        );

        // The verdict reached Bronze and its row was not kept: whoever decides next finds it there, and gives no second.
        sqlx::raw_sql(LOSE).execute(&admin).await?;
        let started = PgLineageStewardshipStore::new(
            login(&admin, "foundation_staff").await?,
            Some(Arc::new(FileObjectStorage::new(kept.path())?)),
        );
        let second = started
            .approve(first.decision_id, "3", false, String::new())
            .await;
        assert!(matches!(second, Err(StewardshipError::InvalidState(_))), "{second:?}");
        assert_eq!(started.get_item(id, now()).await?.decisions, before.decisions);
        Ok(())
    })
    .await
}

/// Bronze where a file of `dataset` arrives after it was listed: the first `unseen` listings have none.
struct Late {
    kept: FileObjectStorage,
    dataset: &'static str,
    unseen: AtomicUsize,
}

#[async_trait]
impl ObjectStorageService for Late {
    async fn put_object(&self, request: PutObjectRequest) -> Result<(), PublishError> {
        self.kept.put_object(request).await
    }

    async fn read_object_sha256(&self, key: &str) -> Result<Option<String>, PublishError> {
        self.kept.read_object_sha256(key).await
    }

    async fn read_object_bytes(&self, key: &str) -> Result<Vec<u8>, PublishError> {
        self.kept.read_object_bytes(key).await
    }

    async fn list_keys_after(
        &self,
        prefix: &str,
        after: &str,
    ) -> Result<Vec<String>, PublishError> {
        let less = |left: usize| left.checked_sub(1);
        if prefix.contains(self.dataset)
            && self
                .unseen
                .try_update(Ordering::SeqCst, Ordering::SeqCst, less)
                .is_ok()
        {
            return Ok(Vec::new());
        }
        self.kept.list_keys_after(prefix, after).await
    }
}

/// Two of the service run while it is deployed. An answer that one wrote to Bronze and kept no row of is the same answer
/// when the other gets it again, also when the other looked before it arrived; and a decision has one verdict.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_answer_cut_short_is_not_decided_twice() -> TestResult {
    run_in_production_database("steward_cut_short", |admin| async move {
        let kept = tempfile::tempdir()?;
        let (pool, _lists, staff, store) = sides(&admin, kept.path()).await?;
        let beside =
            |dataset: &'static str, unseen: usize| -> TestResult<PgLineageStewardshipStore> {
                let kept = FileObjectStorage::new(kept.path())?;
                let late = Late {
                    kept,
                    dataset,
                    unseen: AtomicUsize::new(unseen),
                };
                Ok(PgLineageStewardshipStore::new(
                    staff.clone(),
                    Some(Arc::new(late)),
                ))
            };
        let (id, etag) = item(&pool, NEW_A, ReviewStatus::Sample, true).await?;
        let pressed = |outcome: Outcome, minutes: i64| {
            let mut command = decide(id, &etag, "1", "cut-short-00001", outcome);
            command.now = now() + Duration::minutes(minutes);
            command
        };
        let DecideOutcome::Recorded(first) = store.decide(pressed(Outcome::NotALink, 0)).await?
        else {
            return Err("expected a recorded decision".into());
        };
        for unseen in [0, 1] {
            sqlx::raw_sql(LOSE).execute(&admin).await?;
            let again = beside("lineage_decision", unseen)?
                .decide(pressed(Outcome::NotALink, 9))
                .await?;
            assert!(
                matches!(&again, DecideOutcome::Replayed(same) if *same == first),
                "{again:?}"
            );
            sqlx::raw_sql(LOSE).execute(&admin).await?;
            let other = beside("lineage_decision", unseen)?
                .decide(pressed(Outcome::Unsure, 9))
                .await;
            assert!(
                matches!(other, Err(StewardshipError::IdempotencyConflict)),
                "{other:?}"
            );
        }

        let approved = store
            .approve(first.decision_id, "2", true, String::new())
            .await?;
        sqlx::raw_sql(
            "ALTER TABLE staff.lineage_steward_approval DISABLE TRIGGER USER;
             DELETE FROM staff.lineage_steward_approval;
             ALTER TABLE staff.lineage_steward_approval ENABLE TRIGGER USER;",
        )
        .execute(&admin)
        .await?;
        let second = beside("lineage_approval", 1)?
            .approve(first.decision_id, "3", false, String::new())
            .await;
        assert!(
            matches!(second, Err(StewardshipError::InvalidState(_))),
            "{second:?}"
        );
        assert_eq!(store.get_item(id, now()).await?.decisions, [approved]);

        let originals = FileObjectStorage::new(kept.path())?;
        for dataset in ["lineage_decision", "lineage_approval"] {
            assert_eq!(collect::decided::read(&originals, dataset).await?.len(), 1);
        }
        Ok(())
    })
    .await
}
