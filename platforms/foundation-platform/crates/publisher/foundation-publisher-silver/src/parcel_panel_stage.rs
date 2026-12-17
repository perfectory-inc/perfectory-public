//! The parcel panel's Gold, once the host Spark job `parcel_panel_silver_to_gold.py` (deleted
//! 2026-12-17).
//!
//! One row per PNU of the served parcel edition, each section a JSON column shaped like the response
//! DTO the parcel document carries (`parcel_by_pnu_serving_export::parcel_document`). The sections:
//!
//! - the six land sections (`zonings_json`, `price_json`, `characteristics_json`,
//!   `forest_ledger_json`, `transfer_history_json`, `land_rights_json` and `land_right_total`): each
//!   as [`crate::land_section_stage`] states and builds it, the one copy each section's own kind build
//!   runs too; a PNU without a section has `[]` for a list and null for an object.
//! - `legal_dong_json`: the name and lowest name the newest `silver.legal_dong_code` gives as
//!   existing (`존재`) to the 법정동 code of the place's latest official PNU: the served PNU's own,
//!   or the one code its place now stands under (`place_id_join::official_pnus_sql`, root ADR-0646
//!   §6 addendum 2026-12-11: the served edition draws the shape, not the label); none when that
//!   code does not exist. Each 시도 a build loads reports how many served parcels it left without
//!   a current name (the acceptance gate [`CURRENT_NAME_GATE`]).
//!
//! The lineage is not read: the rebuild contract holds `silver.parcel_lineage` under
//! `unmeasured_inputs` (`gold-panel-rebuild.contract.json`), so the Spark build this table shadows
//! runs without it (`--no-carry-lineage`) and `lineage_json` and `attached_via_json` are null on
//! every row. Reading it is a decision of its own, measured on this engine.
//!
//! Every row set keys its versions by the PNU, so its current rows are chosen per 시도
//! ([`KindVersionsStage::current_rows_per_region`]): the land use plan alone is 402,659,127 rows
//! (2026-11-22). The documents are written as `DuckDB` writes JSON; the takeover verdict compares
//! them with Spark's as values (root ADR-0564 Revision 2026-11-22 (둘째)), not as bytes.

use std::collections::BTreeMap;
use std::time::Instant;

