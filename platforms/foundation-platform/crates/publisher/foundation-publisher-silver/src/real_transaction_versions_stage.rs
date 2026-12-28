//! The 실거래 kind's Gold rows as a stage of the shared versions build.
//!
//! The stage is for `gold.parcel_real_transaction`: the versions
//! table took the replaced Gold's own name on the Lakekeeper catalog.
//!
//! The kind is kept per place ([`crate::place_door`]): a part is the 시군구 its places were born in. A deal has no
//! place until it is placed, and a register's row is written under the number its parcel had then, so a placement may
//! leave the 시군구 a row was written in: a number whose place was born in another 시군구, and a code another took the
//! place of, each link two (강원·전북's new codes, 광주·전남's renumbering, 군위's move to 대구). So the
//! stage reads its inputs itself ([`KindVersionsStage::spool_more`]) and gives each row a `part`:
//! the 시군구 that reads it. A row is spooled once under its own 시군구 and once under every other
//! 시군구 of its linked group (the connected component of those links: a parcel may have been numbered in
//! three), so the build of one part holds every row a placement into it can touch and nothing else.
//! The shared build shows the stage one part at a time; the stage places the part's deals
//! (`real_transaction_placement_stage::place`), writes their documents
//! (`real_transaction_gold_stage::gold_rows`) and keeps those of the places born in the part.
//!
//! A changed deal moves the documents of the places it is placed on and no other, and it can be
//! placed only on one that has had a number of its own group of lots (`placement::LOT_MACROS`). So each deal is
//! spooled with its group (`lot`): a changed deal names the numbers of its group, and a build of some places places the
//! deals of their numbers' groups alone. Until 2026-12-25 one deal placed every deal of its 시군구 again. The other
//! inputs (the registers, the numbers) still name their whole 시군구: they move monthly.
//!
//! The stage owns no split, loop, budget or resume: on 2026-11-23 and 11-24 the lane's own spool
//! by 시군구 (1,790 files) failed 16 runs of 16, first on the unit's open files and then on a
//! register row without a PNU, whose 시군구 is none.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use std::time::Instant;

use anyhow::{ensure, Context as _};
use duckdb::Connection;
use serde_json::Value;

use crate::input_source::Source;
use crate::kind_versions_stage::{
    elapsed, is_plain, KindVersionsStage, RowSet, BASE_SUFFIX, PART_DIGITS,
};
use crate::place_door::{self, SERVED};
use crate::real_transaction_gold_stage as gold;
use crate::real_transaction_placement_stage::{self as placement, CODE_CURRENT, CODE_NAMES};

/// `rt-molit-real-transaction.contract.json`: the placement's inference rules and the datasets served.
const RT_CONTRACT: &str =
    include_str!("../../../../datasets/sources/rt-molit/rt-molit-real-transaction.contract.json");

/// The table a part's rows are appended to: the versions table's columns less the two the driver adds.
pub const BUILT_TABLE: &str =
    "CREATE OR REPLACE TABLE built (pnu VARCHAR, real_transaction_json VARCHAR, \
    transaction_total BIGINT, attached_via VARCHAR, place_id VARCHAR, place_unit VARCHAR, \
    place_code_until VARCHAR, row_digest VARCHAR, source_snapshot_id VARCHAR, published_at_utc VARCHAR);";

/// The spools the stage writes, each row with the part that reads it, and the table
/// `placement::place` reads each as.
const PART_TABLES: [(&str, &str); 8] = [
    (DEALS, "deals_raw"),
    (NUMBERS, "place_numbers"),
    ("rt_land", "land"),
    ("rt_titles", "titles"),
    ("rt_ownership", "ownership"),
    ("rt_land_history", "land_history"),
    ("rt_sub_parcels", "sub_parcels"),
    ("rt_permits", "permits"),
];
/// The spool of the deals.
const DEALS: &str = "rt_deals";
/// The spool of every number with its place and the one the place shows (`shown_pnu`).
const NUMBERS: &str = "rt_numbers";
/// `(node, part)`: the other 시군구 (`part`) that read a row of `node`.
const READERS: &str = "rt_part_readers";

/// The 실거래 kind.
#[derive(Clone, Copy, Debug)]
pub struct RealTransactionKind {
    /// The leading digits of a code or PNU that name its part: a 시군구's five (a test's synthetic
    /// codes share their first five, so it names more).
    part_digits: usize,
}

/// The one 실거래 kind.
pub const REAL_TRANSACTION: RealTransactionKind = RealTransactionKind {
    part_digits: PART_DIGITS,
};

