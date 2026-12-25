//! The 실거래 kind's Gold rows as a stage of the shared versions build.
//!
//! The stage is for `gold.parcel_real_transaction`: the versions
//! table took the replaced Gold's own name on the Lakekeeper catalog.
//!
//! A deal has no PNU until it is placed, and a placement may leave the deal's own 시군구: a code pair
//! of the crosswalk, an earlier served form of a code and a lineage row each link the 시군구 of
//! their two codes (강원·전북's new codes, 광주·전남's renumbering, 군위's move to 대구). So the
//! stage reads its inputs itself ([`KindVersionsStage::spool_more`]) and gives each row a `part`:
//! the 시군구 that reads it. A row is spooled once under its own 시군구 and once under every other
//! 시군구 of its linked group (the connected component of those links: a lineage chain may cross
//! three), so the build of one part holds every row a placement into it can touch and nothing else.
//! The shared build shows the stage one part at a time; the stage places the part's deals
//! (`real_transaction_placement_stage::place`), writes their documents
//! (`real_transaction_gold_stage::gold_rows`) and keeps those whose PNU lies in the part.
//!
//! Measured 2026-11-24 on production (the lineage and the code change table): 72 시군구 are linked,
//! in 32 groups of 2 to 5, 28 of them across 시도; every other 시군구 reads itself alone.
//!
//! A changed deal moves the documents of the parcels it is placed on and no other, and it can be
//! placed only on a parcel of its own group of lots (`placement::LOT_MACROS`) or on one the lineage
//! carries such a parcel to ([`LOT_SOURCES`]). So each deal is spooled with its group (`lot`): a
//! changed deal names the parcels of its group, and a build of some parcels places the deals of
//! their groups alone. Until 2026-12-25 one deal placed every deal of its 시군구 again. The other
//! inputs (the registers, the lineage, the parcels) still name their whole 시군구: they move monthly.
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

use crate::kind_versions_stage::{
    elapsed, is_plain, KindVersionsStage, RowSet, BUILD_PART, PART_DIGITS,
};
use crate::parcel_nearby_stage::Source;
use crate::place_id_join::BRIDGE_SOURCE;
use crate::real_transaction_gold_stage as gold;
use crate::real_transaction_placement_stage as placement;

/// `rt-molit-real-transaction.contract.json`: the placement's inference rules and the datasets served.
const RT_CONTRACT: &str =
    include_str!("../../../../datasets/sources/rt-molit/rt-molit-real-transaction.contract.json");

/// The table a part's rows are appended to: the replaced table's content columns, in its order.
pub const BUILT_TABLE: &str =
    "CREATE OR REPLACE TABLE built (pnu VARCHAR, real_transaction_json VARCHAR, \
    transaction_total BIGINT, attached_via VARCHAR, place_id VARCHAR, row_digest VARCHAR, \
    source_snapshot_id VARCHAR, published_at_utc VARCHAR);";

/// The spools the stage writes, each row with the part that reads it, and the table
/// `placement::place` reads each as.
const PART_TABLES: [(&str, &str); 9] = [
    (DEALS, "deals_raw"),
    ("rt_parcels", "parcels"),
    ("rt_land", "land"),
    ("rt_titles", "titles"),
    ("rt_ownership", "ownership"),
    ("rt_land_history", "land_history"),
    ("rt_sub_parcels", "sub_parcels"),
    ("rt_permits", "permits"),
    ("rt_lineage", "lineage"),
];
/// The newest code snapshot, whole, as the placement reads it.
const CODE_NAMES: &str = "rt_code_names";
/// The codes' resolution (`silver.legal_dong_code_current`), whole, as the placement reads it.
const CODE_CURRENT: &str = "rt_code_current";
/// `(pnu, lot)` (then a read's suffix): a parcel the lineage carries deals to and the group of lots
/// (`placement::LOT_MACROS`) of an earlier parcel they come from, both on current 법정동 codes.
const LOT_SOURCES: &str = "rt_lot_sources";
/// The spool of the deals.
const DEALS: &str = "rt_deals";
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

/// Leaves the newest code snapshot and the codes' resolution, whole (small),
/// as the placement reads them: the build's spool and the training's export read them alike.
///
/// # Errors
/// A pin missing or a SQL error.
pub fn code_tables_into(connection: &Connection, source: &Source<'_>) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {CODE_NAMES} AS \
           SELECT region_cd, full_name, status FROM {names} \
           WHERE snapshot_date = (SELECT max(snapshot_date) FROM {names}); \
         CREATE OR REPLACE TABLE {CODE_CURRENT} AS SELECT * FROM {current};",
        names = source.of(placement::LEGAL_DONG_SOURCE.as_str())?,
        current = source.of(placement::CODE_CURRENT_SOURCE.as_str())?,
    ))?;
    Ok(())
}

