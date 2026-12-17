//! When a versioned table's current table that was never built may be built without the owner's
//! approval (root ADR-0656 §7, coordinator 2026-12-18).
//!
//! Its writer builds it before it reads its rows, so the writer reads only the current table, from its
//! first run on; the build ranks the whole history, so a history over the lakehouse maintenance
//! contract's `current_table_first_fill.max_history_rows` waits for the owner's approved national run
//! (§8).

use lakehouse_domain::LakehouseError;

const MAINTENANCE_CONTRACT: &str =
    include_str!("../../../../infra/lakehouse/contracts/lakehouse-maintenance.contract.json");

/// The contract's `current_table_first_fill.max_history_rows`.
///
/// # Errors
/// The contract does not declare it as a whole number.
pub fn first_fill_max_history_rows() -> Result<u64, LakehouseError> {
    serde_json::from_str::<serde_json::Value>(MAINTENANCE_CONTRACT)
        .ok()
        .and_then(|contract| contract["current_table_first_fill"]["max_history_rows"].as_u64())
        .ok_or_else(|| {
            LakehouseError::InvalidContract(
                "lakehouse-maintenance.contract.json declares no current_table_first_fill.max_history_rows".into(),
            )
        })
}

/// Whether a current table never built may be built from a history of `history_rows` rows.
///
/// `history_rows` is the history's snapshot summary `total-records` (`None` when it records none).
/// Always in a run the owner approved, otherwise only up to [`first_fill_max_history_rows`].
///
/// # Errors
/// As [`first_fill_max_history_rows`].
pub fn may_first_fill(history_rows: Option<u64>, approved: bool) -> Result<bool, LakehouseError> {
    if approved {
        return Ok(true);
    }
    let most = first_fill_max_history_rows()?;
    Ok(history_rows.is_some_and(|rows| rows <= most))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_history_over_the_ceiling_waits_for_the_owner() -> Result<(), LakehouseError> {
        let most = first_fill_max_history_rows()?;
        assert!(may_first_fill(Some(most), false)?);
        assert!(!may_first_fill(Some(most + 1), false)?);
        // The 2026-12-16 OOM's history is over it.
        assert!(!may_first_fill(Some(131_176_973), false)?);
        // A history that records no row count is not guessed at.
        assert!(!may_first_fill(None, false)?);
        assert!(may_first_fill(Some(most + 1), true)?);
        Ok(())
    }
}
