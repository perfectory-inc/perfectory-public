//! `check-parcel-numbers`: what the parcel lane holds before it publishes a new bundle.
//!
//! The bundle's numbers (`gold.place_number`) and documents (the parcel Gold) are compared as whole
//! sets, never by a sample, at the snapshots the bundle was baked from. It is refused when:
//! - a number has no document, or a document's own number does not find it;
//! - a number the served bundle answers is gone and nothing says why: what is gone is counted by
//!   시도 and reason (merged, split, struck from the ledger, not in the ledger), and only a number whose
//!   last parcel no longer stands has one.
//!
//! A listing on sale or under review whose number the bundle does not answer refuses nothing: one listing
//! never holds back the nation's documents. It is reported with why its number is gone. A number a
//! renumbering replaced is still answered, so its listing is none of them.

use std::{collections::BTreeMap, path::Path};

use anyhow::{ensure, Context as _};
use foundation_publisher_by_pnu::by_pnu_serving_pins::pins_at;
use foundation_publisher_core::{lakehouse_catalog::catalog_from_env, ledger_pool};
use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::{table_at, with_contract_columns, DuckDbParquetStage, LakehouseRead},
};
use foundation_shared_kernel::settings;
use lakehouse_domain::{
    LakehouseTableContract, GOLD_PLACE_ID_BRIDGE, GOLD_PLACE_ID_REGISTRY, GOLD_PLACE_NUMBER,
    SILVER_LAND_TRANSFER_HISTORY,
};
use lakehouse_infrastructure::{reader_tag, SnapshotPin};

pub(crate) const PREFIX: &str = "FOUNDATION_PLATFORM_PARCEL_NUMBER_GATE_";
/// The reason of a number that is gone with none.
const UNEXPLAINED: &str = "까닭 없음";
/// Why a listing's number is unanswered when the served bundle does not answer it either.
const NEVER_SERVED: &str = "앞 묶음에도 없음";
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

/// What the comparison found.
#[derive(Debug, Default, Eq, PartialEq, serde::Serialize)]
struct Found {
    numbers: u64,
    documents: u64,
    numbers_without_document: Vec<String>,
    documents_without_number: Vec<String>,
    /// 시도 -> reason -> numbers gone since the served bundle.
    gone: BTreeMap<String, BTreeMap<String, u64>>,
    unexplained: Vec<String>,
    /// The listings whose number the bundle does not answer: listing, number, reason.
    listings_unanswered: Vec<(String, String, String)>,
}

impl Found {
    /// Refuses a bundle that would leave a number unanswered.
    fn hold(&self) -> anyhow::Result<()> {
        for (what, keys) in [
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
                keys.is_empty(),
                "{} {what} ({}); the served bundle stays",
                keys.len(),
                keys.iter()
                    .take(NAMED)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        Ok(())
    }
}

fn keys(connection: &Connection, sql: &str) -> anyhow::Result<Vec<String>> {
    connection
        .prepare(sql)?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()
        .context("DuckDB failed to read the compared keys")
}

fn count(connection: &Connection, table: &str) -> anyhow::Result<u64> {
    let rows: i64 = connection.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
        row.get(0)
    })?;
    Ok(u64::try_from(rows)?)
}

/// Compares `numbers` and `documents` (pnu, place_id, place_unit), `before` (pnu) and `listings`
/// (listing_id, pnu).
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
        numbers_without_document: keys(
            connection,
            "SELECT pnu FROM numbers ANTI JOIN documents USING (place_id, place_unit) ORDER BY pnu",
        )?,
        documents_without_number: keys(
            connection,
            "SELECT pnu FROM documents ANTI JOIN numbers USING (pnu, place_id, place_unit) ORDER BY pnu",
        )?,
        gone,
        unexplained: keys(
            connection,
            &format!("SELECT pnu FROM gone WHERE reason = '{UNEXPLAINED}' ORDER BY pnu"),
        )?,
        listings_unanswered: connection
            .prepare(&format!(
                "SELECT listing_id, pnu, coalesce(reason, '{NEVER_SERVED}') \
                 FROM (FROM listings ANTI JOIN numbers USING (pnu)) LEFT JOIN gone USING (pnu) \
                 ORDER BY listing_id"
            ))?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?,
    })
}

