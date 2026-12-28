//! The numbers the `places` index answers: the rows of `gold.place_number`, not of the lane's Gold.
//!
//! A document is one parcel standing today; a number is any PNU that parcel has held. So the index
//! holds more keys than the lane has documents, and changes on days no document does. Both are of
//! one place release: the index is baked from the numbers the commit of the parcel Gold pins.

use anyhow::Context as _;
use lakehouse_domain::{LakehouseTableContract, GOLD_PLACE_NUMBER};
use lakehouse_infrastructure::IcebergRestCatalog;

use super::sections;
use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::by_pnu_serving_pins::{self as pins, parse_snapshot, pins_at, SnapshotPins};

/// The table `lane`'s index section is baked from; `None` for a lane of documents alone.
///
/// It keeps every version of a number's row, so it is given by the contract that says which one is
/// current: [`GOLD_PLACE_NUMBER`] itself is only the shape of those rows.
///
/// # Errors
/// Returns an error when the lane names no section packs.
pub fn table(lane: ByPnuLane) -> anyhow::Result<Option<&'static LakehouseTableContract>> {
    if lane.section_packs()?.index_sections.is_empty() {
        return Ok(None);
    }
    let name = GOLD_PLACE_NUMBER.table_name;
    lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(name.as_str())
        .map(Some)
        .with_context(|| format!("no lakehouse contract for {name}"))
}

/// The snapshot of the numbers the Gold snapshot `gold` of `lane` was built with, by its commit's
/// pins; `None` for a Gold built before it read them.
///
/// # Errors
/// Refuses a Gold snapshot `main` does not hold, and an unreadable catalog.
pub async fn pinned_by(
    catalog: &IcebergRestCatalog,
    lane: ByPnuLane,
    gold: &str,
) -> anyhow::Result<Option<i64>> {
    let table = sections::gold_table(lane).table_name;
    let history = catalog
        .load_main_snapshot_history(table)
        .await?
        .with_context(|| format!("{table} has no snapshot"))?;
    Ok(pins_at(&history, parse_snapshot(gold)?)?
        .get(GOLD_PLACE_NUMBER.table_name.as_str())
        .copied())
}

/// Pins the numbers a publish of `lane` reflects, those of the Gold snapshot `gold`: the next change
/// set of the numbers starts from them. A local rehearsal has no catalog to ask, and pins none.
///
/// Called after the Gold's own pin: a later publish releases the pins older than the live Gold's.
///
/// # Errors
/// Returns an error when the catalog cannot be read or refuses the tag.
pub async fn pin(
    snapshot_pins: &SnapshotPins,
    lane: ByPnuLane,
    gold: &str,
    published_at_utc: &str,
) -> anyhow::Result<()> {
    let (Some(table), SnapshotPins::Catalog(catalog)) = (table(lane)?, snapshot_pins) else {
        return Ok(());
    };
    if let Some(numbers) = pinned_by(catalog, lane, gold).await? {
        pins::pin(
            snapshot_pins,
            lane,
            table.table_name,
            &numbers.to_string(),
            published_at_utc,
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read without the rule, a number that moved to another place is two rows, and one that is gone is still there.
    #[test]
    fn the_index_is_baked_from_the_current_row_of_each_number() -> anyhow::Result<()> {
        let numbers = table(ByPnuLane::Parcel)?.context("the parcel lane has an index")?;
        assert_eq!(numbers.table_name, GOLD_PLACE_NUMBER.table_name);
        assert!(numbers.current_row_latest().is_some());
        assert!(table(ByPnuLane::Building)?.is_none());
        Ok(())
    }
}
