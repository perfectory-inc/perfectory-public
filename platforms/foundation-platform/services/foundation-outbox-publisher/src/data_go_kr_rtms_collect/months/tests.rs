use super::super::{source_contract, State};
use super::*;

const DISTRICTS: &str = "the list of today";

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn plan() -> MonthPlan {
    source_contract().unwrap().plan
}

fn owed(
    plan: &MonthPlan,
    first_months: &[(&str, &str)],
    state: &State,
    now: &str,
) -> Vec<WorkItem> {
    plan_months(
        plan,
        first_months.iter().copied(),
        &state.months,
        DISTRICTS,
        at(now),
    )
    .unwrap()
}

fn complete(state: &mut State, dataset: &str, month: &str, when: &str) {
    state.months.insert(
        month_key(dataset, month_index(month).unwrap()),
        MonthMark {
            completed_utc: Some(at(when)),
            checksum_sha256: Some("0".repeat(64)),
            provider_count: Some(1),
            verified: true,
            districts_sha256: Some(DISTRICTS.to_owned()),
        },
    );
}

#[test]
fn a_new_state_owes_the_recent_months_first_then_every_datasets_recent_history_month_by_month() {
    let first_months = [
        ("real_transaction_apartment_trade", "2026-06"),
        ("real_transaction_industrial_trade", "2026-06"),
    ];
    let order: Vec<(Stage, String, String)> = owed(
        &plan(),
        &first_months,
        &State::default(),
        "2026-10-30T17:00:00Z",
    )
    .into_iter()
    .map(|w| (w.stage, w.dataset, yyyymm(w.month)))
    .collect();
    let expect = |stage, dataset: &str, month: &str| (stage, dataset.to_owned(), month.to_owned());
    let history = |month: &str| Stage::RecentHistory {
        newest_first: -month_index(month).unwrap(),
    };
    // 17:00 UTC is 02:00 KST on 10-31: the current KST month is still 2026-10.
    assert_eq!(
        order,
        vec![
            expect(Stage::Recent, "real_transaction_industrial_trade", "202610"),
            expect(Stage::Recent, "real_transaction_industrial_trade", "202609"),
            expect(Stage::Recent, "real_transaction_industrial_trade", "202608"),
            expect(Stage::Recent, "real_transaction_apartment_trade", "202610"),
            expect(Stage::Recent, "real_transaction_apartment_trade", "202609"),
            expect(Stage::Recent, "real_transaction_apartment_trade", "202608"),
            // Within the recent history a month of every dataset comes before any
            // dataset's older month; the priority only breaks the tie within a month.
            expect(
                history("2026-07"),
                "real_transaction_industrial_trade",
                "202607"
            ),
            expect(
                history("2026-07"),
                "real_transaction_apartment_trade",
                "202607"
            ),
            expect(
                history("2026-06"),
                "real_transaction_industrial_trade",
                "202606"
            ),
            expect(
                history("2026-06"),
                "real_transaction_apartment_trade",
                "202606"
            ),
        ]
    );
}

#[test]
fn the_history_older_than_the_recent_months_goes_by_priority_each_newest_month_first() {
    let mut plan = plan();
    plan.recent_history_months = 4;
    let first_months = [
        ("real_transaction_apartment_trade", "2026-03"),
        ("real_transaction_industrial_trade", "2026-03"),
    ];
    let history: Vec<(Stage, String, String)> = owed(
        &plan,
        &first_months,
        &State::default(),
        "2026-10-30T17:00:00Z",
    )
    .into_iter()
    .filter(|w| w.stage != Stage::Recent)
    .map(|w| (w.stage, w.dataset, yyyymm(w.month)))
    .collect();
    let recent = |month: &str| Stage::RecentHistory {
        newest_first: -month_index(month).unwrap(),
    };
    let expect = |stage, dataset: &str, month: &str| (stage, dataset.to_owned(), month.to_owned());
    assert_eq!(
        history,
        vec![
            expect(
                recent("2026-07"),
                "real_transaction_industrial_trade",
                "202607"
            ),
            expect(
                recent("2026-07"),
                "real_transaction_apartment_trade",
                "202607"
            ),
            expect(
                recent("2026-06"),
                "real_transaction_industrial_trade",
                "202606"
            ),
            expect(
                recent("2026-06"),
                "real_transaction_apartment_trade",
                "202606"
            ),
            // Older than 4 months: the industrial dataset's whole rest first, newest month first.
            expect(
                Stage::Backfill,
                "real_transaction_industrial_trade",
                "202605"
            ),
            expect(
                Stage::Backfill,
                "real_transaction_industrial_trade",
                "202604"
            ),
            expect(
                Stage::Backfill,
                "real_transaction_industrial_trade",
                "202603"
            ),
            expect(
                Stage::Backfill,
                "real_transaction_apartment_trade",
                "202605"
            ),
            expect(
                Stage::Backfill,
                "real_transaction_apartment_trade",
                "202604"
            ),
            expect(
                Stage::Backfill,
                "real_transaction_apartment_trade",
                "202603"
            ),
        ]
    );
}