/// The deals and their candidates as the build scores them (`placement::candidates_from` over the
/// [`code_tables_into`] tables), for the training's export.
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

/// The values of `@key@` one spool's two reads differ in: the rows of each as a multiset, by their
/// count and the sum of their hashes (a row added, removed or changed moves its key's; a row of a
/// part moves every part that reads it, since the row is spooled under each).
const CHANGED_SQL: &str = "SELECT coalesce(a.@key@, b.@key@) AS @key@ FROM \
       (SELECT @key@, count(*) AS n, sum(hash(t)::HUGEINT) AS s \
        FROM read_parquet('@dir@/@name@/*/*.parquet', hive_partitioning = false) t GROUP BY @key@) a \
     FULL JOIN \
       (SELECT @key@, count(*) AS n, sum(hash(t)::HUGEINT) AS s \
        FROM read_parquet('@dir@/@name@_old/*/*.parquet', hive_partitioning = false) t GROUP BY @key@) b \
     ON a.@key@ = b.@key@ \
     WHERE (a.n IS DISTINCT FROM b.n OR a.s IS DISTINCT FROM b.s) AND coalesce(a.@key@, b.@key@) IS NOT NULL";

/// [`LOT_SOURCES`] from the lineage: the links the carry may cross (`lineage_carry`'s relations, up
/// to its hops), whatever their grade, so it holds every group the walk can reach and more. A link
/// between two codes of one 법정동 joins a parcel to itself here and is none.
const LOT_SOURCES_SQL: &str = "CREATE OR REPLACE TABLE @table@ AS \
     WITH RECURSIVE links AS ( \
       SELECT DISTINCT coalesce(p.current_code, substr(l.predecessor_pnu, 1, 10)) || substr(l.predecessor_pnu, 11) AS src, \
              coalesce(s.current_code, substr(l.successor_pnu, 1, 10)) || substr(l.successor_pnu, 11) AS dst \
       FROM @lineage@ l \
       LEFT JOIN crosswalk p ON p.old_code = substr(l.predecessor_pnu, 1, 10) \
       LEFT JOIN crosswalk s ON s.old_code = substr(l.successor_pnu, 1, 10) \
       WHERE l.relation IN (@relations@) AND l.predecessor_pnu <> '' \
     ), up AS ( \
       SELECT dst AS pnu, src, 1 AS hop FROM links WHERE src <> dst \
       UNION SELECT u.pnu, l.src, u.hop + 1 FROM up u JOIN links l ON l.dst = u.src \
             WHERE l.src <> l.dst AND u.hop < @hops@ \
     ) \
     SELECT DISTINCT pnu, rt_pnu_lot_group(substr(src, 1, 10), src) AS lot FROM up";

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
/// The lineage a read holds whole until it is spooled.
const LINEAGE_READ: &str = "rt_lineage_all";

impl RealTransactionKind {
    /// What the placement derives from the code tables ([`CODE_NAMES`], [`CODE_CURRENT`]): the
    /// crosswalk, the codes that split, the served forms and the address codes.
    fn reference(connection: &Connection) -> anyhow::Result<()> {
        let (remap, ambiguous) =
            placement::crosswalk_tables_from(connection, CODE_NAMES, CODE_CURRENT)?;
        placement::address_code_table_from(connection, CODE_NAMES, &remap, &ambiguous)?;
        Ok(())
    }

    /// Leaves [`LOT_SOURCES`] under `suffix` from [`LINEAGE_READ`].
    fn lot_sources(connection: &Connection, suffix: &str) -> anyhow::Result<()> {
        let relations = crate::lineage_carry::IDENTITY_RELATIONS
            .map(|relation| format!("'{relation}'"))
            .join(", ");
        connection.execute_batch(&fill(
            LOT_SOURCES_SQL,
            &[
                ("table", &format!("{LOT_SOURCES}{suffix}")),
                ("lineage", LINEAGE_READ),
                ("relations", &relations),
                ("hops", &crate::lineage_carry::MAX_HOPS.to_string()),
            ],
        ))?;
        Ok(())
    }