use anyhow::{bail, ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{LakehouseRowVersions, GOLD_PARCEL_PANEL};

use crate::duckdb_parquet_stage::with_contract_columns;
use crate::kind_versions_stage::{
    elapsed, fill, is_plain, KindVersionsStage, RowSet, CODE_CHANGE_SOURCE, PARCEL_SOURCE,
    PLACE_IDS,
};
use crate::land_section_stage::{
    drop_views, fills, land_section_row_sets, prepare_zone_anchors, validate,
    CHARACTERISTIC_SOURCE, FOREST_SOURCE, LAND_RIGHT_SOURCE, LAND_SECTIONS, MOVED_ANCHOR_PNUS_SQL,
    PRICE_SOURCE, TRANSFER_SOURCE, ZONE_CODE_SOURCE, ZONING_SOURCE,
};
use crate::legal_dong_code_snapshot_stage::EXISTS;
use crate::parcel_nearby_stage::Source;
use crate::place_id_join::{official_pnus_sql, BRIDGE_SOURCE};

/// The 법정동 code list whose newest snapshot names a PNU's 동·리.
pub const LEGAL_DONG_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.table_name;

/// The 법정동 codes a prepared table may hold: about 20,000 exist at a time.
// acceptance-gates: what a prepared table may hold in memory, not a bound on data.
const LEGAL_DONG_BOUND: i64 = 1_000_000;

/// The parcel panel.
#[derive(Clone, Copy, Debug)]
pub struct ParcelPanel {
    /// What the rules are; part of the build's code version.
    pub rules_version: &'static str,
}

/// The parcel panel as the scheduled rebuild builds it (`parcel_panel_silver_to_gold.py`).
pub const PANEL: ParcelPanel = ParcelPanel {
    rules_version: "parcel-panel-duckdb-v1",
};

/// The acceptance gate of the served parcels a build leaves without a current 법정동 name.
///
/// Root ADR-0646 §6 addendum 2026-12-11: a code change the bridge does not carry yet, said where the
/// parcel profile is built and not by a person whose screen showed a raw code.
pub const CURRENT_NAME_GATE: &str = "served_parcel_current_name";

/// The latest official PNU of each PNU whose place stands under another code now.
///
/// From the place-id bridge (`place_id_join::official_pnus_sql`): `@official@` is that read.
const RELABELS_SQL: &str = "CREATE OR REPLACE TABLE relabels@suffix@ AS @official@;";

/// Per 시도 of the loaded served parcels: how many, how many are relabelled, how many are unnamed.
///
/// Relabelled parcels take another code's name; unnamed ones find no current name.
const CURRENT_NAME_SQL: &str = "\
SELECT substr(s.pnu, 1, 2) AS sido, count(*) AS served, count(r.pnu) AS relabelled, \
  count(*) FILTER (WHERE names.code IS NULL) AS unnamed \
FROM (SELECT DISTINCT pnu FROM served) s LEFT JOIN relabels r ON r.pnu = s.pnu \
LEFT JOIN legal_dong_names names ON substr(coalesce(r.official_pnu, s.pnu), 1, 10) = names.code \
GROUP BY 1 ORDER BY 1";

/// The legal dong names of the newest code list, as a parcel's section: the code, and its name and
/// lowest name (`null` when the list has none) as `{name, lowest_name}`.
const LEGAL_DONG_SQL: &str = "\
CREATE OR REPLACE TABLE legal_dong_names@suffix@ AS \
SELECT region_cd AS code, to_json({'name': name, 'lowest_name': lowest_name})::VARCHAR AS legal_dong_json \
FROM (SELECT region_cd, \
        CASE WHEN trim(full_name, ' ') = '' THEN NULL ELSE trim(full_name, ' ') END AS name, \
        CASE WHEN trim(lowest_name, ' ') = '' THEN NULL ELSE trim(lowest_name, ' ') END AS lowest_name \
      FROM @names@ WHERE snapshot_date = (SELECT max(snapshot_date) FROM @names@) AND status = '@exists@') \
WHERE name IS NOT NULL;";

/// The documents of `targets` (or every served PNU), one row each, inserted into `built`: the
/// statement's tail after the six sections' CTEs ([`document_sql`]).
const PROFILE_SQL: &str = "\
@sections@, \
served_doc AS (SELECT DISTINCT pnu FROM served WHERE @targets@), \
documents AS ( \
  SELECT s.pnu, CAST(NULL AS VARCHAR) AS kind, CAST(NULL AS BIGINT) AS area_m2, \
    coalesce(zonings_doc.zonings_json, '[]') AS zonings_json, price_doc.price_json, \
    characteristics_doc.characteristics_json, forest_doc.forest_ledger_json, \
    coalesce(transfer_doc.transfer_history_json, '[]') AS transfer_history_json, \
    coalesce(rights_doc.land_rights_json, '[]') AS land_rights_json, \
    CAST(coalesce(rights_doc.land_right_total, 0) AS BIGINT) AS land_right_total, \
    CAST(NULL AS VARCHAR) AS lineage_json, CAST(NULL AS VARCHAR) AS attached_via_json, \
    names.legal_dong_json, places.place_id \
  FROM served_doc s \
  LEFT JOIN zonings_doc USING (pnu) LEFT JOIN price_doc USING (pnu) \
  LEFT JOIN characteristics_doc USING (pnu) LEFT JOIN forest_doc USING (pnu) \
  LEFT JOIN transfer_doc USING (pnu) LEFT JOIN rights_doc USING (pnu) \
  LEFT JOIN @place_ids@ places ON places.pnu = s.pnu \
  LEFT JOIN relabels r ON r.pnu = s.pnu \
  LEFT JOIN legal_dong_names names ON substr(coalesce(r.official_pnu, s.pnu), 1, 10) = names.code) \
SELECT @columns@, @digest@ AS row_digest, '@source_snapshot_id@' AS source_snapshot_id, \
  '@published_at_utc@' AS published_at_utc \
FROM documents";

/// The PNUs a partial run rebuilds beside those whose rows or served parcel differ
/// ([`KindVersionsStage::changed_keys_sql`]): the parcels zoned by a zone code whose anchor moved,
/// the served parcels of a 법정동 whose name moved, and the PNUs whose latest official PNU moved or
/// whose official code's name moved, on either side. It reads the two sides'
/// spools nationally (`@dir@`) and the lookups `prepare` left for both; `@anchors@`, `@names@` and
/// `@relabels@` are each lookup's keys that moved ([`crate::row_fold::changed_keys_sql`]).
const CHANGED_KEYS_SQL: &str = "\
WITH moved_anchors AS (@anchors@), moved_names AS (@names@), moved_relabels AS (@relabels@) \
SELECT pnu FROM moved_relabels \
UNION ALL SELECT pnu FROM relabels WHERE substr(official_pnu, 1, 10) IN (SELECT code FROM moved_names) \
UNION ALL SELECT pnu FROM relabels_old WHERE substr(official_pnu, 1, 10) IN (SELECT code FROM moved_names) \
UNION ALL @moved_anchor_pnus@ \
UNION ALL SELECT pnu FROM read_parquet('@dir@/served/*/*.parquet', hive_partitioning = false) \
  WHERE substr(pnu, 1, 10) IN (SELECT code FROM moved_names) \
UNION ALL SELECT pnu FROM read_parquet('@dir@/served_old/*/*.parquet', hive_partitioning = false) \
  WHERE substr(pnu, 1, 10) IN (SELECT code FROM moved_names)";

/// The profile's document statement: the six sections' CTEs, then [`PROFILE_SQL`].
fn document_sql() -> String {
    let sections = LAND_SECTIONS
        .iter()
        .map(|section| section.ctes)
        .collect::<Vec<_>>()
        .join(", ");
    // The resolver's columns are not the statement's: `fill_place_units` fills them after the build.
    let columns = content_columns()
        .into_iter()
        .chain(["row_digest", "source_snapshot_id", "published_at_utc"])
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO built ({columns}) WITH {}",
        PROFILE_SQL.replace("@sections@", &sections)
    )
}