#[test]
fn the_recent_history_reaches_the_deepest_window_the_document_computes_from() {
    // The lane's first publish waits for these months, and the 공장창고 comparables
    // read 36 months (COMPARABLE_MONTHS, real_transaction_gold_stage.rs).
    assert!(plan().recent_history_months >= 36);
}

#[test]
fn a_completed_month_is_asked_again_on_its_tiers_schedule_and_never_after_the_last_tier() {
    let name = "real_transaction_land_trade";
    let mut state = State::default();
    for month in month_index("2024-01").unwrap()..=month_index("2026-10").unwrap() {
        complete(&mut state, name, &yyyymm(month), "2026-10-30T16:30:00Z");
    }
    complete(&mut state, name, "2026-09", "2026-10-29T16:00:00Z"); // age 1, 25 hours: daily, due
    complete(&mut state, name, "2026-05", "2026-10-27T16:00:00Z"); // age 5, 3 days: weekly, waits
    complete(&mut state, name, "2026-04", "2026-10-22T16:00:00Z"); // age 6, 8 days: due
    complete(&mut state, name, "2025-02", "2026-09-29T16:00:00Z"); // age 20, 31 days: monthly, due
    complete(&mut state, name, "2024-01", "2025-10-01T00:00:00Z"); // age 33: never again
    let due: Vec<(Stage, String)> = owed(
        &plan(),
        &[(name, "2024-01")],
        &state,
        "2026-10-30T17:00:00Z",
    )
    .iter()
    .map(|w| (w.stage, yyyymm(w.month)))
    .collect();
    assert_eq!(
        due,
        vec![
            (Stage::Recent, "202609".to_owned()),
            (Stage::Refresh { tier: 1 }, "202604".to_owned()),
            (Stage::Refresh { tier: 2 }, "202502".to_owned()),
        ]
    );
}

#[test]
fn the_last_tier_reaches_the_latest_measured_cancellation() {
    // Cancellations measured up to 442 days after the contract.
    let plan = plan();
    let last = plan.refresh_tiers.last().unwrap();
    assert!(i64::from(last.max_age_months) * 30 >= 442);
    assert_eq!(
        (
            plan.refresh_tiers[0].max_age_months,
            plan.refresh_tiers[0].every_days
        ),
        (2, 1)
    );
}

#[test]
fn a_month_stored_before_the_check_is_owed_again_at_once_whatever_its_age() {
    let name = "real_transaction_industrial_trade";
    let mut state = State::default();
    for month in month_index("2024-01").unwrap()..=month_index("2026-10").unwrap() {
        complete(&mut state, name, &yyyymm(month), "2026-10-30T16:30:00Z");
    }
    // An old month (age 33, past every tier) stored before the check: its mark has no `verified`.
    let raw =
        r#"{"completed_utc":"2026-10-30T16:30:00Z","checksum_sha256":null,"provider_count":5}"#;
    let old: MonthMark = serde_json::from_str(raw).unwrap();
    assert!(!old.verified);
    state
        .months
        .insert(month_key(name, month_index("2024-01").unwrap()), old);
    let due: Vec<(Stage, String)> = owed(
        &plan(),
        &[(name, "2024-01")],
        &state,
        "2026-10-30T17:00:00Z",
    )
    .iter()
    .map(|w| (w.stage, yyyymm(w.month)))
    .collect();
    assert_eq!(due, vec![(Stage::Recheck, "202401".to_owned())]);
}
