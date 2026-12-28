//! `check-parcel-numbers`: what the parcel lane holds before it publishes a new bundle, and with every other door's
//! numbers what the switch of the edition holds before it (`by_pnu_bake_lane/switch.rs`).
//!
//! The bundle's numbers (`gold.place_number`) and documents (the parcel Gold) are compared as whole
//! sets, never by a sample, at the snapshots the bundle was baked from. It is refused when:
//! - a number has no document, or a document's own number does not find it;
//! - a number the served bundle answers is gone and nothing says why: what is gone is counted by
//!   시도 and reason (merged, split, struck from the ledger, not in the ledger), and only a number whose
//!   last parcel no longer stands has one;
//! - another door shows a parcel the bundle has no document of, or has under another number ([`Door`]).

use std::{collections::BTreeMap, path::Path};

use anyhow::{ensure, Context as _};
use foundation_publisher_core::lakehouse_catalog::catalog_from_env;
use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::{table_at, with_contract_columns, DuckDbParquetStage, LakehouseRead},
};
use foundation_shared_kernel::settings;
use lakehouse_domain::{
    LakehouseTableContract, TableName, GOLD_PLACE_ID_BRIDGE, GOLD_PLACE_ID_REGISTRY,
    GOLD_PLACE_NUMBER, SILVER_LAND_TRANSFER_HISTORY, SILVER_PARCEL_BOUNDARIES,
};
use lakehouse_infrastructure::{reader_tag, IcebergRestCatalog, SnapshotPin};

use crate::gold_versions_support::served_edition;

pub(crate) const PREFIX: &str = "FOUNDATION_PLATFORM_PARCEL_NUMBER_GATE_";
/// What says which parcel a row is of: the number it stands under, its place, and the 법정동 the place was born in.
const PLACED: [&str; 3] = ["pnu", "place_id", "place_unit"];
/// The reason of a number that is gone with none.
const UNEXPLAINED: &str = "까닭 없음";
/// How many numbers a refusal names.
const NAMED: usize = 5;

/// `gone(pnu, reason)`: the numbers of `before` that `numbers` lacks. A number has a reason when the last
/// parcel to hold it (`holders`) stands no more (`historic`), and the newest sentence of its land movement
/// history says which; a parcel that still stands should have kept it.
const GONE_SQL: &str = "\
CREATE OR REPLACE TABLE gone AS \
SELECT pnu, CASE \
    WHEN h.status IS NULL OR h.status <> 'historic' THEN '@unexplained@' \
    WHEN s.reason LIKE '%합병%' THEN '합쳐짐' \
    WHEN s.reason LIKE '%분할%' THEN '나뉨' \
    WHEN s.reason LIKE '%말소%' THEN '말소' \
    ELSE '대장에 없음' END AS reason \
FROM (SELECT pnu FROM before ANTI JOIN numbers USING (pnu)) \
LEFT JOIN holders h USING (pnu) LEFT JOIN sentences s USING (pnu);";

/// The parcels' documents and the numbers that find them, each at the snapshot the bundle is of.
pub(crate) struct Bundle {
    pub(crate) gold: (TableName, SnapshotPin),
    pub(crate) numbers: SnapshotPin,
    /// The numbers the served bundle answers.
    pub(crate) before: Option<SnapshotPin>,
    /// Some 시도 of the documents are not built yet, so only the numbers of those that are, are compared: a rehearsal's
    /// alone, nothing is published or switched by it.
    pub(crate) partial: bool,
}

/// A table another door of an edition is made of. Each of its rows is a parcel under the number it stands under, so the
/// bundle must have that parcel's document under that number.
pub(crate) struct Door {
    /// What the result calls it.
    pub(crate) name: String,
    /// The place registry is what the search finds: the parcels that stand, by their numbers.
    pub(crate) table: TableName,
    pub(crate) at: SnapshotPin,
}

/// What became of a 시도's numbers since the served bundle, and its parcels one of the map and the ledger lacks.
#[derive(Debug, Default, Eq, PartialEq, serde::Serialize)]
struct Moved {
    added: u64,
    removed: u64,
    /// They find another place.
    changed: u64,
    same: u64,
    /// The served parcel edition draws them under none of their numbers: they show the shape last drawn.
    undrawn: u64,
    /// The land ledger has no line of them: the ledger's part of their document is empty.
    unrecorded: u64,
}

