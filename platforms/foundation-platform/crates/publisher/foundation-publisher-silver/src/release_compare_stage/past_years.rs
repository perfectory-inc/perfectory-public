//! Whether a release tells the past years as the table's current rows do.
//!
//! A row holds its year and the prices of the years before it, in columns the provider names by number
//! alone. Between two vintages every column moves by a year, so a shared year read from another column shows as two
//! prices that differ.
//!
//! Both sides keep the number their file gives, so a parcel whose 법정동 was renumbered between two vintages shares no
//! number with itself. Those are compared by the number in force ([`PastYears::add_renumbered`]), which also shows a
//! wrong renumbering: it would set one parcel's prices beside another's.

use anyhow::{ensure, Context};
use foundation_publisher_core::{acceptance_gates, pipes};
use lakehouse_domain::LakehouseTableContract;
use serde_json::json;

use crate::duckdb_parquet_stage::DuckDbParquetStage;

/// The gate that holds a table's release to the years it shares with the table.
pub const PAST_YEARS_GATE: &str = "silver_past_years_agree";
const YEAR: &str = "base_year";
/// The price columns, one year before [`YEAR`] first.
const PRICES: [&str; 4] = [
    "price_per_m2_1_year_before",
    "price_per_m2_2_years_before",
    "price_per_m2_3_years_before",
    "price_per_m2_4_years_before",
];

/// The parcel-years both sides price, and those whose prices differ, over every compare bucket.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PastYears {
    /// Parcel-years with a price on both sides.
    pub shared: u64,
    /// Those priced differently.
    pub differing: u64,
}

impl PastYears {
    /// Adds one bucket: `release` holds its rows alone, `main` is every row of the table.
    ///
    /// # Errors
    /// The table keeps no newest row per key, or `DuckDB` fails.
    pub fn add_bucket(
        &mut self,
        stage: &DuckDbParquetStage,
        contract: &LakehouseTableContract,
        release: &str,
        main: &str,
        in_bucket: &str,
    ) -> anyhow::Result<()> {
        let latest = contract
            .current_row_latest()
            .context("a compared table keeps a newest row per key")?;
        let columns: Vec<&str> = ["pnu", YEAR].into_iter().chain(PRICES).collect();
        let current = latest.current_rows_sql(
            &format!("(SELECT * FROM {main} WHERE {in_bucket}) held"),
            &columns,
            "TRUE",
        );
        self.add(stage, &format!("({current})"), release, "n.pnu = h.pnu")
    }

    /// Adds the parcels the two sides number differently, once for the whole table: a parcel of a renumbered 법정동 is
    /// in another bucket on each side. `codes` holds each 법정동 code and its code in force.
    ///
    /// # Errors
    /// The table keeps no newest row per key, or `DuckDB` fails.
    pub fn add_renumbered(
        &mut self,
        stage: &DuckDbParquetStage,
        contract: &LakehouseTableContract,
        release: &str,
        main: &str,
        codes: &str,
    ) -> anyhow::Result<()> {
        let latest = contract
            .current_row_latest()
            .context("a compared table keeps a newest row per key")?;
        let columns: Vec<&str> = ["pnu", YEAR].into_iter().chain(PRICES).collect();
        let current = latest.current_rows_sql(
            &format!(
                "(SELECT * FROM {main} WHERE left(pnu, 10) IN (SELECT code FROM py_renumbered)) held"
            ),
            &columns,
            "TRUE",
        );
        let prices = PRICES.join(", ");
        stage.connection().execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE py_moves AS \
               SELECT code, current_code FROM {codes} WHERE current_code <> code; \
             CREATE OR REPLACE TEMP TABLE py_renumbered AS \
               SELECT code FROM py_moves UNION SELECT current_code FROM py_moves; \
             CREATE OR REPLACE TEMP TABLE py_held AS \
               SELECT coalesce(m.current_code || substr(r.pnu, 11), r.pnu) AS now, r.* \
               FROM ({current}) r LEFT JOIN py_moves m ON m.code = left(r.pnu, 10); \
             CREATE OR REPLACE TEMP TABLE py_new AS \
               SELECT coalesce(m.current_code || substr(r.pnu, 11), r.pnu) AS now, r.pnu, r.{YEAR}, {prices} \
               FROM (SELECT * FROM {release} WHERE left(pnu, 10) IN (SELECT code FROM py_renumbered)) r \
               LEFT JOIN py_moves m ON m.code = left(r.pnu, 10);"
        ))?;
        self.add(
            stage,
            "py_held",
            "py_new",
            "n.now = h.now AND n.pnu <> h.pnu",
        )?;
        stage.connection().execute_batch(
            "DROP TABLE py_held; DROP TABLE py_new; DROP TABLE py_renumbered; DROP TABLE py_moves;",
        )?;
        Ok(())
    }

    /// Adds the years the rows of `held` and `release` share where `same` holds one parcel's two rows.
    fn add(
        &mut self,
        stage: &DuckDbParquetStage,
        held: &str,
        release: &str,
        same: &str,
    ) -> anyhow::Result<()> {
        let prices = PRICES.join(", ");
        // `ago` counts from the table's year; the same year stands further back in a later release.
        let (shared, differing): (i64, i64) = stage.connection().query_row(
            &format!(
                "SELECT count(*), count(*) FILTER (WHERE held_price <> new_price) FROM ( \
                   SELECT h.prices[ago] AS held_price, n.prices[ago + n.{YEAR} - h.{YEAR}] AS new_price \
                   FROM (SELECT *, [{prices}] AS prices FROM {held}) h \
                   JOIN (SELECT *, [{prices}] AS prices FROM {release}) n \
                     ON {same} AND n.{YEAR} >= h.{YEAR} \
                   CROSS JOIN range(1, {end}) years(ago) \
                 ) WHERE held_price > 0 AND new_price > 0",
                end = PRICES.len() + 1
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        self.shared += u64::try_from(shared)?;
        self.differing += u64::try_from(differing)?;
        Ok(())
    }

    /// Refuses a release that prices more of the shared years differently than the gate admits.
    ///
    /// # Errors
    /// The share is past the gate's bound, or the list names no bound for the table.
    #[allow(clippy::cast_precision_loss)] // counts far below 2^52
    pub fn check(&self, table: &str) -> anyhow::Result<()> {
        let bound = acceptance_gates::threshold_for(PAST_YEARS_GATE, table)?;
        let share = self.differing as f64 / self.shared.max(1) as f64;
        let kept = bound.admits(share);
        pipes::gate_verdict(
            PAST_YEARS_GATE,
            table,
            kept,
            [
                ("shared_years".to_owned(), json!(self.shared)),
                ("differing_years".to_owned(), json!(self.differing)),
                ("differing_share".to_owned(), json!(share)),
                ("bound".to_owned(), json!(bound.to_string())),
            ],
        )?;
        ensure!(
            kept,
            "refusing the release of {table}: {} of the {} parcel-years it shares with the table have \
             another price (the acceptance gate {PAST_YEARS_GATE} admits a share {bound}); did the \
             provider move its columns?",
            self.differing,
            self.shared
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests;
