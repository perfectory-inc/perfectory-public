//! The rows a table holds, put on their parcels again after the 법정동 codes changed.
//!
//! What a row's parcel is found by is told from the table's own columns (`parcel`), so no Bronze object is read again:
//! the current rows a change can move are asked about as rows just read are. A row that stands elsewhere now is appended
//! with nothing but its parcel changed, still of the object it was read from.

use anyhow::Context;
use chrono::{DateTime, Utc};

use super::{has, ObjectDataset, CHANGES, MORE_PARCEL_COLUMNS, PARCEL_COLUMNS, ROWS};
use crate::{
    data_go_kr_file_data_stage::{affected_filter, changed_prefixes, PlaceInputs, PlaceLink},
    duckdb_parquet_stage::DuckDbParquetStage,
    place_identity_stage,
    silver_changes::{changed_of, content_columns, current_rows_of, table_key},
};

/// What a follow of the 법정동 code changes did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Followed {
    /// The PNU prefixes that changed, or `None` when every row was asked about.
    pub prefixes: Option<u64>,
    /// The current rows asked about.
    pub checked: u64,
    /// Of them, those that stand on another parcel now, the rows of [`CHANGES`].
    pub moved: u64,
}

impl ObjectDataset {
    /// Leaves [`CHANGES`]: the rows of `current` that the 법정동 code changes since `before` move to another parcel, or
    /// that find one now.
    ///
    /// `current` is the table's rows as the load shows them after every object of the pass
    /// (`crate::silver_load_pass::PassRows::current`), and `before` the snapshot of the code changes its parcels were last
    /// found at: `None` asks about every row. A row keeps the object and the run it was read from, and is stamped `at`.
    /// No key leaves the table by a follow.
    ///
    /// The resolver's reference tables are on the stage ([`place_identity_stage::load_reference`]).
    ///
    /// # Errors
    /// The folder's rows are placed on no parcel, the table keeps no newest row per key, or a `DuckDB` failure.
    pub fn follow(
        &self,
        stage: &DuckDbParquetStage,
        places: PlaceInputs<'_>,
        before: Option<i64>,
        current: &str,
        at: DateTime<Utc>,
    ) -> anyhow::Result<Followed> {
        let prefixes = before
            .map(|before| changed_prefixes(stage, before, places.pins.code_changes))
            .transpose()?
            .flatten();
        let checked = self.ask_again(stage, current, prefixes.is_some(), at)?;
        place_identity_stage::read_served(stage, places.pins, places.title_contract)?;
        let moved = self.moved(stage, current)?;
        Ok(Followed {
            prefixes,
            checked,
            moved,
        })
    }

    /// Leaves [`ROWS`], the rows of `current` a change can move, on no parcel, and asks for theirs; how many.
    pub(super) fn ask_again(
        &self,
        stage: &DuckDbParquetStage,
        current: &str,
        prefixes_known: bool,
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
        // The one rule of which rows a change can move reads a row's 법정동, which not every table of parcels keeps.
        let dong = if has(self.contract, "legal_dong_code") {
            ""
        } else {
            ", left(pnu, 10) AS legal_dong_code"
        };
        let unplaced = PARCEL_COLUMNS
            .iter()
            .chain(&MORE_PARCEL_COLUMNS)
            .filter(|name| has(self.contract, name))
            .map(|name| format!("{name} = NULL"))
            .collect::<Vec<_>>()
            .join(", ");
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE {ROWS} AS \
                 SELECT {} FROM (SELECT *{dong} FROM ({rows})) c WHERE {}; \
                 UPDATE {ROWS} SET {unplaced}, ingested_at_utc = to_timestamp({});",
                columns.join(", "),
                affected_filter(PlaceLink::PlaceIdentity, prefixes_known),
                at.timestamp(),
            ))
            .with_context(|| {
                format!(
                    "the rows of {} a 법정동 code change can move",
                    self.contract.table_name
                )
            })?;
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