/// How many numbers are apart, and the first [`NAMED`] of them.
type Apart = (u64, Vec<String>);

/// What the comparison found.
#[derive(Debug, Default, Eq, PartialEq, serde::Serialize)]
pub(crate) struct Found {
    numbers: u64,
    documents: u64,
    numbers_without_document: Apart,
    documents_without_number: Apart,
    /// 시도 -> what became of its numbers, which a switch of the edition says.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    moved: BTreeMap<String, Moved>,
    /// 시도 -> reason -> numbers gone since the served bundle.
    gone: BTreeMap<String, BTreeMap<String, u64>>,
    unexplained: Apart,
    /// Door -> the numbers it shows that are not of the bundle's documents.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    doors: BTreeMap<String, Apart>,
}

impl Found {
    /// Refuses a bundle that would leave a number unanswered, or another door with a parcel it does not have.
    pub(crate) fn hold(&self) -> anyhow::Result<()> {
        for (what, (numbers, first)) in [
            ("numbers have no document", &self.numbers_without_document),
            (
                "documents are not found by their own number",
                &self.documents_without_number,
            ),
            (
                "numbers the served bundle answers are gone with no reason",
                &self.unexplained,
            ),
        ] {
            ensure!(
                *numbers == 0,
                "{numbers} {what} ({}); the served bundle stays",
                first.join(", ")
            );
        }
        let apart: Vec<String> = self
            .doors
            .iter()
            .filter(|(_, (numbers, _))| *numbers > 0)
            .map(|(door, (numbers, first))| format!("{door} {numbers} ({})", first.join(", ")))
            .collect();
        ensure!(
            apart.is_empty(),
            "numbers of other doors are not of the parcel documents: {}; the served bundle stays",
            apart.join("; ")
        );
        Ok(())
    }
}

fn count(connection: &Connection, table: &str) -> anyhow::Result<u64> {
    let rows: i64 = connection.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
        row.get(0)
    })?;
    Ok(u64::try_from(rows)?)
}

/// The numbers (`pnu`) the query `sql` finds: a table wholly apart is counted, not carried here.
fn apart(connection: &Connection, sql: &str) -> anyhow::Result<Apart> {
    connection.execute_batch(&format!("CREATE OR REPLACE TABLE apart AS {sql};"))?;
    let first = connection
        .prepare(&format!("SELECT pnu FROM apart ORDER BY pnu LIMIT {NAMED}"))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()
        .context("DuckDB failed to read the compared numbers")?;
    Ok((count(connection, "apart")?, first))
}

/// Compares `numbers` and `documents` (pnu, place_id, place_unit) and `before` (pnu).
/// `explain` fills `holders` (pnu, status) and `sentences` (pnu, reason) of the numbers in
/// `lost(pnu)`, and is asked only when one is lost.
fn compare(
    connection: &Connection,
    explain: impl FnOnce(&Connection) -> anyhow::Result<()>,
) -> anyhow::Result<Found> {
    connection.execute_batch(
        "CREATE OR REPLACE TABLE lost AS SELECT pnu FROM before ANTI JOIN numbers USING (pnu); \
         CREATE OR REPLACE TABLE holders (pnu VARCHAR, status VARCHAR); \
         CREATE OR REPLACE TABLE sentences (pnu VARCHAR, reason VARCHAR);",
    )?;
    if count(connection, "lost")? > 0 {
        explain(connection)?;
    }
    connection.execute_batch(&GONE_SQL.replace("@unexplained@", UNEXPLAINED))?;
    let mut gone: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    let mut statement = connection
        .prepare("SELECT substr(pnu, 1, 2) AS sido, reason, count(*) FROM gone GROUP BY ALL")?;
    for row in statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })? {
        let (sido, reason, rows) = row?;
        gone.entry(sido)
            .or_default()
            .insert(reason, u64::try_from(rows)?);
    }
    Ok(Found {
        numbers: count(connection, "numbers")?,
        documents: count(connection, "documents")?,
        numbers_without_document: apart(
            connection,
            "SELECT pnu FROM numbers ANTI JOIN documents USING (place_id, place_unit)",
        )?,
        documents_without_number: apart(
            connection,
            "SELECT pnu FROM documents ANTI JOIN numbers USING (pnu, place_id, place_unit)",
        )?,
        gone,
        unexplained: apart(
            connection,
            &format!("SELECT pnu FROM gone WHERE reason = '{UNEXPLAINED}'"),
        )?,
        ..Found::default()
    })
}

