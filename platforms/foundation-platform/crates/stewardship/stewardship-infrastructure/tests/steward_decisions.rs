//! `PostgreSQL` behaviour of the steward store, against the real migrations.

use chrono::{DateTime, Duration, TimeZone, Utc};
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use sqlx::PgPool;
use stewardship_application::{
    DecideCommand, DecideOutcome, LineageStewardshipStore, ReviewItemFilter,
};
use stewardship_domain::{
    evidence_etag, DecisionDraft, Outcome, ReasonCode, ReviewStatus, StewardshipError,
};
use stewardship_infrastructure::PgLineageStewardshipStore;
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
        "INSERT INTO staff.lineage_review_item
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
        let pool = login(&admin, "foundation_staff").await?;
        let store = PgLineageStewardshipStore::new(pool.clone());
        let (id, etag) = item(&admin, NEW_A, ReviewStatus::NeedsReview, false).await?;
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
        let pool = login(&admin, "foundation_staff").await?;
        let store = PgLineageStewardshipStore::new(pool.clone());
        let (a, etag_a) = item(&admin, NEW_A, ReviewStatus::NeedsReview, false).await?;
        let (b, etag_b) = item(&admin, NEW_B, ReviewStatus::NeedsReview, false).await?;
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
        let pool = login(&admin, "foundation_staff").await?;
        let store = PgLineageStewardshipStore::new(pool.clone());
        let (id, etag) = item(&admin, NEW_A, ReviewStatus::Sample, true).await?;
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
        .execute(&pool)
        .await;
        assert!(direct.is_err(), "the four-eyes trigger must refuse a self-approval");

        let approved = store.approve(decision.decision_id, bob, true, String::new()).await?;
        assert_eq!(approved.approval.as_deref(), Some("approved"));
        assert!(approved.in_effect);
        assert_eq!((approved.approved_by.as_deref(), approved.approval_note.as_deref()), (Some(bob), Some("")));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_newest_decision_in_effect_is_the_items_and_the_others_let_go() -> TestResult {
    run_in_production_database("steward_correction", |admin| async move {
        let pool = login(&admin, "foundation_staff").await?;
        let store = PgLineageStewardshipStore::new(pool.clone());
        let (a, etag_a) = item(&admin, NEW_A, ReviewStatus::Sample, true).await?;
        let (b, etag_b) = item(&admin, NEW_B, ReviewStatus::NeedsReview, false).await?;
        let (alice, bob) = ("1", "2");
        sqlx::query(
            "UPDATE staff.lineage_review_item SET from_snapshot_id = 's1', to_snapshot_id = 's2'",
        )
        .execute(&admin)
        .await?;
        let in_effect = async || -> Result<Vec<Outcome>, StewardshipError> {
            let foldable = store.foldable_decisions().await?;
            Ok(foldable
                .iter()
                .filter(|one| one.subject_code == NEW_A)
                .map(|one| one.outcome)
                .collect())
        };
        let correct = |key: &str, at| DecideCommand {
            now: at,
            ..decide(a, &etag_a, alice, key, Outcome::NotALink)
        };

        store
            .decide(decide(a, &etag_a, alice, "link-a-to-old-01", Outcome::Link))
            .await?;
        // One that waits for a second person, or was rejected, takes nothing back.
        for (key, minutes) in [("correct-a-000001", 1), ("correct-a-000002", 2)] {
            let DecideOutcome::Recorded(correction) = store
                .decide(correct(key, now() + chrono::Duration::minutes(minutes)))
                .await?
            else {
                return Err("expected a recorded decision".into());
            };
            assert!(correction.requires_approval && !correction.in_effect);
            assert_eq!(in_effect().await?, [Outcome::Link]);
            let taken = store
                .decide(decide(b, &etag_b, alice, "link-b-too-early", Outcome::Link))
                .await;
            assert!(
                matches!(taken, Err(StewardshipError::PredecessorTaken { .. })),
                "{taken:?}"
            );
            if minutes == 1 {
                let unsaid = store
                    .approve(correction.decision_id, bob, false, String::new())
                    .await;
                assert!(
                    matches!(unsaid, Err(StewardshipError::InvalidInput(_))),
                    "{unsaid:?}"
                );
                let ruled = store
                    .approve(
                        correction.decision_id,
                        bob,
                        false,
                        "같은 땅입니다".to_owned(),
                    )
                    .await?;
                assert_eq!(ruled.approval_note.as_deref(), Some("같은 땅입니다"));
                assert_eq!(in_effect().await?, [Outcome::Link]);
            } else {
                store
                    .approve(correction.decision_id, bob, true, String::new())
                    .await?;
            }
        }
        assert_eq!(in_effect().await?, [Outcome::NotALink]);
        let decisions = store.get_item(a, now()).await?.decisions;
        assert_eq!(
            decisions
                .iter()
                .map(|one| one.in_effect)
                .collect::<Vec<_>>(),
            [true, false, false]
        );
        // The older parcel is free again, so the parcel it belongs to can have it.
        store
            .decide(decide(b, &etag_b, alice, "link-b-to-old-01", Outcome::Link))
            .await?;
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn decisions_cannot_be_rewritten_and_claims_expire() -> TestResult {
    run_in_production_database("steward_append_only", |admin| async move {
        let pool = login(&admin, "foundation_staff").await?;
        let store = PgLineageStewardshipStore::new(pool.clone());
        let (id, etag) = item(&admin, NEW_A, ReviewStatus::Pending, false).await?;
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
                sqlx::query(statement).execute(&pool).await.is_err(),
                "{statement} must be refused"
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
        let pool = login(&admin, "foundation_staff").await?;
        let store = PgLineageStewardshipStore::new(pool.clone());
        let loads = PgLineageStewardshipStore::new(login(&admin, "foundation_api").await?);
        let both = [(101, NEW_A), (102, NEW_B)];
        let first = loads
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
        let second = loads
            .replace_review_items(&parse_handoff(&handoff_text(
                "2099-09-02T00:00:00Z",
                &both[..1],
            ))?)
            .await?;
        assert_eq!(
            (second.previous, second.loaded, second.added, second.removed),
            (2, 1, 0, 1)
        );
        let older = loads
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
            .fetch_one(&pool)
            .await?;
        assert_eq!(
            claims, 0,
            "a claim on an item that left the queue goes with it"
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn only_standing_decisions_in_effect_fold_and_each_folds_once() -> TestResult {
    run_in_production_database("steward_fold", |admin| async move {
        let store = PgLineageStewardshipStore::new(login(&admin, "foundation_staff").await?);
        for (subject, status) in [(NEW_A, ReviewStatus::NeedsReview), (NEW_B, ReviewStatus::Sample)] {
            let (id, _) = item(&admin, subject, status, status == ReviewStatus::Sample).await?;
            sqlx::query("UPDATE staff.lineage_review_item SET from_snapshot_id = 's1', to_snapshot_id = 's2' WHERE item_id = $1")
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

        // The lineage load folds, as the role it logs in by.
        let store = PgLineageStewardshipStore::new(login(&admin, "foundation_api").await?);
        let foldable = store.foldable_decisions().await?;
        assert_eq!(foldable.iter().map(|d| d.subject_code.as_str()).collect::<Vec<_>>(), [NEW_A]);
        let row = stewardship_domain::fold::lineage_row(&foldable[0])?;
        assert_eq!((row.grade.as_str(), row.from_snapshot_id.as_str()), ("official", "s1"));

        let ids = [foldable[0].decision_id];
        assert_eq!(store.record_folds(&ids, "steward-fold-test").await?, 1);
        assert_eq!(store.record_folds(&ids, "steward-fold-test").await?, 0, "recording twice changes nothing");
        // A fold record does not withhold it: a table rebuilt from Bronze lost the rows earlier folds put
        // in it, so the decision comes back, and the append leaves out the ones the table holds (W121g).
        assert_eq!(store.foldable_decisions().await?.iter().map(|d| d.decision_id).collect::<Vec<_>>(), ids);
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
        let pool = login(&admin, "foundation_staff").await?;
        let store = PgLineageStewardshipStore::new(pool.clone());
        let loads = PgLineageStewardshipStore::new(login(&admin, "foundation_api").await?);
        assert_eq!(loads.legal_dong_decisions().await?.review_items, 0, "nothing published yet");
        loads.replace_review_items(&parse_handoff(&legal_dong_handoff("2099-09-01T00:00:00Z"))?).await?;
        // A parcel item beside them: the kind filter keeps the two apart.
        let (parcel, parcel_etag) = item(&admin, NEW_A, ReviewStatus::Pending, false).await?;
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
        store.decide(pair(b, alice, "dong-reject-b-0001", None)).await?;

        let export = loads.legal_dong_decisions().await?;
        assert_eq!((export.review_items, export.decision_count), (3, 1));
        let decision = &export.decisions[0];
        assert_eq!((decision.decision_id, decision.old_code.as_str(), decision.new_code.as_str(), decision.note.as_str()),
                   (first.decision_id, OLD_DONG_A, NEW_DONG, ""));
        assert_eq!((decision.decided_by.as_str(), decision.decided_at, decision.reason_code), (alice, now(), None), "who and when are recorded");

        // A parcel decision may omit its reason too; the table no longer refuses it.
        let mut bare = decide(parcel, &parcel_etag, alice, "parcel-bare-00001", Outcome::NotALink);
        bare.draft.reason_code = None;
        let DecideOutcome::Recorded(parcel_decision) = store.decide(bare).await? else {
            return Err("the parcel decision was not recorded".into());
        };
        assert_eq!((parcel_decision.reason_code, parcel_decision.decided_by.as_str()), (None, alice));
        assert!(store.foldable_decisions().await?.is_empty(), "a 법정동 decision never folds into parcel lineage");

        assert_eq!(loads.record_folds(&[decision.decision_id], "legal-dong-pairing-test").await?, 1);
        // Exported again: the pairing leaves out every change_key the table holds, and a table rebuilt
        // from Bronze gets the pair back (W121g, 2026-12-08: four 인천 steward rows).
        assert_eq!(loads.legal_dong_decisions().await?.decision_count, 1, "a recorded pair is still exported");

        let wrong_unit = sqlx::query(
            "INSERT INTO staff.lineage_review_item (item_id, unit, subject_code, status, candidates_json, evidence_etag, queue_published_at)
             VALUES ($1, 'legal_dong', $2, 'pending', '[]', $3, now())",
        )
        .bind(Uuid::from_u128(299))
        .bind(OLD_DONG_A)
        .bind("0".repeat(64))
        .execute(&admin)
        .await;
        assert!(wrong_unit.is_err(), "the table refuses a parcel status and a missing evidence document on a 법정동 item");
        Ok(())
    })
    .await
}

/// A list of what waits for a person, as the console opens it, and what the menu says of it.
async fn waits(
    store: &PgLineageStewardshipStore,
) -> TestResult<(Vec<String>, i64, Option<DateTime<Utc>>)> {
    let open = ReviewItemFilter {
        undecided_only: true,
        actionable_only: true,
        limit: 200,
        ..ReviewItemFilter::default()
    };
    let listed = store.list_items(open, now()).await?;
    let [counted] = &store.waiting().await?[..] else {
        return Err("the lineage list is one count".into());
    };
    Ok((
        listed
            .into_iter()
            .map(|view| view.item.subject_code)
            .collect(),
        counted.waiting,
        counted.since,
    ))
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_menu_counts_what_the_list_shows_and_a_load_starts_no_wait_again() -> TestResult {
    use stewardship_domain::handoff::parse_handoff;

    run_in_production_database("steward_waiting", |admin| async move {
        let store = PgLineageStewardshipStore::new(login(&admin, "foundation_staff").await?);
        let loads = PgLineageStewardshipStore::new(login(&admin, "foundation_api").await?);
        assert_eq!(waits(&store).await?, (vec![], 0, None));

        let (first, second) = ("2099-09-01T00:00:00Z", "2099-09-02T00:00:00Z");
        loads
            .replace_review_items(&parse_handoff(&handoff_text(first, &[(101, NEW_A)]))?)
            .await?;
        loads
            .replace_review_items(&parse_handoff(&handoff_text(
                second,
                &[(101, NEW_A), (102, NEW_B)],
            ))?)
            .await?;
        let (listed, counted, since) = waits(&store).await?;
        assert_eq!(
            (listed, counted),
            (vec![NEW_A.to_owned(), NEW_B.to_owned()], 2)
        );
        assert_eq!(
            since,
            Some(first.parse::<DateTime<Utc>>()?),
            "it waits since it was first loaded"
        );

        // What the data decides waits for no one, and a note is all a steward can say of rows no resolver placed.
        loads
            .replace_review_items(&parse_handoff(&place_reference_handoff())?)
            .await?;
        assert_eq!(waits(&store).await?.1, 3);
        let unplaced = store.get_item(Uuid::from_u128(402), now()).await?.item;
        let mut note = decide(
            unplaced.item_id,
            &unplaced.evidence_etag(),
            "1",
            "waiting-note-0001",
            Outcome::Escalate,
        );
        note.draft.note = "해석기 규칙 필요".to_owned();
        store.decide(note).await?;
        assert_eq!(waits(&store).await?.1, 2);

        // A decision that needs a second person waits for them.
        let (sample, etag) = item(&admin, OLD, ReviewStatus::Sample, true).await?;
        let DecideOutcome::Recorded(overturned) = store
            .decide(decide(
                sample,
                &etag,
                "1",
                "waiting-overturn-1",
                Outcome::NotALink,
            ))
            .await?
        else {
            return Err("expected a recorded decision".into());
        };
        let (listed, counted, _) = waits(&store).await?;
        assert_eq!((listed.len(), counted), (3, 3));
        store
            .approve(overturned.decision_id, "2", true, String::new())
            .await?;
        let (listed, counted, _) = waits(&store).await?;
        assert_eq!(
            (listed, counted),
            (vec![NEW_A.to_owned(), NEW_B.to_owned()], 2)
        );
        Ok(())
    })
    .await
}

/// A parcel source's unplaced rows, as the place-reference queue hands them off.
fn place_reference_handoff() -> String {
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
                           "candidates_json": evidence, "evidence_etag": etag, "from_snapshot_id": null, "to_snapshot_id": "1"})
    };
    serde_json::json!({
        "schema_version": HANDOFF_SCHEMA_VERSION, "unit": "place_reference",
        "published_at_utc": "2099-09-01T00:00:00Z", "item_count": 2,
        "items": [item("silver.real_transaction|jibun_masked|9999910100", "awaiting_data", 401),
                  item("silver.registered_factory|road_not_found|-", "steward", 402)]
    })
    .to_string()
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn place_references_load_beside_the_other_kinds_and_take_only_notes() -> TestResult {
    use stewardship_domain::handoff::parse_handoff;
    use stewardship_domain::ItemKind;

    run_in_production_database("steward_place_reference", |admin| async move {
        let pool = login(&admin, "foundation_staff").await?;
        let store = PgLineageStewardshipStore::new(pool.clone());
        let loads = PgLineageStewardshipStore::new(login(&admin, "foundation_api").await?);
        loads.replace_review_items(&parse_handoff(&place_reference_handoff())?).await?;
        let (_parcel, _) = item(&admin, NEW_A, ReviewStatus::Pending, false).await?;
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
        assert!(store.foldable_decisions().await?.is_empty(), "a place-reference note never folds into parcel lineage");

        let wrong = sqlx::query(
            "INSERT INTO staff.lineage_review_item (item_id, unit, subject_code, status, candidates_json, evidence_etag, queue_published_at)
             VALUES ($1, 'place_reference', 'real_transaction|x|-', 'steward', '{}', $2, now())",
        )
        .bind(Uuid::from_u128(499))
        .bind("0".repeat(64))
        .execute(&admin)
        .await;
        assert!(wrong.is_err(), "the table refuses a place reference without its silver. table");
        Ok(())
    })
    .await
}
