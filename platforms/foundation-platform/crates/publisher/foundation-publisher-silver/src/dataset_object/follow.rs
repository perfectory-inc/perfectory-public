//! The rows a table holds, put on their parcels again when an input that placed them moved (`crate::place_follow`).
//!
//! What a row's parcel is found by is told from the table's own columns (`parcel`), so no Bronze object is read again:
//! the current rows are asked about as rows just read are. A row that stands elsewhere now is appended with nothing but
//! its parcel changed, still of the object it was read from.

use anyhow::Context;
use chrono::{DateTime, Utc};

use super::{has, ObjectDataset, CHANGES, MORE_PARCEL_COLUMNS, PARCEL_COLUMNS, ROWS};
use crate::{
    data_go_kr_file_data_stage::PlaceInputs,
    duckdb_parquet_stage::DuckDbParquetStage,
    place_identity_stage,
    silver_changes::{changed_of, content_columns, current_rows_of, table_key},
};

/// What asking about a table's rows again did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Followed {
    /// The current rows asked about.
    pub checked: u64,
    /// Of them, those that stand on another parcel now, the rows of [`CHANGES`].
    pub moved: u64,
}

impl ObjectDataset {
    /// Leaves [`CHANGES`]: the rows of `current` that stand on another parcel now, or find or lose one.
    ///
    /// `current` is the table's rows as the load shows them after every object of the pass
    /// (`crate::silver_load_pass::PassRows::current`). A row keeps the object and the run it was read from, and is stamped
    /// `at`. No key leaves the table by a follow.
    ///
    /// The resolver's reference tables are on the stage ([`place_identity_stage::load_reference`]).
    ///
    /// # Errors
    /// The folder's rows are placed on no parcel, the table keeps no newest row per key, or a `DuckDB` failure.
    pub fn follow(
        &self,
        stage: &DuckDbParquetStage,
        places: PlaceInputs<'_>,
        current: &str,
        at: DateTime<Utc>,
    ) -> anyhow::Result<Followed> {
        let checked = self.ask_again(stage, current, at)?;
        place_identity_stage::read_served(stage, places.pins, places.title_contract)?;
        let moved = self.moved(stage, current)?;
        Ok(Followed { checked, moved })
    }

    /// Leaves [`ROWS`], the rows of `current` on no parcel, and asks for theirs; how many.
    pub(super) fn ask_again(
        &self,
        stage: &DuckDbParquetStage,
        current: &str,
        at: DateTime<Utc>,
    ) -> anyhow::Result<u64> {
        let connection = stage.connection();
        self.functions_made(connection)?;
        let columns: Vec<_> = self
            .contract
            .columns
            .iter()
            .map(|column| column.name)
            .collect();
        let rows = current_rows_of(stage, self.contract, Some(current), &columns, ROWS, "TRUE")?;
        let unplaced = PARCEL_COLUMNS
            .iter()
            .chain(&MORE_PARCEL_COLUMNS)
            .filter(|name| has(self.contract, name))
            .map(|name| format!("{name} = NULL"))
            .collect::<Vec<_>>()
            .join(", ");
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE {ROWS} AS SELECT {} FROM ({rows}); \
                 UPDATE {ROWS} SET {unplaced}, ingested_at_utc = to_timestamp({});",
                columns.join(", "),
                at.timestamp(),
            ))
            .with_context(|| format!("the rows of {} on no parcel", self.contract.table_name))?;
        let (checked, _) = self.checked(connection, "a follow")?;
        Self::ask_of(stage, || self.tell(connection))?;
        Ok(checked)
    }

    /// Leaves [`CHANGES`]: of [`ROWS`], as [`Self::ask_again`] left them of `current`, those found on another parcel; how
    /// many.
    pub(super) fn moved(&self, stage: &DuckDbParquetStage, current: &str) -> anyhow::Result<u64> {
        self.placed(stage)?;
        let mut compared = table_key(self.contract)?;
        compared.extend(content_columns(self.contract)?);
        changed_of(
            stage,
            self.contract,
            Some(current),
            (ROWS, CHANGES),
            &compared,
            false,
        )
    }
}