fn rt_contract() -> anyhow::Result<&'static Value> {
    static CONTRACT: OnceLock<Option<Value>> = OnceLock::new();
    CONTRACT
        .get_or_init(|| serde_json::from_str(RT_CONTRACT).ok())
        .as_ref()
        .context("rt-molit-real-transaction.contract.json is not JSON")
}

/// Whether the contract serves `dataset`: every one but those it marks `"served": false`, which
/// are collected and loaded all the same.
fn served(dataset: &Value) -> bool {
    dataset["served"] != Value::Bool(false)
}

/// The contract's datasets it does not serve, as a SQL list of their slugs (`None`: it serves all).
fn unserved_sql() -> anyhow::Result<Option<String>> {
    let unserved = rt_contract()?["datasets"]
        .as_object()
        .context("the 실거래 contract names no datasets")?
        .iter()
        .filter(|(_, dataset)| !served(dataset))
        .map(|(slug, _)| format!("'{}'", slug.replace('\'', "''")))
        .collect::<Vec<_>>();
    Ok((!unserved.is_empty()).then(|| unserved.join(", ")))
}

/// The contract's `place_inference`: the scoring the placement and the training's export read.
///
/// # Errors
/// The contract is not JSON.
pub fn place_inference() -> anyhow::Result<&'static Value> {
    Ok(&rt_contract()?["place_inference"])
}

/// The deals and their candidates as the build scores them (`placement::candidates_from` over the
/// `placement::code_tables_into` tables), for the training's export.
///
/// # Errors
/// As `placement::candidates_from`.
pub fn candidates(connection: &Connection) -> anyhow::Result<placement::Scoring> {
    placement::candidates_from(connection, place_inference()?, CODE_NAMES, CODE_CURRENT)
}

/// `(node, part)` for every two different 시군구 of one linked group under `edges`: `part` reads
/// the rows of `node`. The group is the connected component, so a chain of links is one group.
#[must_use]
pub fn readers(edges: &[(String, String)]) -> BTreeSet<(String, String)> {
    let mut pairs = BTreeSet::new();
    for members in &crate::connected_groups::connected_groups([], edges) {
        for node in members {
            for part in members.iter().filter(|part| *part != node) {
                pairs.insert((node.clone(), part.clone()));
            }
        }
    }
    pairs
}

/// One input with the 시군구 (`node`) each row lies in, written once for every part that reads it.
///
/// `@query@` holds a `node` column; a row without one names no place and is not spooled. The file
/// carries the query's columns less `node`, then `part`; the 시도 is the directory.
const SPOOL_SQL: &str = "CREATE OR REPLACE TABLE @shape@ AS \
       SELECT * EXCLUDE (node), node AS part FROM (@query@) LIMIT 0; \
     COPY (SELECT * EXCLUDE (node), substr(part, 1, 2) AS sido FROM ( \
             SELECT t.*, t.node AS part FROM (@query@) t WHERE t.node IS NOT NULL \
             UNION ALL \
             SELECT t.*, r.part FROM (@query@) t JOIN rt_part_readers r ON r.node = t.node)) \
     TO '@dir@/@name@' (FORMAT parquet, COMPRESSION zstd, PARTITION_BY (sido), OVERWRITE_OR_IGNORE);";

/// The group of lots (`placement::LOT_MACROS`) of the number `pnu` of a relation joined with the crosswalk as `x`:
/// what [`RealTransactionKind::deals_query`] gives a deal.
const LOT_OF_NUMBER: &str =
    "rt_pnu_lot_group(coalesce(x.current_code, substr(n.pnu, 1, 10)), n.pnu)";

fn fill(template: &str, values: &[(&str, &str)]) -> String {
    crate::kind_versions_stage::fill(template, values)
}

fn count(connection: &Connection, sql: &str) -> anyhow::Result<u64> {
    let value: i64 = connection.query_row(sql, [], |row| row.get(0))?;
    Ok(u64::try_from(value)?)
}

/// Writes `query`'s rows (with their `node`) as the spool `name<suffix>`; returns the rows without
/// a 시군구, which are not spooled.
fn spool_by_part(
    connection: &Connection,
    query: &str,
    name: &str,
    suffix: &str,
    dir_text: &str,
) -> anyhow::Result<u64> {
    connection
        .execute_batch(&fill(
            SPOOL_SQL,
            &[
                ("query", query),
                ("shape", &format!("rt_shape_{name}")),
                ("dir", dir_text),
                ("name", &format!("{name}{suffix}")),
            ],
        ))
        .with_context(|| format!("spooling {name}{suffix} by the part that reads each row"))?;
    count(
        connection,
        &format!("SELECT count(*) FROM ({query}) WHERE node IS NULL"),
    )
}