/// 시도 -> what became of its numbers between `before` and `numbers`, and its `documents` that are not `drawn` or are
/// `unrecorded`.
fn moved(connection: &Connection) -> anyhow::Result<BTreeMap<String, Moved>> {
    let mut statement = connection.prepare(
        "SELECT substr(coalesce(n.pnu, b.pnu), 1, 2) AS sido, \
           count(*) FILTER (WHERE b.pnu IS NULL), \
           count(*) FILTER (WHERE n.pnu IS NULL), \
           count(*) FILTER (WHERE n.place_id <> b.place_id), \
           count(*) FILTER (WHERE n.place_id = b.place_id) \
         FROM numbers n FULL JOIN before b ON n.pnu = b.pnu GROUP BY sido",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            [row.get::<_, i64>(1)?, row.get(2)?, row.get(3)?, row.get(4)?],
        ))
    })?;
    let mut moved: BTreeMap<String, Moved> = BTreeMap::new();
    for row in rows {
        let (sido, counts) = row?;
        let [added, removed, changed, same] = counts.map(i64::unsigned_abs);
        moved.insert(
            sido,
            Moved {
                added,
                removed,
                changed,
                same,
                ..Moved::default()
            },
        );
    }
    let drawn = "SELECT place_id FROM numbers SEMI JOIN drawn USING (pnu)";
    for (sido, parcels) in by_sido(
        connection,
        &format!("documents ANTI JOIN ({drawn}) USING (place_id)"),
    )? {
        moved.entry(sido).or_default().undrawn = parcels;
    }
    for (sido, parcels) in by_sido(connection, "documents WHERE unrecorded")? {
        moved.entry(sido).or_default().unrecorded = parcels;
    }
    Ok(moved)
}

/// How many `parcels` each 시도 has, by the number they stand under.
fn by_sido(connection: &Connection, parcels: &str) -> anyhow::Result<Vec<(String, u64)>> {
    connection
        .prepare(&format!(
            "SELECT substr(pnu, 1, 2) AS sido, count(*) FROM {parcels} GROUP BY sido"
        ))?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get::<_, i64>(1)?.unsigned_abs()))
        })?
        .collect::<Result<_, _>>()
        .context("DuckDB failed to count the parcels of each sido")
}

/// The filter of the rows, by their `pnu`, that are of the 시도 `documents` holds: one with no number is of none, and stays.
fn built(connection: &Connection) -> anyhow::Result<String> {
    let sidos: Vec<String> = by_sido(connection, "documents")?
        .iter()
        .map(|(sido, _)| format!("'{sido}'"))
        .collect();
    Ok(format!(
        "(pnu IS NULL OR substr(pnu, 1, 2) IN ({}))",
        sidos.join(", ")
    ))
}

/// The numbers of `rows` (the columns `by`) that are not of the bundle's `documents`.
fn strangers(connection: &Connection, rows: &str, by: &str) -> anyhow::Result<Apart> {
    apart(
        connection,
        &format!(
            "SELECT DISTINCT coalesce(pnu, '-') AS pnu FROM ({rows}) ANTI JOIN documents USING ({by})"
        ),
    )
}

impl Door {
    /// Its parcels under the names of [`PLACED`], and those of the names it has.
    fn parcels(&self, connection: &Connection) -> anyhow::Result<(String, String)> {
        if self.table == GOLD_PLACE_ID_REGISTRY.table_name {
            let columns = ["current_code AS pnu", "place_id", "status"];
            let places = current(connection, self.table, self.at, &columns, "unit = 'parcel'")?;
            return Ok((
                format!(
                    "SELECT pnu, place_id FROM ({places}) WHERE status = 'current' AND pnu IS NOT NULL"
                ),
                "pnu, place_id".to_owned(),
            ));
        }
        let held = contract_of(self.table.as_str())?.columns;
        let columns: Vec<&str> = PLACED
            .into_iter()
            .filter(|name| held.iter().any(|column| column.name == *name))
            .collect();
        let rows = current(connection, self.table, self.at, &columns, "TRUE")?;
        Ok((rows, columns.join(", ")))
    }
}

