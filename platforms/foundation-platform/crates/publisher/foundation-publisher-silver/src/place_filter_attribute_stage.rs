//! The places' filter attributes, `gold.place_filter_attribute`, in `DuckDB` (root ADR-0655 E1).
//!
//! One row per served PNU the place-id bridge places (`place_id_join`), with the columns the filter
//! catalog names (`lakehouse_domain::GOLD_PLACE_FILTER_ATTRIBUTE`, held equal to the catalog by its
//! test). Each is read from a Gold at its head by its contract's current rows:
//!
//! - `jimok`, `area`, `zone`, `price`: the parcel profile's land sections. `jimok` is the code
//!   `config/land-categories.contract.json` gives the 토지특성 category's legal name; `area` the
//!   토지특성 area (㎡); `zone` the lowest zone code the 용도지역 section includes (inclusion `1`);
//!   `price` the newest 개별공시지가 (원/㎡).
//! - `has_building`: the building profile names a title on the parcel (a row of unlinked units
//!   alone is no building).
//! - `last_trade_ym`: the newest contract month (`YYYYMM`) of the parcel's own 실거래 deals that
//!   are not cancelled and are placed on the parcel at or above the 실거래 contract's
//!   `precision_bar` ([`confirmed_deal_sql`]).
//!
//! The shared driver cuts the table by 시도 and appends the parcels whose digest moved.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use anyhow::{bail, ensure, Context};
use duckdb::Connection;
use lakehouse_domain::GOLD_PLACE_FILTER_ATTRIBUTE;
use serde_json::Value;

use crate::kind_versions_stage::{
    elapsed, fill, is_plain, KindVersionsStage, RowSet, CODE_CHANGE_SOURCE, PARCEL_SOURCE,
    PLACE_IDS,
};
use crate::parcel_nearby_stage::Source;
use crate::place_id_join::BRIDGE_SOURCE;
use crate::real_transaction_placement_stage::{
    enabled_levels, measured_datasets, INFERRED_GRADES, MAIN_LOT_GROUP, MAIN_LOT_GROUP_BELOW_BAR,
};

/// The table the build appends to.
pub const TABLE: lakehouse_domain::TableName = GOLD_PLACE_FILTER_ATTRIBUTE.table_name;
/// The parcel profile: the land sections.
pub const PROFILE_SOURCE: &str = "gold.parcel_profile";
/// The building profile: the titles on a parcel.
pub const BUILDING_SOURCE: &str = "gold.building_profile";
/// The 실거래 Gold: each parcel's deals.
pub const TRADE_SOURCE: &str = "gold.parcel_real_transaction";

/// The one table of 지목: a category's legal name and its code.
const LAND_CATEGORIES: &str = include_str!("../../../../config/land-categories.contract.json");
/// The 실거래 contract: its `place_inference` holds the precision bar.
const RT_CONTRACT: &str =
    include_str!("../../../../infra/lakehouse/contracts/rt-molit-real-transaction.contract.json");

/// The documents of `targets` (or every served PNU the bridge places), one row each, inserted into
/// `built`. An empty row set loads its columns as text, so each is cast to its type.
const ATTRIBUTES_SQL: &str = "\
INSERT INTO built (@columns@, row_digest, source_snapshot_id, published_at_utc) \
WITH profile AS ( \
  SELECT pnu, max(jimok) AS jimok, max(CAST(area AS DOUBLE)) AS area, min(zone) AS zone, \
    max(CAST(price AS BIGINT)) AS price \
  FROM profiles WHERE @targets@ GROUP BY pnu), \
building AS ( \
  SELECT pnu, bool_or(CAST(titled AS BOOLEAN)) AS has_building \
  FROM buildings WHERE @targets@ GROUP BY pnu), \
trade AS ( \
  SELECT pnu, max(last_trade_ym) AS last_trade_ym FROM trades WHERE @targets@ GROUP BY pnu), \
attributes AS ( \
  SELECT s.pnu, places.place_id, profile.jimok, profile.area, profile.zone, profile.price, \
    trade.last_trade_ym, coalesce(building.has_building, false) AS has_building \
  FROM (SELECT DISTINCT pnu FROM served WHERE @targets@) s \
  JOIN @place_ids@ places ON places.pnu = s.pnu AND places.place_id IS NOT NULL \
  LEFT JOIN profile ON profile.pnu = s.pnu \
  LEFT JOIN building ON building.pnu = s.pnu \
  LEFT JOIN trade ON trade.pnu = s.pnu) \
SELECT @columns@, @digest@ AS row_digest, '@source_snapshot_id@' AS source_snapshot_id, \
  '@published_at_utc@' AS published_at_utc \
FROM attributes";