    /// Leaves [`READERS`]: the parts the crosswalk, the served forms and the lineage
    /// ([`LINEAGE_READ`]) link, each reading the rows of every other part of its group.
    fn links(self, connection: &Connection) -> anyhow::Result<()> {
        let digits = self.part_digits;
        let edges = connection
            .prepare(&format!(
                "SELECT DISTINCT a, b FROM ( \
                   SELECT substr(old_code, 1, {digits}) AS a, substr(current_code, 1, {digits}) AS b FROM crosswalk \
                   UNION ALL SELECT substr(_code10, 1, {digits}), substr(_form10, 1, {digits}) FROM served_forms \
                   UNION ALL SELECT substr(predecessor_pnu, 1, {digits}), substr(successor_pnu, 1, {digits}) \
                             FROM {LINEAGE_READ}) \
                 WHERE a IS NOT NULL AND b IS NOT NULL AND a <> b ORDER BY 1, 2"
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

    /// The lineage rows with the part each lies in: its predecessor's, else its successor's.
    fn lineage_query(self) -> String {
        format!(
            "SELECT *, substr(coalesce(predecessor_pnu, successor_pnu), 1, {}) AS node FROM {LINEAGE_READ}",
            self.part_digits
        )
    }

    /// The deals with the part each lies in (the one its address names) and its group of lots.
    fn deals_query(self) -> String {
        format!(
            "SELECT d.*, substr(c.source_legal_dong, 1, {}) AS node, \
               rt_lot_group(c.legal_dong, CASE WHEN starts_with(trim(d.jibun_raw), '산') THEN '2' ELSE '1' END, \
                            rt_lot_number(d.jibun_raw, d.bonbun)) AS lot \
             FROM {DEALS_READ} d \
             LEFT JOIN address_codes c ON c._address = rt_address_key(d.address_raw)",
            self.part_digits
        )
    }

    /// The deals a build of `targets` alone places, as a condition on the part's: those of the groups
    /// of lots the part's targets lie in, and of the groups the lineage carries a deal to one from.
    fn wanted_lots(self) -> String {
        format!(
            "lot IN (WITH named AS ( \
               SELECT coalesce(x.current_code, substr(t.pnu, 1, 10)) || substr(t.pnu, 11) AS pnu \
               FROM targets t LEFT JOIN crosswalk x ON x.old_code = substr(t.pnu, 1, 10) \
               WHERE substr(t.pnu, 1, {digits}) = (SELECT part FROM {BUILD_PART})) \
             SELECT rt_pnu_lot_group(substr(pnu, 1, 10), pnu) FROM named \
             UNION SELECT s.lot FROM {LOT_SOURCES} s JOIN named USING (pnu))",
            digits = self.part_digits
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
            placement::LAND_SOURCE.as_str(),
            placement::TITLE_SOURCE.as_str(),
            placement::OWNERSHIP_SOURCE.as_str(),
            placement::LAND_HISTORY_SOURCE.as_str(),
            placement::SUB_PARCEL_SOURCE.as_str(),
            placement::permit_source(),
            placement::LINEAGE_SOURCE.as_str(),
            placement::LINEAGE_RUN_SOURCE.as_str(),
            crate::kind_versions_stage::CODE_CHANGE_SOURCE.as_str(),
            placement::CODE_CURRENT_SOURCE.as_str(),
            placement::LEGAL_DONG_SOURCE.as_str(),
            BRIDGE_SOURCE.as_str(),
        ]
    }

    /// The code change table, its resolution and the code snapshot: a new pair, resolution or name
    /// may move any deal.
    fn whole_table_inputs(&self) -> Vec<&'static str> {
        vec![
            crate::kind_versions_stage::CODE_CHANGE_SOURCE.as_str(),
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

        // The code tables, whole (small), and what the placement derives from them.
        let at = Instant::now();
        code_tables_into(connection, source)?;
        Self::reference(connection)?;
        read_millis.insert(placement::LEGAL_DONG_SOURCE.to_string(), elapsed(at));

        // The deals, once.
        let at = Instant::now();
        placement::deal_rows_into(connection, source, DEALS_READ)?;
        read_millis.insert(placement::RT_SOURCE.to_string(), elapsed(at));

        // The lineage, once: its links, then its rows.
        let at = Instant::now();
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {LINEAGE_READ} AS \
             SELECT predecessor_pnu, successor_pnu, relation, grade, evidence_kind, evidence_ref FROM {};",
            crate::parcel_lineage_stage::current_lineage(
                &source.of(placement::LINEAGE_SOURCE.as_str())?,
                Some(&source.of(placement::LINEAGE_RUN_SOURCE.as_str())?)
            )
        ))?;
        self.links(connection)?;
        Self::lot_sources(connection, suffix)?;
        let mut unkeyed = BTreeMap::new();
        unkeyed.insert(
            "rt_lineage",
            spool_by_part(
                connection,
                &self.lineage_query(),
                "rt_lineage",
                suffix,
                dir_text,
            )?,
        );
        connection.execute_batch(&format!("DROP TABLE {LINEAGE_READ};"))?;
        read_millis.insert(placement::LINEAGE_SOURCE.to_string(), elapsed(at));

        // A deal whose address names no 법정동 has no 시군구: it is placed nowhere.
        unkeyed.insert(
            DEALS,
            spool_by_part(connection, &self.deals_query(), DEALS, suffix, dir_text)?,
        );
        connection.execute_batch(&format!("DROP TABLE {DEALS_READ};"))?;

        // The served parcels the shared build spooled, under the parts that read them.
        spool_by_part(
            connection,
            &self.pnu_query(&format!(
                "read_parquet('{dir_text}/served{suffix}/*/*.parquet', hive_partitioning = false)"
            )),
            "rt_parcels",
            suffix,
            dir_text,
        )?;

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
            // The edition names the parcels only; a register is read by its own current rows (the
            // owners by every edition's: the sales).
            placement::pnu_rows_into(
                connection,
                source,
                input.as_str(),
                table,
                "registers",
                "TRUE",
            )?;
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
            // A 시도 no row is read in holds the table empty, in its columns.
            let from = read(&spool).unwrap_or_else(|| format!("rt_shape_{name}"));
            connection.execute_batch(&format!(
                "CREATE OR REPLACE TABLE {spool} AS SELECT * FROM {from};"
            ))?;
            rows += count(connection, &format!("SELECT count(*) FROM {spool}"))?;
        }
        Ok(rows)
    }

