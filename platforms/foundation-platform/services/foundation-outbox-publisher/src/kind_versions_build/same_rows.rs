//! Whether a table whose rows are another's holds the same ones, 시도 by 시도.
use foundation_publisher_silver::place_door::NUMBERS_SOURCE;
use lakehouse_infrastructure::IcebergRestCatalog;

use super::{
    checks::{DeclaredCheck, SAME_ROWS_CHECK},
    *,
};

/// The check of [`KindVersionsStage::same_rows_as`]: reported, never a refusal, since the rows are
/// committed and the next run builds a 시도 that is behind.
pub(super) async fn same_rows(
    catalog: &IcebergRestCatalog,
    table: &str,
    stage: &'static (dyn KindVersionsStage + Sync),
    states: &versions::PartitionStates,
    declared: &[DeclaredCheck],
) -> anyhow::Result<Vec<Value>> {
    let Some(of) = stage.same_rows_as() else {
        return Ok(Vec::new());
    };
    let history = catalog
        .load_main_snapshot_history(
            foundation_publisher_core::lakehouse_catalog::contract_table(of)?,
        )
        .await?
        .unwrap_or_default();
    let (compared, differ) = compare_rows(states, &versions::PartitionStates::of(&history)?);
    let result = json!({
        "table": table, "check": SAME_ROWS_CHECK, "of": of, "compared": compared, "differ": differ,
        "blocking": true, "passed": differ.is_empty(),
    });
    report(table, declared, &result)?;
    Ok(vec![result])
}

/// Of the 시도 `ours` and `theirs` built from the same places, numbers and edition, how many there are and those whose
/// rows or digest sums differ. A 시도 only one of them has built from those says nothing.
pub(super) fn compare_rows(
    ours: &versions::PartitionStates,
    theirs: &versions::PartitionStates,
) -> (usize, Vec<String>) {
    let parcels = |states: &versions::PartitionStates, sido: &str| {
        let from = states.built_from(sido)?;
        Some((
            *from.pins.get(PLACES_SOURCE.as_str())?,
            *from.pins.get(NUMBERS_SOURCE.as_str())?,
            from.served_edition.clone(),
        ))
    };
    let mut compared = 0;
    let mut differ = Vec::new();
    for (sido, mine) in &ours.sidos {
        let Some(other) = theirs.sidos.get(sido) else {
            continue;
        };
        if parcels(ours, sido).is_none() || parcels(ours, sido) != parcels(theirs, sido) {
            continue;
        }
        compared += 1;
        // A 시도 committed before the sums were kept has none: its rows are counted alone.
        let sums_differ = mine.digest_sum.is_some()
            && other.digest_sum.is_some()
            && mine.digest_sum != other.digest_sum;
        if mine.current_records != other.current_records || sums_differ {
            differ.push(sido.clone());
        }
    }
    (compared, differ)
}