/// The `row_digest` of a built row.
///
/// The SHA-256 of `to_json` of every content column of `gold.parcel_panel` (all but the digest and
/// the two per-commit stamps), so a content column the contract gains is in it without a change here.
#[must_use]
pub fn row_digest_sql() -> String {
    let fields = content_columns()
        .iter()
        .map(|column| format!("'{column}': {column}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("sha256(to_json({{{fields}}})::VARCHAR)")
}

/// The content columns of `gold.parcel_panel`, in its order.
fn content_columns() -> Vec<&'static str> {
    GOLD_PARCEL_PANEL
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| {
            !["row_digest", "source_snapshot_id", "published_at_utc"].contains(name)
                && !lakehouse_domain::PLACE_RESOLVER_COLUMNS.contains(name)
        })
        .collect()
}

impl KindVersionsStage for ParcelPanel {
    fn section_column(&self) -> &'static str {
        "zonings_json"
    }

    fn inputs(&self) -> Vec<&'static str> {
        vec![
            PARCEL_SOURCE.as_str(),
            ZONING_SOURCE.as_str(),
            ZONE_CODE_SOURCE.as_str(),
            PRICE_SOURCE.as_str(),
            CHARACTERISTIC_SOURCE.as_str(),
            FOREST_SOURCE.as_str(),
            TRANSFER_SOURCE.as_str(),
            LAND_RIGHT_SOURCE.as_str(),
            CODE_CHANGE_SOURCE.as_str(),
            LEGAL_DONG_SOURCE.as_str(),
            BRIDGE_SOURCE.as_str(),
        ]
    }

    fn current_rows_per_region(&self) -> bool {
        true
    }

    fn changed_keys_sql(&self) -> Option<String> {
        let moved = |key: &str, lookup: &str| {
            crate::row_fold::changed_keys_sql(&[key], lookup, &format!("{lookup}_old"))
        };
        Some(fill(
            CHANGED_KEYS_SQL,
            &[
                ("anchors", &moved("zone_code", "zone_anchors")),
                ("names", &moved("code", "legal_dong_names")),
                ("relabels", &moved("pnu", "relabels")),
                ("moved_anchor_pnus", MOVED_ANCHOR_PNUS_SQL),
            ],
        ))
    }

    fn row_sets(&self) -> Vec<RowSet> {
        land_section_row_sets()
    }

    fn carries_place_id(&self) -> bool {
        true
    }

    fn prepare(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        suffix: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        let mut read_millis = BTreeMap::new();

        // The zone codes' anchors, walked here: the list is a few thousand codes.
        read_millis.insert(
            ZONE_CODE_SOURCE.to_string(),
            prepare_zone_anchors(connection, source, suffix)?,
        );

        // The newest code list's names, by code.
        let at = Instant::now();
        let contract = lakehouse_domain::industrial_complex_lakehouse_contracts()
            .iter()
            .find(|contract| contract.table_name == LEGAL_DONG_SOURCE)
            .with_context(|| format!("no lakehouse contract for {LEGAL_DONG_SOURCE}"))?;
        // A snapshot that predates the lowest name reads it as NULL.
        let names = with_contract_columns(
            connection,
            contract,
            &source.of(LEGAL_DONG_SOURCE.as_str())?,
        )?;
        connection.execute_batch(&fill(
            LEGAL_DONG_SQL,
            &[("suffix", suffix), ("names", &names), ("exists", EXISTS)],
        ))?;
        let held: i64 = connection.query_row(
            &format!("SELECT count(*) FROM legal_dong_names{suffix}"),
            [],
            |row| row.get(0),
        )?;
        ensure!(
            held <= LEGAL_DONG_BOUND,
            "{LEGAL_DONG_SOURCE}'s newest snapshot names {held} codes, more than the \
             {LEGAL_DONG_BOUND} a prepared table may hold"
        );
        read_millis.insert(LEGAL_DONG_SOURCE.to_string(), elapsed(at));

        // The latest official PNU of each PNU whose place stands under another code now.
        let at = Instant::now();
        connection.execute_batch(&fill(
            RELABELS_SQL,
            &[
                ("suffix", suffix),
                ("official", &official_pnus_sql(connection, source, "TRUE")?),
            ],
        ))?;
        read_millis.insert(BRIDGE_SOURCE.to_string(), elapsed(at));
        Ok(read_millis)
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        let columns = GOLD_PARCEL_PANEL
            .columns
            .iter()
            .map(|column| {
                let sql_type = match column.logical_type {
                    "string" => "VARCHAR",
                    "long" => "BIGINT",
                    other => bail!("gold.parcel_panel's {} is a {other}", column.name),
                };
                Ok(format!("{} {sql_type}", column.name))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE built ({});",
            columns.join(", ")
        ))?;
        Ok(())
    }

    fn build(
        &self,
        connection: &Connection,
        all: bool,
        source_snapshot_id: &str,
        published_at_utc: &str,
    ) -> anyhow::Result<()> {
        ensure!(
            is_plain(source_snapshot_id) && is_plain(published_at_utc),
            "the stamps {source_snapshot_id:?} and {published_at_utc:?} are not plain ids"
        );
        let targets = if all {
            "TRUE"
        } else {
            "pnu IN (SELECT pnu FROM targets)"
        };
        validate(connection, &LAND_SECTIONS, targets)?;
        let columns = content_columns().join(", ");
        let digest = row_digest_sql();
        let filled = fills(targets);
        let mut values: Vec<(&str, &str)> = filled
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        values.extend([
            ("columns", columns.as_str()),
            ("digest", digest.as_str()),
            ("place_ids", PLACE_IDS),
            ("source_snapshot_id", source_snapshot_id),
            ("published_at_utc", published_at_utc),
        ]);
        let at = Instant::now();
        connection
            .execute_batch(&fill(&document_sql(), &values))
            .map_err(|error| {
                anyhow::anyhow!(
                    "DuckDB refused the parcel panel's document statement after {} ms: {error}",
                    elapsed(at)
                )
            })?;
        drop_views(connection, &LAND_SECTIONS)?;
        judge_current_names(connection)
    }
}