    fn part_tables(&self) -> Vec<&'static str> {
        PART_TABLES.iter().map(|(name, _)| *name).collect()
    }

    /// The served parcels: a deal may be placed on any of them.
    fn pnu_spools(&self) -> Vec<&'static str> {
        vec!["served"]
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        connection.execute_batch(BUILT_TABLE)?;
        Ok(())
    }

    /// Every served PNU of the group of lots a changed deal names, or that the lineage carries a deal
    /// of the group to; every served PNU of a part whose rows of any other input moved.
    fn changed_keys_sql(&self) -> Option<String> {
        let changed =
            |name: &str, key: &str| CHANGED_SQL.replace("@name@", name).replace("@key@", key);
        let parts = PART_TABLES
            .iter()
            .filter(|(name, _)| *name != DEALS)
            .map(|(name, _)| changed(name, "part"))
            .collect::<Vec<_>>()
            .join(" UNION ");
        Some(format!(
            "WITH lots AS MATERIALIZED ({lots}), \
             served AS ( \
               SELECT s.pnu, coalesce(x.current_code, substr(s.pnu, 1, 10)) AS dong \
               FROM read_parquet('@dir@/served/*/*.parquet', hive_partitioning = false) s \
               LEFT JOIN crosswalk x ON x.old_code = substr(s.pnu, 1, 10)) \
             SELECT pnu FROM served \
             WHERE substr(pnu, 1, {digits}) IN ({parts}) \
                OR rt_pnu_lot_group(dong, pnu) IN (SELECT lot FROM lots) \
                OR dong || substr(pnu, 11) IN \
                   (SELECT s.pnu FROM {LOT_SOURCES} s WHERE s.lot IN (SELECT lot FROM lots))",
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
                    DEALS => ("part, lot", self.wanted_lots()),
                    _ => ("part", "TRUE".to_owned()),
                };
                format!("CREATE OR REPLACE TABLE {table} AS SELECT * EXCLUDE ({keys}) FROM {name} WHERE {rows};")
            })
            .collect::<Vec<_>>()
            .join("\n");
        connection.execute_batch(&tables)?;
        placement::place_from(connection, place_inference()?, CODE_NAMES, CODE_CURRENT)?;
        // Only the part's documents: a deal it was shown may belong to a linked part, which builds it.
        // A dataset the contract does not serve is placed like any, and shown nowhere.
        let unserved = unserved_sql()?
            .map_or_else(String::new, |list| format!(" OR dataset_slug IN ({list})"));
        let targets = if all {
            ""
        } else {
            " OR pnu NOT IN (SELECT pnu FROM targets)"
        };
        connection.execute_batch(&format!(
            "DELETE FROM placed WHERE pnu IS NULL \
               OR substr(pnu, 1, {digits}) <> (SELECT part FROM {BUILD_PART}){targets}{unserved}; \
             CREATE OR REPLACE TABLE factory_lots AS SELECT DISTINCT pnu FROM land \
             SEMI JOIN parcels USING (pnu) WHERE land_category IN ('공장용지', '창고용지'); \
             DELETE FROM factory_lots \
             WHERE substr(pnu, 1, {digits}) <> (SELECT part FROM {BUILD_PART}){targets};",
            digits = self.part_digits
        ))?;
        gold::gold_rows(connection)?;
        connection.execute_batch(&format!(
            "INSERT INTO built SELECT pnu, real_transaction_json, transaction_total, attached_via, place_id, \
               row_digest, '{source_snapshot_id}', '{published_at_utc}' FROM gold_rows;"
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
