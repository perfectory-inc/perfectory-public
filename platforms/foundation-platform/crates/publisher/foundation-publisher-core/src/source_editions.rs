//! The day of the edition a pinned input holds, as its loads record it.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use lakehouse_infrastructure::{IcebergRestCatalog, IcebergSnapshotSummary, EDITION_KEY};

use crate::lakehouse_catalog::contract_table;

/// The day of the edition each input of `pins` holds. An input whose loads record no edition is not
/// here: no day is guessed.
///
/// # Errors
/// Refuses an input no contract declares, and an unreadable catalog.
pub async fn pinned_editions(
    catalog: &IcebergRestCatalog,
    pins: &BTreeMap<String, i64>,
) -> anyhow::Result<BTreeMap<String, NaiveDate>> {
    let mut editions = BTreeMap::new();
    for (input, pin) in pins {
        let table = contract_table(input)?;
        let recorded = catalog
            .load_recorded_editions(table)
            .await?
            .unwrap_or_default();
        if recorded.is_empty() {
            continue;
        }
        let commits = catalog
            .load_main_snapshot_history(table)
            .await?
            .unwrap_or_default();
        if let Some(day) = edition_at(&commits, *pin, &recorded) {
            editions.insert(input.clone(), day);
        }
    }
    Ok(editions)
}

/// The day of the edition `snapshot` holds: the newest one committed at or before it. When that commit
/// has expired, the table's newest recorded edition, unless a later commit changed rows.
fn edition_at(
    commits: &[IcebergSnapshotSummary],
    snapshot: i64,
    recorded: &BTreeSet<String>,
) -> Option<NaiveDate> {
    let at = commits
        .iter()
        .position(|commit| commit.snapshot_id == snapshot)?;
    let (later, held) = commits.split_at(at);
    let edition = held
        .iter()
        .find_map(|commit| commit.summary.get(EDITION_KEY))
        .or_else(|| {
            let newest_rows = !later.iter().any(IcebergSnapshotSummary::changes_rows);
            newest_rows.then(|| recorded.last()).flatten()
        })?;
    // An edition is named by its dataset and its day: `vworldkr-land-use-plan:20261209`.
    let (_, day) = edition.rsplit_once(':')?;
    NaiveDate::parse_from_str(day, "%Y%m%d").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(snapshot_id: i64, edition: Option<&str>) -> IcebergSnapshotSummary {
        IcebergSnapshotSummary {
            snapshot_id,
            timestamp_ms: None,
            summary: edition
                .map(|edition| (EDITION_KEY.to_owned(), edition.to_owned()))
                .into_iter()
                .collect(),
        }
    }

    #[test]
    fn a_snapshot_whose_edition_is_unknown_has_no_day() {
        let day = |commits: &[IcebergSnapshotSummary], recorded: &[&str]| {
            let recorded = recorded.iter().map(|name| (*name).to_owned()).collect();
            edition_at(commits, 1, &recorded).map(|day| day.to_string())
        };
        let december = Some("2026-12-09".to_owned());
        assert_eq!(day(&[commit(1, Some("plan:20261209"))], &[]), december);
        assert_eq!(day(&[commit(1, Some("plan:latest"))], &[]), None);
        assert_eq!(day(&[commit(1, None)], &[]), None);
        // Its commit expired: the table's own record names its newest rows' edition, no older one's.
        assert_eq!(day(&[commit(1, None)], &["plan:20261209"]), december);
        let later = [commit(2, None), commit(1, None)];
        assert_eq!(day(&later, &["plan:20261209"]), None);
    }
}