/// The deals a read holds whole until they are spooled.
const DEALS_READ: &str = "rt_deals_all";
/// The numbers a read holds whole until they are spooled.
const NUMBERS_READ: &str = "rt_numbers_all";

impl RealTransactionKind {
    /// Leaves [`READERS`]: the parts the crosswalk and the numbers ([`NUMBERS_READ`]) link, each reading the rows of
    /// every other part of its group.
    fn links(self, connection: &Connection) -> anyhow::Result<()> {
        let digits = self.part_digits;
        let edges = connection
            .prepare(&format!(
                "SELECT DISTINCT a, b FROM ( \
                   SELECT substr(old_code, 1, {digits}) AS a, substr(current_code, 1, {digits}) AS b FROM crosswalk \
                   UNION ALL SELECT DISTINCT substr(pnu, 1, {digits}), substr(place_unit, 1, {digits}) \
                             FROM {NUMBERS_READ}) \
                 WHERE a <> b ORDER BY 1, 2"
            ))?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<(String, String)>, _>>()?;
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {READERS} (node VARCHAR, part VARCHAR);"
        ))?;
        let mut appender = connection.appender(READERS)?;
        for (node, part) in readers(&edges) {
            appender.append_row(duckdb::params![node, part])?;
        }
        appender.flush()?;
        Ok(())
    }

    /// Spools the numbers the door read, each with the one its place stands under, by the 시군구 the place was born in,
    /// and leaves the parts they link ([`Self::links`]); returns the numbers without a 시군구.
    fn spool_numbers(
        self,
        connection: &Connection,
        suffix: &str,
        dir_text: &str,
    ) -> anyhow::Result<u64> {
        let spooled = |name: &str| {
            format!(
                "read_parquet('{dir_text}/{name}{suffix}/*/*.parquet', hive_partitioning = false)"
            )
        };
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {NUMBERS_READ} AS \
               SELECT n.pnu, n.place_id, n.place_unit, s.pnu AS shown_pnu \
               FROM {numbers} n JOIN {places} s ON s.place_id = n.place_id;",
            numbers = spooled(place_door::NUMBERS),
            places = spooled(SERVED),
        ))?;
        self.links(connection)?;
        let query = format!(
            "SELECT *, substr(place_unit, 1, {}) AS node FROM {NUMBERS_READ}",
            self.part_digits
        );
        let unkeyed = spool_by_part(connection, &query, NUMBERS, suffix, dir_text)?;
        connection.execute_batch(&format!("DROP TABLE {NUMBERS_READ};"))?;
        Ok(unkeyed)
    }

    /// The deals with the part each lies in (the one its address names) and its group of lots, under the code in force
    /// or, of a code that became several, under it.
    fn deals_query(self) -> String {
        format!(
            "SELECT d.*, substr(c.source_legal_dong, 1, {}) AS node, \
               rt_lot_group(coalesce(c.legal_dong, c.source_legal_dong), CASE WHEN starts_with(trim(d.jibun_raw), '산') THEN '2' ELSE '1' END, \
                            rt_lot_number(d.jibun_raw, d.bonbun)) AS lot \
             FROM {DEALS_READ} d \
             LEFT JOIN address_codes c ON c._address = rt_address_key(d.address_raw)",
            self.part_digits
        )
    }

    /// The deals a build of `targets` alone places, as a condition on the part's: those of the groups
    /// of lots of every number the part's targets have had.
    fn wanted_lots() -> String {
        format!(
            "lot IN (SELECT {LOT_OF_NUMBER} FROM {NUMBERS} n \
               SEMI JOIN {SERVED} s ON s.place_id = n.place_id SEMI JOIN targets t ON t.place_id = n.place_id \
               LEFT JOIN crosswalk x ON x.old_code = substr(n.pnu, 1, 10))"
        )
    }

    /// The rows of `relation` (a `pnu` column) with the part each lies in.
    fn pnu_query(self, relation: &str) -> String {
        format!(
            "SELECT *, substr(pnu, 1, {}) AS node FROM {relation}",
            self.part_digits
        )
    }
}