/// The places' filter attributes.
#[derive(Clone, Copy, Debug)]
pub struct PlaceFilterAttributes;

/// The one stage of the places' filter attributes.
pub const PLACE_FILTER_ATTRIBUTES: PlaceFilterAttributes = PlaceFilterAttributes;

/// A text as a SQL literal.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The content columns of the table, in its order: all but the resolver's, the digest and the stamps.
fn content_columns() -> Vec<&'static str> {
    GOLD_PLACE_FILTER_ATTRIBUTE
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| {
            !["row_digest", "source_snapshot_id", "published_at_utc"].contains(name)
                && !lakehouse_domain::PLACE_RESOLVER_COLUMNS.contains(name)
        })
        .collect()
}

/// The `row_digest` of a built row: the SHA-256 of `to_json` of every content column.
fn row_digest_sql() -> String {
    let fields = content_columns()
        .iter()
        .map(|column| format!("'{column}': {column}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("sha256(to_json({{{fields}}})::VARCHAR)")
}

/// The 지목 code of a 토지특성 category, `name` a text expression: the legal name's code in
/// `config/land-categories.contract.json` (a stored value is always the legal name), else null.
///
/// # Errors
/// The contract is not JSON or names no category.
fn jimok_sql(name: &str) -> anyhow::Result<String> {
    let contract: Value =
        serde_json::from_str(LAND_CATEGORIES).context("land-categories.contract.json")?;
    let branches = contract["categories"]
        .as_array()
        .into_iter()
        .flatten()
        .map(
            |category| match (category["name"].as_str(), category["code"].as_str()) {
                (Some(legal), Some(code)) => {
                    Ok(format!("WHEN {} THEN {}", quoted(legal), quoted(code)))
                }
                _ => bail!("land-categories.contract.json holds a category without name and code"),
            },
        )
        .collect::<anyhow::Result<Vec<_>>>()?;
    ensure!(
        !branches.is_empty(),
        "land-categories.contract.json names no category"
    );
    Ok(format!("CASE trim({name}) {} END", branches.join(" ")))
}

/// Whether a deal of a 실거래 document (`deal`, a struct of its `dataset_slug` and
/// `place_identity_grade`) is placed on its parcel at or above the contract's `precision_bar`.
///
/// A deal its address placed is: only a masked lot is inferred. An inferred deal is when its grade
/// is a level the bar enables for its dataset (`enabled_levels`, the placement's one reading of the
/// bar). A 본번 group grade never is: it claims the group, not the parcel (root ADR-0405).
///
/// # Errors
/// A malformed `place_inference`.
pub fn confirmed_deal_sql(inference: &Value) -> anyhow::Result<String> {
    let groups = [MAIN_LOT_GROUP, MAIN_LOT_GROUP_BELOW_BAR];
    let inferred = INFERRED_GRADES
        .iter()
        .chain(&groups)
        .map(|grade| quoted(grade))
        .collect::<Vec<_>>()
        .join(", ");
    let mut confirmed = Vec::new();
    for dataset in measured_datasets(inference) {
        for level in enabled_levels(inference, &dataset)? {
            if !groups.contains(&level.grade.as_str()) {
                confirmed.push(quoted(&format!("{dataset}:{}", level.grade)));
            }
        }
    }
    let by_level = if confirmed.is_empty() {
        "false".to_owned()
    } else {
        format!(
            "deal.dataset_slug || ':' || deal.place_identity_grade IN ({})",
            confirmed.join(", ")
        )
    };
    Ok(format!(
        "(coalesce(deal.place_identity_grade NOT IN ({inferred}), false) OR coalesce({by_level}, false))"
    ))
}

/// The newest month (`YYYYMM`) of the confirmed, uncancelled deals of a 실거래 document `document`.
///
/// # Errors
/// A malformed `place_inference`.
fn last_trade_sql(document: &str, inference: &Value) -> anyhow::Result<String> {
    Ok(format!(
        "list_max(list_transform(list_filter(from_json(json_extract({document}, '$.transactions'), \
         '[{{\"dataset_slug\":\"VARCHAR\",\"deal_date\":\"VARCHAR\",\"cancelled\":\"BOOLEAN\",\
         \"place_identity_grade\":\"VARCHAR\"}}]'), \
         lambda deal: deal.deal_date IS NOT NULL AND NOT coalesce(deal.cancelled, false) AND {}), \
         lambda deal: replace(left(deal.deal_date, 7), '-', '')))",
        confirmed_deal_sql(inference)?
    ))
}

/// The 실거래 contract's `place_inference`, read once.
fn inference() -> anyhow::Result<&'static Value> {
    static INFERENCE: OnceLock<Option<Value>> = OnceLock::new();
    INFERENCE
        .get_or_init(|| {
            serde_json::from_str::<Value>(RT_CONTRACT)
                .ok()
                .map(|contract| contract["place_inference"].clone())
        })
        .as_ref()
        .context("rt-molit-real-transaction.contract.json is not JSON")
}

/// One row set: a Gold's current rows, each read as the expressions `columns` over it (`m`).
fn row_set(
    name: &'static str,
    source: &'static str,
    reads: &[&'static str],
    columns: Vec<(String, &'static str)>,
) -> RowSet {
    RowSet {
        name,
        source,
        pnu: "pnu",
        reads: reads.to_vec(),
        columns,
        joins: Vec::new(),
        prepared: false,
        distinct: false,
    }
}

impl PlaceFilterAttributes {
    /// The row sets, or why the contracts they are rendered from cannot be read.
    fn rendered_row_sets() -> anyhow::Result<Vec<RowSet>> {
        Ok(vec![
            row_set(
                "profiles",
                PROFILE_SOURCE,
                &["characteristics_json", "zonings_json", "price_json"],
                vec![
                    (
                        jimok_sql(
                            "json_extract_string(m.characteristics_json, '$.land_category')",
                        )?,
                        "jimok",
                    ),
                    (
                        "CAST(json_extract_string(m.characteristics_json, '$.area_m2') AS DOUBLE)"
                            .to_owned(),
                        "area",
                    ),
                    (
                        "list_min(list_transform(list_filter(from_json(m.zonings_json, \
                         '[{\"zone_code\":\"VARCHAR\",\"inclusion_code\":\"VARCHAR\"}]'), \
                         lambda z: z.inclusion_code = '1'), lambda z: z.zone_code))"
                            .to_owned(),
                        "zone",
                    ),
                    (
                        "CAST(json_extract_string(m.price_json, '$.price_per_m2') AS BIGINT)"
                            .to_owned(),
                        "price",
                    ),
                ],
            ),
            row_set(
                "buildings",
                BUILDING_SOURCE,
                &["buildings_json"],
                vec![(
                    "coalesce(json_array_length(m.buildings_json), 0) > 0".to_owned(),
                    "titled",
                )],
            ),
            row_set(
                "trades",
                TRADE_SOURCE,
                &["real_transaction_json"],
                vec![(
                    last_trade_sql("m.real_transaction_json", inference()?)?,
                    "last_trade_ym",
                )],
            ),
        ])
    }
}

impl KindVersionsStage for PlaceFilterAttributes {
    fn section_column(&self) -> &'static str {
        "place_id"
    }

    fn inputs(&self) -> Vec<&'static str> {
        vec![
            PARCEL_SOURCE.as_str(),
            PROFILE_SOURCE,
            BUILDING_SOURCE,
            TRADE_SOURCE,
            CODE_CHANGE_SOURCE.as_str(),
            BRIDGE_SOURCE.as_str(),
        ]
    }

    /// The contracts they are rendered from are compiled in; [`KindVersionsStage::prepare`], which
    /// the spool runs before it reads them, refuses contracts they cannot be rendered from.
    fn row_sets(&self) -> Vec<RowSet> {
        Self::rendered_row_sets().unwrap_or_default()
    }

    fn carries_place_id(&self) -> bool {
        true
    }

    fn prepare(
        &self,
        _connection: &Connection,
        _source: &Source<'_>,
        _suffix: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        Self::rendered_row_sets()?;
        Ok(BTreeMap::new())
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        let columns = GOLD_PLACE_FILTER_ATTRIBUTE
            .columns
            .iter()
            .map(|column| {
                let sql_type = match column.logical_type {
                    "string" => "VARCHAR",
                    "long" => "BIGINT",
                    "double" => "DOUBLE",
                    "boolean" => "BOOLEAN",
                    other => bail!("{TABLE}'s {} is a {other}", column.name),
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
        let columns = content_columns().join(", ");
        let digest = row_digest_sql();
        let at = std::time::Instant::now();
        connection
            .execute_batch(&fill(
                ATTRIBUTES_SQL,
                &[
                    ("columns", &columns),
                    ("digest", &digest),
                    ("targets", targets),
                    ("place_ids", PLACE_IDS),
                    ("source_snapshot_id", source_snapshot_id),
                    ("published_at_utc", published_at_utc),
                ],
            ))
            .map_err(|error| {
                anyhow::anyhow!(
                    "DuckDB refused the filter attributes statement after {} ms: {error}",
                    elapsed(at)
                )
            })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