/// Reports per 시도 how many served parcels the build leaves without a current 법정동 name.
///
/// The acceptance gate [`CURRENT_NAME_GATE`] on the parcel profile: a WARN, the documents served
/// as built. It counts every served parcel of the 시도, not only the keys a
/// partial run rebuilds.
///
/// # Errors
/// The count cannot be read, the gate's bound is unreadable, or the verdict is not reported.
#[allow(clippy::cast_precision_loss)] // parcel counts far below 2^52
fn judge_current_names(connection: &Connection) -> anyhow::Result<()> {
    let LakehouseRowVersions::Replaced {
        twin: Some(table), ..
    } = GOLD_PARCEL_PANEL.row_versions
    else {
        bail!("gold.parcel_panel names no versions table to report its gate on");
    };
    let bound = foundation_publisher_core::acceptance_gates::threshold(
        CURRENT_NAME_GATE,
        "unnamed_parcels",
    )?;
    let mut statement = connection.prepare(CURRENT_NAME_SQL)?;
    let counts: Vec<(String, i64, i64, i64)> = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
    for (sido, served, relabelled, unnamed) in counts {
        foundation_publisher_core::pipes::gate_verdict(
            CURRENT_NAME_GATE,
            table,
            bound.admits(unnamed as f64),
            [
                ("sido".to_owned(), serde_json::json!(sido)),
                ("served".to_owned(), serde_json::json!(served)),
                ("relabelled".to_owned(), serde_json::json!(relabelled)),
                ("unnamed".to_owned(), serde_json::json!(unnamed)),
                ("bound".to_owned(), serde_json::json!(bound.to_string())),
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