/// The query of `columns` of `contract`'s rows as they stand at `snapshot`.
fn current(
    connection: &Connection,
    contract: &LakehouseTableContract,
    snapshot: SnapshotPin,
    columns: &[&str],
    filter: &str,
) -> anyhow::Result<String> {
    let source = table_at(contract.table_name.as_str(), snapshot)?;
    let latest = contract
        .current_row_latest()
        .with_context(|| format!("{} keeps no row versions", contract.table_name))?;
    Ok(latest.current_rows_sql(
        &with_contract_columns(connection, contract, &source)?,
        columns,
        filter,
    ))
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

/// The listings on sale or under review, each with its number.
async fn listed_numbers() -> anyhow::Result<Vec<(String, String)>> {
    let pool = ledger_pool::connect(&settings::required("DATABASE_URL")?).await?;
    sqlx::query_as(
        "SELECT listing_id::text, body #>> '{parcels,0,pnu}' FROM listing.listing \
         WHERE (publication = 'published' OR revision = 'in_review') AND body #>> '{parcels,0,pnu}' IS NOT NULL",
    )
    .fetch_all(&pool)
    .await
    .context("cannot read the numbers listings stand on")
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
    let gold = contract_of(&setting("GOLD_TABLE")?)?;
    let (gold_at, numbers_at) = (
        snapshot("GOLD_SNAPSHOT_ID")?,
        snapshot("NUMBERS_SNAPSHOT_ID")?,
    );
    // What the served bundle answers: its numbers, or its documents for one baked before them.
    let before = match settings::one(&format!("{PREFIX}SERVED_TABLE"))? {
        Some(table) => Some((contract_of(&table)?, snapshot("SERVED_SNAPSHOT_ID")?)),
        None => None,
    };
    let summary = setting("SUMMARY")?;
    let listings = listed_numbers().await?;
    let catalog = catalog_from_env().await?;
    let history = catalog
        .load_main_snapshot_history(gold.table_name)
        .await?
        .with_context(|| format!("{} has no snapshot", gold.table_name))?;
    let pins = pins_at(&history, gold_at)?;
    let pinned = |contract: &LakehouseTableContract| {
        pins.get(contract.table_name.as_str())
            .map(|at| SnapshotPin::tagged(*at, reader_tag!("foundation-gold-input-")))
            .with_context(|| format!("the parcel Gold pins no {}", contract.table_name))
    };
    let (registry_at, bridge_at) = (
        pinned(&GOLD_PLACE_ID_REGISTRY)?,
        pinned(&GOLD_PLACE_ID_BRIDGE)?,
    );
    let moves_at = catalog
        .load_main_snapshot_history(SILVER_LAND_TRANSFER_HISTORY.table_name)
        .await?
        .and_then(|commits| commits.first().map(|commit| commit.snapshot_id));

    let work = Path::new(&summary)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stage = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    let connection = stage.connection();
    let placed = ["pnu", "place_id", "place_unit"];
    let baking = |at| SnapshotPin::tagged(at, reader_tag!("baking-"));
    let served = match before {
        Some((contract, at)) => current(
            connection,
            contract,
            SnapshotPin::tagged(at, reader_tag!("served-")),
            &["pnu"],
            "TRUE",
        )?,
        None => "SELECT NULL::VARCHAR AS pnu WHERE FALSE".to_owned(),
    };
    connection.execute_batch(&format!(
        "CREATE TABLE numbers AS {}; CREATE TABLE documents AS {}; CREATE TABLE before AS {served}; \
         CREATE TABLE listings (listing_id VARCHAR, pnu VARCHAR);",
        current(connection, &GOLD_PLACE_NUMBER, baking(numbers_at), &placed, "TRUE")?,
        current(connection, gold, baking(gold_at), &placed, "TRUE")?,
    ))?;
    for (listing, pnu) in &listings {
        connection.execute(
            "INSERT INTO listings VALUES (?, ?)",
            foundation_publisher_silver::duckdb::params![listing, pnu],
        )?;
    }
    let found = compare(connection, |connection| {
        let bridge = current(
            connection,
            &GOLD_PLACE_ID_BRIDGE,
            bridge_at,
            &["code", "place_id", "valid_to"],
            "code IN (SELECT pnu FROM lost)",
        )?;
        let registry = current(
            connection,
            &GOLD_PLACE_ID_REGISTRY,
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
        if let Some(at) = moves_at {
            let moves = current(
                connection,
                &SILVER_LAND_TRANSFER_HISTORY,
                SnapshotPin::head(at),
                &["pnu", "transfer_history_seq", "moved_at", "reason"],
                "pnu IN (SELECT pnu FROM lost)",
            )?;
            connection.execute_batch(&format!(
                "INSERT INTO sentences SELECT pnu, reason FROM ({moves}) \
                 QUALIFY row_number() OVER (PARTITION BY pnu \
                   ORDER BY moved_at DESC NULLS LAST, transfer_history_seq DESC) = 1;"
            ))?;
        }
        Ok(())
    })?;
    std::fs::write(&summary, serde_json::to_vec(&found)?)
        .with_context(|| format!("cannot write {summary}"))?;
    println!(
        "{} numbers of {} documents; gone since the served bundle: {}; listings on a number it does not answer: {} {}",
        found.numbers,
        found.documents,
        serde_json::to_string(&found.gone)?,
        found.listings_unanswered.len(),
        serde_json::to_string(
            &found
                .listings_unanswered
                .iter()
                .take(NAMED)
                .collect::<Vec<_>>()
        )?
    );
    found.hold()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(sql: &str) -> anyhow::Result<Connection> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(&format!(
            "CREATE TABLE numbers (pnu VARCHAR, place_id VARCHAR, place_unit VARCHAR); \
             CREATE TABLE documents (pnu VARCHAR, place_id VARCHAR, place_unit VARCHAR); \
             CREATE TABLE before (pnu VARCHAR); CREATE TABLE listings (listing_id VARCHAR, pnu VARCHAR); \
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
        assert_eq!(found.numbers_without_document, ["9999900000100030000"]);
        assert_eq!(found.documents_without_number, ["9999900000100040000"]);
        assert!(found.hold().is_err());
        Ok(())
    }

    #[test]
    fn a_number_gone_from_the_served_bundle_is_counted_by_its_reason() -> anyhow::Result<()> {
        let served = "INSERT INTO before VALUES ('9999900000100010000'), ('9999900000100050000'), \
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
        assert_eq!(found.unexplained, ["9999900000100080000"]);
        assert!(found.hold().is_err());
        Ok(())
    }

    #[test]
    fn a_listing_whose_number_is_gone_is_reported_and_holds_no_bundle_back() -> anyhow::Result<()> {
        // `l1` stands on the number a one-to-one renumbering replaced, `l2` on a merged one, `l3` on one never answered.
        let found = compare(
            &stage(
                "INSERT INTO before VALUES ('9999900000100020000'), ('9999900000100050000'); \
                 INSERT INTO listings VALUES ('l1', '9999900000100020000'), \
                   ('l2', '9999900000100050000'), ('l3', '9999900000100090000');",
            )?,
            |connection| {
                connection.execute_batch(
                    "INSERT INTO holders VALUES ('9999900000100050000', 'historic'); \
                     INSERT INTO sentences VALUES ('9999900000100050000', '1번에 합병되어 말소');",
                )?;
                Ok(())
            },
        )?;
        found.hold()?;
        let reported: Vec<(&str, &str)> = found
            .listings_unanswered
            .iter()
            .map(|(listing, _, reason)| (listing.as_str(), reason.as_str()))
            .collect();
        assert_eq!(reported, [("l2", "합쳐짐"), ("l3", NEVER_SERVED)]);
        Ok(())
    }
}