impl KindVersionsStage for RealTransactionKind {
    fn section_column(&self) -> &'static str {
        "real_transaction_json"
    }

    fn inputs(&self) -> Vec<&'static str> {
        vec![
            placement::RT_SOURCE.as_str(),
            crate::kind_versions_stage::PLACES_SOURCE.as_str(),
            place_door::NUMBERS_SOURCE.as_str(),
            placement::LAND_SOURCE.as_str(),
            placement::TITLE_SOURCE.as_str(),
            placement::OWNERSHIP_SOURCE.as_str(),
            placement::LAND_HISTORY_SOURCE.as_str(),
            placement::SUB_PARCEL_SOURCE.as_str(),
            placement::permit_source(),
            placement::CODE_CURRENT_SOURCE.as_str(),
            placement::LEGAL_DONG_SOURCE.as_str(),
        ]
    }

    /// The codes' resolution and the code snapshot: a new resolution or name may move any deal.
    fn whole_table_inputs(&self) -> Vec<&'static str> {
        vec![
            placement::CODE_CURRENT_SOURCE.as_str(),
            placement::LEGAL_DONG_SOURCE.as_str(),
        ]
    }

    /// None: no input is keyed by the parcel its document is on before the placement.
    fn row_sets(&self) -> Vec<RowSet> {
        Vec::new()
    }

    fn carries_place_id(&self) -> bool {
        true
    }

    fn by_place(&self) -> bool {
        true
    }

    #[allow(clippy::too_many_lines)] // each input, once, in the order the placement reads them
    fn spool_more(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        _edition: &str,
        suffix: &str,
        dir_text: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        let mut read_millis = BTreeMap::new();

        let at = Instant::now();
        placement::code_tables_into(connection, source)?;
        read_millis.insert(placement::LEGAL_DONG_SOURCE.to_string(), elapsed(at));

        let mut unkeyed =
            BTreeMap::from([(NUMBERS, self.spool_numbers(connection, suffix, dir_text)?)]);

        // The deals, once. One whose address names no 법정동 has no 시군구: it is placed nowhere.
        let at = Instant::now();
        placement::deal_rows_into(connection, source, DEALS_READ)?;
        unkeyed.insert(
            DEALS,
            spool_by_part(connection, &self.deals_query(), DEALS, suffix, dir_text)?,
        );
        connection.execute_batch(&format!("DROP TABLE {DEALS_READ};"))?;
        read_millis.insert(placement::RT_SOURCE.to_string(), elapsed(at));

        // Each register, once, by its PNU's 시군구.
        for (input, table, name) in [
            (placement::LAND_SOURCE, "land", "rt_land"),
            (placement::TITLE_SOURCE, "titles", "rt_titles"),
            (placement::OWNERSHIP_SOURCE, "ownership", "rt_ownership"),
            (
                placement::LAND_HISTORY_SOURCE,
                "land_history",
                "rt_land_history",
            ),
            (
                placement::SUB_PARCEL_SOURCE,
                "sub_parcels",
                "rt_sub_parcels",
            ),
        ] {
            let at = Instant::now();
            placement::pnu_rows_into(connection, source, input.as_str(), table, "TRUE")?;
            unkeyed.insert(
                name,
                spool_by_part(connection, &self.pnu_query(table), name, suffix, dir_text)?,
            );
            connection.execute_batch(&format!("DROP TABLE {table};"))?;
            read_millis.insert(input.to_string(), elapsed(at));
        }
        // The housing projects, by their 대표지번's 시군구: an apartment deal no parcel takes is linked
        // to its project (evidence only).
        let at = Instant::now();
        placement::permit_rows_into(connection, source, "permits", "TRUE")?;
        unkeyed.insert(
            "rt_permits",
            spool_by_part(
                connection,
                &self.pnu_query("permits"),
                "rt_permits",
                suffix,
                dir_text,
            )?,
        );
        connection.execute_batch("DROP TABLE permits;")?;
        read_millis.insert(placement::permit_source().to_owned(), elapsed(at));

        let side = if suffix.is_empty() { "new" } else { "base" };
        tracing::info!(side, ?unkeyed, "rows without a 시군구 are not spooled");
        Ok(read_millis)
    }

    fn load_more(
        &self,
        connection: &Connection,
        read: &dyn Fn(&str) -> Option<String>,
        suffix: &str,
    ) -> anyhow::Result<u64> {
        let mut rows = 0;
        for (name, _) in PART_TABLES {
            let spool = format!("{name}{suffix}");
            // A 시도 no row is read in holds the table empty, in its columns. The read is of every 시도 the places'
            // numbers begin with: only the parts the places were born in are built here.
            let from = read(&spool).unwrap_or_else(|| format!("rt_shape_{name}"));
            connection.execute_batch(&format!(
                "CREATE OR REPLACE TABLE {spool} AS SELECT * FROM {from} \
                 WHERE part IN (SELECT substr(place_unit, 1, {}) FROM {SERVED}{suffix});",
                self.part_digits
            ))?;
            rows += count(connection, &format!("SELECT count(*) FROM {spool}"))?;
        }
        Ok(rows)
    }

    fn part_tables(&self) -> Vec<&'static str> {
        PART_TABLES.iter().map(|(name, _)| *name).collect()
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        connection.execute_batch(BUILT_TABLE)?;
        Ok(())
    }

    /// Every number of the group of lots a changed deal names; every number of the places born in a part whose rows of
    /// any other input moved.
    fn changed_keys_sql(&self) -> Option<String> {
        // A row of a part moves every part that reads it, since the row is spooled under each.
        let changed = |name: &str, key: &str| {
            let read = |side: &str| {
                format!("read_parquet('@dir@/{name}{side}/*/*.parquet', hive_partitioning = false)")
            };
            crate::row_fold::changed_keys_sql(&[key], &read(""), &read(BASE_SUFFIX))
        };
        let parts = PART_TABLES
            .iter()
            .filter(|(name, _)| *name != DEALS)
            .map(|(name, _)| changed(name, "part"))
            .collect::<Vec<_>>()
            .join(" UNION ");
        Some(format!(
            "SELECT n.pnu \
             FROM read_parquet('@dir@/{numbers}/*/*.parquet', hive_partitioning = false) n \
             LEFT JOIN crosswalk x ON x.old_code = substr(n.pnu, 1, 10) \
             WHERE substr(n.place_unit, 1, {digits}) IN ({parts}) OR {LOT_OF_NUMBER} IN ({lots})",
            numbers = place_door::NUMBERS,
            lots = changed(DEALS, "lot"),
            digits = self.part_digits,
        ))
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
        // The part's rows as the placement reads them: tables of their own, without `part`; of the
        // deals only those that may be placed on a target, when the targets alone are built.
        let tables = PART_TABLES
            .iter()
            .map(|(name, table)| {
                let (keys, rows) = match *name {
                    DEALS if all => ("part, lot", "TRUE".to_owned()),
                    DEALS => ("part, lot", Self::wanted_lots()),
                    _ => ("part", "TRUE".to_owned()),
                };
                format!("CREATE OR REPLACE TABLE {table} AS SELECT * EXCLUDE ({keys}) FROM {name} WHERE {rows};")
            })
            .collect::<Vec<_>>()
            .join("\n");
        connection.execute_batch(&tables)?;
        // And the lots of the part under the codes of their 동 no place has had: a number is spooled as the registry has it.
        connection.execute_batch(&format!(
            "INSERT INTO place_numbers {};",
            place_door::other_numbers_sql("place_numbers", place_door::OTHER_CODES)
        ))?;
        placement::place_from(connection, place_inference()?, CODE_NAMES, CODE_CURRENT)?;
        // Only the part's documents: a deal it was shown may belong to a linked part, which builds it.
        // A dataset the contract does not serve is placed like any, and shown nowhere.
        let unserved = unserved_sql()?.map_or_else(String::new, |list| {
            format!(" AND dataset_slug NOT IN ({list})")
        });
        let targets = if all {
            ""
        } else {
            " SEMI JOIN targets USING (place_id)"
        };
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE wanted_places AS SELECT place_id FROM {SERVED}{targets}; \
             DELETE FROM placed WHERE NOT (place_id IN (SELECT place_id FROM wanted_places){unserved}) \
               OR place_id IS NULL; \
             CREATE OR REPLACE TABLE factory_lots AS SELECT DISTINCT lot AS place_id FROM land \
             WHERE land_category IN ('공장용지', '창고용지') AND lot IN (SELECT place_id FROM wanted_places);"
        ))?;
        gold::gold_rows(connection)?;
        connection.execute_batch(&format!(
            "INSERT INTO built BY NAME SELECT *, '{source_snapshot_id}' AS source_snapshot_id, \
               '{published_at_utc}' AS published_at_utc FROM gold_rows; DROP TABLE wanted_places;"
        ))?;
        let drops = PART_TABLES
            .iter()
            .map(|(_, table)| format!("DROP TABLE {table};"))
            .collect::<Vec<_>>()
            .join("\n");
        connection.execute_batch(&drops)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