/// `source` with those of `columns` that are made of others (`… AS name`), and the names of all: they are made before the
/// newest rows are chosen, so a wide column one reads is not carried through that.
fn made<'a>(source: &str, columns: &[&'a str]) -> (String, Vec<&'a str>) {
    let mut source = source.to_owned();
    let mut names = Vec::new();
    for &column in columns {
        match column.split_once(" AS ") {
            Some((_, name)) => {
                source = format!("(SELECT *, {column} FROM {source})");
                names.push(name);
            }
            None => names.push(column),
        }
    }
    (source, names)
}

/// The query of `columns` ([`made`]) of `table`'s rows as they stand at `snapshot`.
fn current(
    connection: &Connection,
    table: TableName,
    snapshot: SnapshotPin,
    columns: &[&str],
    filter: &str,
) -> anyhow::Result<String> {
    // By its name: the constant of a table that keeps row versions is only the shape of its rows.
    let contract = contract_of(table.as_str())?;
    let source = table_at(table.as_str(), snapshot)?;
    let latest = contract
        .current_row_latest()
        .with_context(|| format!("{table} keeps no row versions"))?;
    let (source, names) = made(
        &with_contract_columns(connection, contract, &source)?,
        columns,
    );
    Ok(latest.current_rows_sql(&source, &names, filter))
}

fn setting(name: &str) -> anyhow::Result<String> {
    Ok(settings::required(&format!("{PREFIX}{name}"))?)
}

fn contract_of(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    lakehouse_domain::industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// Compares the bundle the environment names and writes what it found to `SUMMARY`.
///
/// # Errors
/// A number would be left unanswered, or a table cannot be read at its snapshot.
pub(crate) async fn run() -> anyhow::Result<()> {
    let snapshot = |name: &str| -> anyhow::Result<i64> {
        setting(name)?
            .parse()
            .with_context(|| format!("{PREFIX}{name} is an Iceberg snapshot id"))
    };
    let table = |name: &str| {
        let table = setting(name)?;
        TableName::known(&table).with_context(|| format!("no lakehouse contract for {table}"))
    };
    let baking = |at| SnapshotPin::tagged(at, reader_tag!("baking-"));
    let bundle = Bundle {
        gold: (table("GOLD_TABLE")?, baking(snapshot("GOLD_SNAPSHOT_ID")?)),
        numbers: baking(snapshot("NUMBERS_SNAPSHOT_ID")?),
        before: match settings::one(&format!("{PREFIX}SERVED_SNAPSHOT_ID"))? {
            Some(_) => Some(SnapshotPin::tagged(
                snapshot("SERVED_SNAPSHOT_ID")?,
                reader_tag!("served-"),
            )),
            None => None,
        },
        partial: false,
    };
    let summary = setting("SUMMARY")?;
    let work = Path::new(&summary)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let found = check(&catalog_from_env().await?, work, &bundle, &[]).await?;
    std::fs::write(&summary, serde_json::to_vec(&found)?)
        .with_context(|| format!("cannot write {summary}"))?;
    found.hold()
}

/// Compares `bundle`, and what each of `doors` shows with its documents, in a folder of `work`.
///
/// With doors it is the switch's, which also says what moved by 시도: a lane's own, before every publish, does not read
/// the served places for that.
///
/// # Errors
/// A table cannot be read at its snapshot.
pub(crate) async fn check(
    catalog: &IcebergRestCatalog,
    work: &Path,
    bundle: &Bundle,
    doors: &[Door],
) -> anyhow::Result<Found> {
    let (gold, gold_at) = bundle.gold;
    let head = async |table: TableName| -> anyhow::Result<SnapshotPin> {
        let commits = catalog.load_main_snapshot_history(table).await?;
        commits
            .and_then(|commits| commits.first().map(|commit| commit.snapshot_id))
            .map(SnapshotPin::head)
            .with_context(|| format!("{table} has no snapshot"))
    };
    // They only say who held a number last, whether that place stands and why the number went: as they stand now.
    let (bridge, registry, moves) = (
        GOLD_PLACE_ID_BRIDGE.table_name,
        GOLD_PLACE_ID_REGISTRY.table_name,
        SILVER_LAND_TRANSFER_HISTORY.table_name,
    );
    let (bridge_at, registry_at, moves_at) = (
        head(bridge).await?,
        head(registry).await?,
        head(moves).await?,
    );
    // What the switch alone says is read for it alone: the parcels its edition draws, and the served places.
    let drawn = if doors.is_empty() {
        None
    } else {
        let at = head(SILVER_PARCEL_BOUNDARIES.table_name).await?;
        Some((served_edition(catalog).await?, at))
    };

    let stage = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    let connection = stage.connection();
    let (mut documents, mut before) = (PLACED.to_vec(), vec!["pnu"]);
    if drawn.is_some() {
        documents.push("forest_ledger_json IS NULL AS unrecorded");
        before.push("place_id");
    }
    connection.execute_batch(&format!(
        "CREATE TABLE documents AS {};",
        current(connection, gold, gold_at, &documents, "TRUE")?
    ))?;
    let within = if bundle.partial {
        built(connection)?
    } else {
        "TRUE".to_owned()
    };
    let numbers = |at, columns: &[&str]| {
        current(
            connection,
            GOLD_PLACE_NUMBER.table_name,
            at,
            columns,
            &within,
        )
    };
    let served = match bundle.before {
        Some(at) => numbers(at, &before)?,
        None => "SELECT NULL::VARCHAR AS pnu, NULL::VARCHAR AS place_id WHERE FALSE".to_owned(),
    };
    connection.execute_batch(&format!(
        "CREATE TABLE numbers AS {}; CREATE TABLE before AS {served};",
        numbers(bundle.numbers, &PLACED)?
    ))?;
    let mut found = compare(connection, |connection| {
        let bridge = current(
            connection,
            bridge,
            bridge_at,
            &["code", "place_id", "valid_to"],
            "code IN (SELECT pnu FROM lost)",
        )?;
        let registry = current(
            connection,
            registry,
            registry_at,
            &["place_id", "status"],
            "place_id IN (SELECT place_id FROM lost_lines)",
        )?;
        connection.execute_batch(&format!(
            "CREATE TABLE lost_lines AS {bridge}; \
             INSERT INTO holders SELECT code, status FROM lost_lines LEFT JOIN ({registry}) USING (place_id) \
             QUALIFY row_number() OVER (PARTITION BY code \
               ORDER BY valid_to IS NOT NULL, valid_to DESC, place_id) = 1;"
        ))?;
        let moves = current(
            connection,
            moves,
            moves_at,
            &["pnu", "transfer_history_seq", "moved_at", "reason"],
            "pnu IN (SELECT pnu FROM lost)",
        )?;
        connection.execute_batch(&format!(
            "INSERT INTO sentences SELECT pnu, reason FROM ({moves}) \
             QUALIFY row_number() OVER (PARTITION BY pnu \
               ORDER BY moved_at DESC NULLS LAST, transfer_history_seq DESC) = 1;"
        ))?;
        Ok(())
    })?;
    println!(
        "{} numbers of {} documents; gone since the served bundle: {}",
        found.numbers,
        found.documents,
        serde_json::to_string(&found.gone)?
    );
    if let Some((edition, at)) = drawn {
        connection.execute_batch(&format!(
            "CREATE TABLE drawn AS SELECT pnu FROM {} WHERE source_snapshot_id = '{edition}' AND ({});",
            table_at(SILVER_PARCEL_BOUNDARIES.table_name.as_str(), at)?,
            SILVER_PARCEL_BOUNDARIES
                .current_row_predicate
                .context("the parcels name their current rows by a predicate")?,
        ))?;
        found.moved = moved(connection)?;
    }
    for door in doors {
        let (rows, by) = door.parcels(connection)?;
        let rows = format!("SELECT * FROM ({rows}) WHERE {within}");
        let apart = strangers(connection, &rows, &by)
            .with_context(|| format!("failed to compare {} ({})", door.name, door.table))?;
        println!(
            "{}: {} numbers are not of the documents",
            door.name, apart.0
        );
        found.doors.insert(door.name.clone(), apart);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(sql: &str) -> anyhow::Result<Connection> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(&format!(
            "CREATE TABLE numbers (pnu VARCHAR, place_id VARCHAR, place_unit VARCHAR); \
             CREATE TABLE documents (pnu VARCHAR, place_id VARCHAR, place_unit VARCHAR); \
             CREATE TABLE before (pnu VARCHAR, place_id VARCHAR); \
             INSERT INTO documents VALUES ('9999900000100010000', 'a', '9999900000'); \
             INSERT INTO numbers VALUES ('9999900000100010000', 'a', '9999900000'), \
               ('9999900000100020000', 'a', '9999900000'); {sql}"
        ))?;
        Ok(connection)
    }

    #[test]
    fn every_number_finds_a_document_and_every_document_its_number() -> anyhow::Result<()> {
        let whole = compare(&stage("")?, |_| anyhow::bail!("nothing is lost"))?;
        assert_eq!((whole.numbers, whole.documents), (2, 1));
        whole.hold()?;
        // A number of a place without a document, and a document no number names.
        let found = compare(
            &stage(
                "INSERT INTO numbers VALUES ('9999900000100030000', 'b', '9999900000'); \
                 INSERT INTO documents VALUES ('9999900000100040000', 'c', '9999900000');",
            )?,
            |_| Ok(()),
        )?;
        let one = |number: &str| (1, vec![number.to_owned()]);
        assert_eq!(found.numbers_without_document, one("9999900000100030000"));
        assert_eq!(found.documents_without_number, one("9999900000100040000"));
        assert!(found.hold().is_err());
        Ok(())
    }

    #[test]
    fn a_number_gone_from_the_served_bundle_is_counted_by_its_reason() -> anyhow::Result<()> {
        let served =
            "INSERT INTO before (pnu) VALUES ('9999900000100010000'), ('9999900000100050000'), \
             ('9999900000100060000'), ('9999900000100070000'), ('9999900000100080000');";
        let explained = |status: &'static str| {
            move |connection: &Connection| {
                connection.execute_batch(&format!(
                    "INSERT INTO holders VALUES ('9999900000100050000', 'historic'), \
                       ('9999900000100060000', 'historic'), ('9999900000100070000', 'historic'), \
                       ('9999900000100080000', '{status}'); \
                     INSERT INTO sentences VALUES ('9999900000100050000', '1번에 합병되어 말소'), \
                       ('9999900000100060000', '분할되어 말소'), ('9999900000100070000', '말소');"
                ))?;
                Ok(())
            }
        };
        let found = compare(&stage(served)?, explained("historic"))?;
        found.hold()?;
        assert_eq!(
            found.gone["99"],
            BTreeMap::from(
                ["합쳐짐", "나뉨", "말소", "대장에 없음"].map(|reason| (reason.to_owned(), 1))
            )
        );
        // Its last parcel stands: the number was lost, not retired.
        let found = compare(&stage(served)?, explained("current"))?;
        assert_eq!(
            found.unexplained,
            (1, vec!["9999900000100080000".to_owned()])
        );
        assert!(found.hold().is_err());
        Ok(())
    }

    #[test]
    fn what_became_of_each_sido_s_numbers_is_counted() -> anyhow::Result<()> {
        // `98-1` the edition does not draw, the parcel of 99 it draws under its former number, and the ledger has no
        // line of either parcel of 98.
        let connection = stage(
            "INSERT INTO numbers VALUES ('98-1', 'd', '98'), ('98-2', 'e', '98'); \
             INSERT INTO documents VALUES ('98-1', 'd', '98'), ('98-2', 'e', '98'); \
             INSERT INTO before VALUES ('9999900000100010000', 'a'), ('9999900000100020000', 'b'), \
               ('9999900000100030000', 'c'), ('98-1', 'd'); \
             ALTER TABLE documents ADD COLUMN unrecorded BOOLEAN; \
             UPDATE documents SET unrecorded = place_unit = '98'; \
             CREATE TABLE drawn AS SELECT unnest(['9999900000100020000', '98-2', '98-9']) AS pnu;",
        )?;
        let counts = |added, removed, changed, same, undrawn, unrecorded| Moved {
            added,
            removed,
            changed,
            same,
            undrawn,
            unrecorded,
        };
        assert_eq!(
            moved(&connection)?,
            BTreeMap::from([
                ("98".to_owned(), counts(1, 0, 0, 1, 1, 2)),
                ("99".to_owned(), counts(0, 1, 1, 1, 0, 0)),
            ])
        );
        Ok(())
    }

    #[test]
    fn documents_built_in_part_are_compared_in_their_own_sidos() -> anyhow::Result<()> {
        let connection = stage(
            "INSERT INTO numbers VALUES ('98-1', 'd', '98'), ('9999900000100030000', 'b', '9999900000'), \
               (NULL, 'e', '98');",
        )?;
        let rows = format!("SELECT * FROM numbers WHERE {}", built(&connection)?);
        let apart = strangers(&connection, &rows, "place_id, place_unit")?;
        assert_eq!(
            apart,
            (2, vec!["-".to_owned(), "9999900000100030000".to_owned()])
        );
        Ok(())
    }

    #[test]
    fn a_made_column_is_read_by_its_name() -> anyhow::Result<()> {
        let (source, names) = made("documents", &["pnu", "place_id = 'a' AS known"]);
        assert_eq!(names, ["pnu", "known"]);
        assert_eq!(count(&stage("")?, &format!("{source} WHERE known"))?, 1);
        assert_eq!(made("documents", &["pnu"]).0, "documents");
        Ok(())
    }

    #[test]
    fn another_door_s_parcel_is_one_of_the_documents_under_the_same_number() -> anyhow::Result<()> {
        let connection = stage("")?;
        let shows = |rows: &str, by: &str| {
            strangers(
                &connection,
                &format!("SELECT * FROM (VALUES {rows}) AS shown ({by})"),
                by,
            )
        };
        assert_eq!(shows("('9999900000100010000')", "pnu")?, (0, vec![]));
        let placed = "pnu, place_id, place_unit";
        let own = "('9999900000100010000', 'a', '9999900000')";
        assert_eq!(shows(own, placed)?, (0, vec![]));
        // Its former number, another place under the number, and a parcel with no number at all.
        for (rows, first) in [
            (
                "('9999900000100020000', 'a', '9999900000')",
                "9999900000100020000",
            ),
            (
                "('9999900000100010000', 'b', '9999900000')",
                "9999900000100010000",
            ),
            ("(NULL, 'a', '9999900000')", "-"),
        ] {
            let apart = shows(&format!("{own}, {rows}"), placed)?;
            assert_eq!(apart, (1, vec![first.to_owned()]));
            let found = Found {
                doors: BTreeMap::from([("tiles".to_owned(), apart)]),
                ..Found::default()
            };
            let why = format!(
                "{:#}",
                found.hold().expect_err("a stranger holds the bundle")
            );
            assert!(why.contains(&format!("tiles 1 ({first})")), "{why}");
        }
        Ok(())
    }

    /// The compared tables keep versions of their rows, and each says which parcel a row is of.
    #[test]
    fn every_compared_table_says_its_current_parcels() -> anyhow::Result<()> {
        use foundation_publisher_core::by_pnu_gateway_contract::ByPnuLane;

        let lanes = ByPnuLane::all()?.into_iter().map(|lane| lane.gold());
        let boundary = TableName::known("gold.parcel_boundary").context("the tiled parcels")?;
        for table in lanes
            .map(|gold| gold.table_name)
            .chain([boundary, GOLD_PLACE_NUMBER.table_name])
        {
            let contract = contract_of(table.as_str())?;
            assert!(contract.current_row_latest().is_some(), "{table}");
            let numbered = contract.columns.iter().any(|column| column.name == "pnu");
            assert!(numbered, "{table}");
        }
        for (table, columns) in [
            (&GOLD_PLACE_ID_REGISTRY, ["unit", "current_code", "status"]),
            (&GOLD_PLACE_ID_BRIDGE, ["code", "place_id", "valid_to"]),
        ] {
            let contract = contract_of(table.table_name.as_str())?;
            assert!(
                contract.current_row_latest().is_some(),
                "{}",
                table.table_name
            );
            for name in columns {
                assert!(
                    contract.columns.iter().any(|column| column.name == name),
                    "{name}"
                );
            }
        }
        Ok(())
    }
}
