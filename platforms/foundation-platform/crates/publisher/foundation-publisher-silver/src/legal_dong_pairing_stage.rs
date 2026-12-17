//! The lakehouse side of the 법정동 code-change pairing, on `DuckDB` (root ADR-0143, ADR-0145,
//! ADR-0559).
//!
//! The pairing's rules are plain Python (`legal_dong_code_change_pairs.py`); they read and write
//! the lakehouse through files in the run's work folder. This stage writes the files the rules
//! read (the full-table snapshot, the changes already recorded, the official parcel-number links
//! of the pairing window, the parcels of the editions that bracket a change) and stages the rows
//! the rules decided to append to `silver.legal_dong_code_change`. It was the Spark session of
//! that job. Which parcels are read is the request file's. The rules are moving into
//! [`crate::legal_dong_pairing_rules`], one at a time against the Python's recorded answers (SSOT 25).
//!
//! The file names are the Python module's constants of the same names.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{BufWriter, Write as _},
    path::Path,
};

use anyhow::{bail, ensure, Context};
use chrono::NaiveDate;
use lakehouse_domain::LakehouseTableContract;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use foundation_publisher_core::acceptance_gates::Bound;

use crate::{
    data_go_kr_file_data_stage::{column_names, count, literal},
    duckdb_parquet_stage::{with_contract_columns, DuckDbParquetStage},
};

/// The full-table snapshots the pairing reads one of.
pub const SNAPSHOT_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.table_name;
/// The one record of code changes: read, and the only table the pairing appends to.
pub const CHANGE_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_CHANGE.table_name;
/// The official parcel-number history whose links are the official step.
pub const HISTORY_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_PARCEL_NUMBER_CHANGE_HISTORY.table_name;
/// The parcel editions whose 지번 sets bracket a change.
pub const PARCEL_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_PARCEL_BOUNDARIES.table_name;
/// The 시군구 crosswalk (root ADR-0635).
///
/// One build of the change table's 시군구 view per distinct projection.
pub const CROSSWALK_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_SIGUNGU_CROSSWALK.table_name;

/// `snapshot.json`: the rows of one full-table snapshot.
pub const SNAPSHOT_FILE: &str = "snapshot.json";
/// `recorded.json`: every recorded change.
pub const RECORDED_FILE: &str = "recorded.json";
/// `official-links.txt`: `OLD_PNU NEW_PNU YYYYMMDD` per line.
pub const LINKS_FILE: &str = "official-links.txt";
/// `parcel-requests.json`: the parcel reads the rules ask for.
pub const REQUESTS_FILE: &str = "parcel-requests.json";
/// `parcels.json`: the answer to each request, in order.
pub const PARCELS_FILE: &str = "parcels.json";
/// `append.jsonl`: the rows the rules decided to append, in load order.
pub const APPEND_FILE: &str = "append.jsonl";
/// `held.json`: the change table as it stands after the append.
pub const HELD_FILE: &str = "held.json";
/// `appended.json`: what the append did and the snapshot it left.
pub const APPENDED_FILE: &str = "appended.json";
/// `python-validate.json`: what the Python rules judged in a shadow run (`--validate-only`).
pub const PYTHON_VALIDATE_FILE: &str = "python-validate.json";
/// `rust-validate.json`: what the Rust rules judged of the same folder.
pub const RUST_VALIDATE_FILE: &str = "rust-validate.json";
/// `shadow.json`: where the two differ, and how many rows the Rust rules would append.
pub const SHADOW_FILE: &str = "shadow.json";

/// `contract`'s table at the snapshot `head`, with every contract column: the relation the
/// exports read.
///
/// # Errors
/// `DuckDB` cannot describe the table at that snapshot.
pub fn at_head(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    head: i64,
) -> anyhow::Result<String> {
    let pinned = crate::duckdb_parquet_stage::table_at(
        contract.table_name.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    with_contract_columns(stage.connection(), contract, &pinned)
}

/// Writes the rows of `query` to `path`, one JSON object per row (`to_json`): as one JSON array,
/// or one object per line. Returns how many. The file is written here, not by `DuckDB`: the
/// stage's `DuckDB` reads and writes no file outside its own directory.
fn write_rows(
    stage: &DuckDbParquetStage,
    query: &str,
    path: &Path,
    array: bool,
    mut seen: impl FnMut(&str),
) -> anyhow::Result<u64> {
    let mut file = BufWriter::new(
        File::create(path).with_context(|| format!("cannot write {}", path.display()))?,
    );
    let mut rows = 0_u64;
    if array {
        file.write_all(b"[")?;
    }
    stage.each_json_row(query, |row| {
        if array && rows > 0 {
            file.write_all(b",\n")?;
        }
        file.write_all(row.as_bytes())?;
        if !array {
            file.write_all(b"\n")?;
        }
        seen(&row);
        rows += 1;
        Ok(())
    })?;
    if array {
        file.write_all(b"]\n")?;
    }
    file.flush()
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(rows)
}

/// `snapshot.json`: the six columns the rules read of the snapshot taken on `snapshot_date` from
/// the Bronze object `record`. Returns the row count.
///
/// # Errors
/// `DuckDB` fails the read or the write.
pub fn export_snapshot(
    stage: &DuckDbParquetStage,
    source: &str,
    snapshot_date: NaiveDate,
    record: &str,
    directory: &Path,
) -> anyhow::Result<u64> {
    write_rows(
        stage,
        &format!(
            "SELECT region_cd, full_name, status, parent_cd, created_date, abolished_date FROM {source} \
             WHERE snapshot_date = DATE '{date}' AND source_record_id = {record}",
            date = snapshot_date.format("%Y-%m-%d"),
            record = literal(record),
        ),
        &directory.join(SNAPSHOT_FILE),
        true,
        |_| {},
    )
}

/// Every row of the change table as one JSON array in `file`; returns the row count.
///
/// `recorded.json` before the run, `held.json` after its append. The instant is ISO text. A
/// table nothing was written to (`source` is `None`) is an empty array.
///
/// # Errors
/// `DuckDB` fails the read or the write.
pub fn export_changes(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    source: Option<&str>,
    directory: &Path,
    file: &str,
) -> anyhow::Result<u64> {
    let path = directory.join(file);
    let Some(source) = source else {
        std::fs::write(&path, "[]\n")
            .with_context(|| format!("cannot write {}", path.display()))?;
        return Ok(0);
    };
    let columns = contract
        .columns
        .iter()
        .map(|column| match column.logical_type {
            // Read as its microseconds: no time zone database is loaded in the stage.
            "timestamp" => format!(
                "strftime(make_timestamp(epoch_us({name})), '%Y-%m-%dT%H:%M:%SZ') AS {name}",
                name = column.name
            ),
            _ => column.name.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    write_rows(
        stage,
        &format!("SELECT {columns} FROM {source}"),
        &path,
        true,
        |_| {},
    )
}

/// `official-links.txt`: one `OLD_PNU NEW_PNU YYYYMMDD` line per link; returns the line count.
///
/// The distinct links of every row of the history not quarantined, of every date (root ADR-0150
/// 2026-12-09 addendum: no floor):
/// the table's one reader (its contract's `canonical_reader`). The
/// table is events (root ADR-0318 §8): a load appends only the events it does not hold, so no
/// file is the whole history and none is picked.
///
/// # Errors
/// `DuckDB` fails the read or the write.
pub fn export_official_links(
    stage: &DuckDbParquetStage,
    source: &str,
    directory: &Path,
) -> anyhow::Result<u64> {
    let path = directory.join(LINKS_FILE);
    let mut file = BufWriter::new(
        File::create(&path).with_context(|| format!("cannot write {}", path.display()))?,
    );
    let mut rows = 0_u64;
    stage.each_json_row(
        &format!(
            "SELECT DISTINCT old_pnu || ' ' || new_pnu || ' ' || strftime(changed_on, '%Y%m%d') AS link \
             FROM {source} WHERE changed_on IS NOT NULL AND coalesce(quarantine_reason, '') = '' ORDER BY 1"
        ),
        |row| {
            let row: Value = serde_json::from_str(&row)?;
            let link = row["link"].as_str().context("a link is no text")?;
            writeln!(file, "{link}")?;
            rows += 1;
            Ok(())
        },
    )?;
    file.flush()
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(rows)
}

/// One parcel read the rules ask for (`parcel-requests.json`).
#[derive(Debug, Deserialize)]
pub struct ParcelRequest {
    /// The edition's name, for the answer's file.
    pub edition: String,
    /// `source_snapshot_id` of the edition's rows.
    pub snapshot_id: String,
    /// The 법정동 codes whose parcels are read.
    pub codes: Vec<String>,
    /// The earlier request whose parcels' 지번 bound this one, when it is the later edition.
    pub lots_of: Option<usize>,
}

/// The answer to one request (`parcels.json`).
#[derive(Debug, Serialize)]
pub struct ParcelAnswer {
    /// Whether the parcel table holds any row of the edition: an edition not loaded is not "no
    /// parcels".
    pub present: bool,
    /// The file of its rows (`pnu`, `jibun`, `wkb` as base64 per line), when any were asked for.
    pub file: Option<String>,
    /// How many rows the file holds.
    pub rows: u64,
}

/// Answers every request of `parcel-requests.json` and writes `parcels.json`.
///
/// Each answer holds the edition's parcels with a boundary under the request's codes; for a later
/// edition, only those whose 지번 the earlier request's answer holds (a superset of what the rules
/// keep: they apply their own filter to the file). The 지목 and the area are the rules' to read
/// from `jibun` and the boundary.
///
/// `sido`, when given, keeps only the codes under that 시도: a shadow run reads one 시도's parcels.
///
/// # Errors
/// The request file is not the rules', a request names a later one, or `DuckDB` fails.
pub fn export_parcels(
    stage: &DuckDbParquetStage,
    source: &str,
    directory: &Path,
    sido: Option<&str>,
) -> anyhow::Result<Vec<ParcelAnswer>> {
    let mut requests: Vec<ParcelRequest> = serde_json::from_slice(
        &std::fs::read(directory.join(REQUESTS_FILE))
            .with_context(|| format!("cannot read {REQUESTS_FILE}"))?,
    )
    .with_context(|| format!("{REQUESTS_FILE} is not the rules' request list"))?;
    if let Some(sido) = sido {
        for request in &mut requests {
            request.codes.retain(|code| code.starts_with(sido));
        }
    }
    let connection = stage.connection();
    let mut answers: Vec<ParcelAnswer> = Vec::with_capacity(requests.len());
    // The requests a later one is bound by: their answers' 지번 are kept as a table.
    let binding = requests
        .iter()
        .filter_map(|request| request.lots_of)
        .collect::<BTreeSet<_>>();
    for (index, request) in requests.iter().enumerate() {
        let edition = literal(&request.snapshot_id);
        let present = connection
            .prepare(&format!(
                "SELECT 1 FROM {source} WHERE source_snapshot_id = {edition} LIMIT 1"
            ))?
            .exists([])?;
        let bound = match request.lots_of {
            None => Some(String::new()),
            Some(earlier) => {
                ensure!(earlier < index, "request {index} is bound by a later one");
                // No file: the earlier edition is not loaded or held nothing, so no 지번 is asked for.
                answers[earlier].file.as_ref().map(|_| {
                    format!(
                        " AND is_pnu(pnu) \
                         AND substr(pnu, 11, 9) IN (SELECT lot FROM pair_lots_{earlier})"
                    )
                })
            }
        };
        let (Some(bound), true, false) = (bound, present, request.codes.is_empty()) else {
            answers.push(ParcelAnswer {
                present,
                file: None,
                rows: 0,
            });
            continue;
        };
        connection
            .execute_batch("CREATE OR REPLACE TEMP TABLE pair_codes (code VARCHAR NOT NULL)")?;
        {
            let mut appender = connection.appender("pair_codes")?;
            for code in &request.codes {
                appender.append_row([code])?;
            }
            appender.flush()?;
        }
        let file = format!("parcels-{index}-{}.jsonl", request.edition);
        let mut lots = BTreeSet::new();
        let keep_lots = binding.contains(&index);
        let rows = write_rows(
            stage,
            &format!(
                "SELECT pnu, jibun, to_base64(geometry_wkb) AS wkb FROM {source} \
                 WHERE source_snapshot_id = {edition} AND geometry_wkb IS NOT NULL \
                 AND substr(pnu, 1, 10) IN (SELECT code FROM pair_codes){bound}"
            ),
            &directory.join(&file),
            false,
            |row| {
                if keep_lots {
                    if let Some(lot) = lot_of(row) {
                        lots.insert(lot.to_owned());
                    }
                }
            },
        )
        .with_context(|| format!("cannot export the parcels of {}", request.edition))?;
        if keep_lots {
            connection.execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE pair_lots_{index} (lot VARCHAR NOT NULL)"
            ))?;
            let mut appender = connection.appender(&format!("pair_lots_{index}"))?;
            for lot in &lots {
                appender.append_row([lot])?;
            }
            appender.flush()?;
        }
        answers.push(ParcelAnswer {
            present,
            file: Some(file),
            rows,
        });
    }
    let path = directory.join(PARCELS_FILE);
    std::fs::write(&path, serde_json::to_vec(&answers)?)
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(answers)
}

/// The acceptance gate on an edition's boundaries that are not polygons.
pub const POLYGON_GATE: &str = "legal_dong_pairing_land_polygons";

/// The rows read and skipped (a boundary that is not a polygon) of each edition read: the measure of
/// [`POLYGON_GATE`].
pub type PolygonCounts = BTreeMap<String, (u64, u64)>;

/// One edition's parcels as [`crate::legal_dong_pairing_rules::edition_evidence`] asks for them.
///
/// Read from the parcel table `source`: `None` when it holds no row of the edition (an edition not
/// loaded is not "no parcels"), else (PNU, 지목, area m²) of the rows with a boundary under `codes`
/// (and with a 지번 in `lots`, when given).
///
/// The 지목 is what the 연속지적도 writes after the lot number (`123-4대`). The area is the
/// boundary's on the WGS84 ellipsoid (`ST_Area_Spheroid`, `GeographicLib`); both editions are
/// measured the same way, read as (longitude, latitude): `DuckDB` 2.0 refuses the spheroid until
/// `geometry_always_xy` is set, and the test's known square checks the order. A boundary that is
/// not a polygon cannot be the same land: it is skipped and counted in `counts`, and an edition
/// whose share skipped so far (all its reads) is past `bound` refuses the run, since then the
/// column, not a few rows, is wrong.
///
/// # Errors
/// The contract holds no such edition, the share skipped is past `bound`, or `DuckDB` fails.
#[allow(clippy::too_many_arguments)] // shortcut: one read's inputs; a struct when a second caller appears
pub fn read_edition_parcels(
    stage: &DuckDbParquetStage,
    source: &str,
    contract: &Value,
    bound: Bound,
    counts: &mut PolygonCounts,
    edition: &str,
    codes: &BTreeSet<String>,
    lots: Option<&BTreeSet<String>>,
) -> anyhow::Result<Option<Vec<(String, String, f64)>>> {
    let snapshot = literal(&crate::vworld_parcel_editions::snapshot_id(
        contract, edition,
    )?);
    let connection = stage.connection();
    if !connection
        .prepare(&format!(
            "SELECT 1 FROM {source} WHERE source_snapshot_id = {snapshot} LIMIT 1"
        ))?
        .exists([])?
    {
        return Ok(None);
    }
    if codes.is_empty() || lots.is_some_and(BTreeSet::is_empty) {
        return Ok(Some(Vec::new()));
    }
    connection.execute_batch("SET geometry_always_xy = true")?;
    for (table, values) in [("pair_codes", Some(codes)), ("pair_lots", lots)] {
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {table} (value VARCHAR NOT NULL)"
        ))?;
        let mut appender = connection.appender(table)?;
        for value in values.into_iter().flatten() {
            appender.append_row([value])?;
        }
        appender.flush()?;
    }
    let lot_filter = if lots.is_some() {
        " AND is_pnu(pnu) AND substr(pnu, 11, 9) IN (SELECT value FROM pair_lots)"
    } else {
        ""
    };
    let mut statement = connection.prepare(&format!(
        "WITH read AS (SELECT pnu, jibun, ST_GeomFromWKB(geometry_wkb) AS boundary FROM {source} \
           WHERE source_snapshot_id = {snapshot} AND geometry_wkb IS NOT NULL \
           AND substr(pnu, 1, 10) IN (SELECT value FROM pair_codes){lot_filter}) \
         SELECT pnu, regexp_extract(coalesce(jibun, ''), '([가-힣]+)\\s*$', 1), \
           CASE WHEN ST_GeometryType(boundary)::VARCHAR IN ('POLYGON', 'MULTIPOLYGON') \
             THEN ST_Area_Spheroid(boundary) END \
         FROM read"
    ))?;
    let read = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<f64>>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let kept: Vec<_> = read
        .iter()
        .filter_map(|(pnu, jimok, area)| area.map(|area| (pnu.clone(), jimok.clone(), area)))
        .collect();
    let skipped = read.len() - kept.len();
    let counted = counts.entry(edition.to_owned()).or_default();
    counted.0 += read.len() as u64;
    counted.1 += skipped as u64;
    // The edition's share so far, not this read's: a read bounded to a few lots is no sample.
    let (total, not_polygons) = *counted;
    #[allow(clippy::cast_precision_loss)] // a share of row counts
    let share = not_polygons as f64 / total.max(1) as f64;
    ensure!(
        skipped == 0 || bound.admits(share),
        "{edition}: {not_polygons} of {total} parcel boundaries read are not polygons; the \
         acceptance gate {POLYGON_GATE} admits {bound}"
    );
    Ok(Some(kept))
}

/// The 지번 (ledger kind, 본번, 부번: the PNU's last nine digits) of an exported parcel row, when
/// its PNU is 19 digits: what bounds a later edition's read.
fn lot_of(row: &str) -> Option<&str> {
    let pnu = row.strip_prefix("{\"pnu\":\"")?.get(..19)?;
    pnu.bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| &pnu[10..])
}

/// One load of `append.jsonl`: a steward decision file, or the run's changes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppendUnit {
    /// Its `derivation_run_id`: the load unit the table records.
    pub unit: String,
    /// Whether its rows are steward rows (else the run's changes).
    pub steward: bool,
    /// How many rows it holds.
    pub rows: u64,
}

/// `pair_append`: the rows of `append.jsonl` as the table's columns (and `seq`, `what`); returns
/// the load units in the order the rules wrote them.
///
/// # Errors
/// A unit holds both steward rows and changes, or `DuckDB` fails.
pub fn stage_append(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    directory: &Path,
) -> anyhow::Result<Vec<AppendUnit>> {
    let path = directory.join(APPEND_FILE);
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("cannot read {}", path.display()))?;
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let texts = contract
        .columns
        .iter()
        .filter(|column| column.logical_type != "timestamp")
        .map(|column| column.name)
        .collect::<Vec<_>>();
    let connection = stage.connection();
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE pair_append_read ({}, seq BIGINT NOT NULL, \
             recorded_at_us BIGINT NOT NULL, what VARCHAR NOT NULL)",
            texts
                .iter()
                .map(|name| format!("{name} VARCHAR"))
                .collect::<Vec<_>>()
                .join(", ")
        ))
        .context("DuckDB failed to make the table of rows to append")?;
    {
        let mut appender = connection.appender("pair_append_read")?;
        for (number, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let row: Value = serde_json::from_str(line)
                .with_context(|| format!("{APPEND_FILE}:{} is not JSON", number + 1))?;
            let mut values: Vec<duckdb::types::Value> = texts
                .iter()
                .map(|name| {
                    row[*name]
                        .as_str()
                        .map_or(duckdb::types::Value::Null, |text| {
                            duckdb::types::Value::Text(text.to_owned())
                        })
                })
                .collect();
            for name in ["seq", "recorded_at_us"] {
                values.push(duckdb::types::Value::BigInt(
                    row[name]
                        .as_i64()
                        .with_context(|| format!("{APPEND_FILE}:{} names no {name}", number + 1))?,
                ));
            }
            values.push(duckdb::types::Value::Text(
                row["what"]
                    .as_str()
                    .with_context(|| format!("{APPEND_FILE}:{} names no what", number + 1))?
                    .to_owned(),
            ));
            appender.append_row(duckdb::appender_params_from_iter(values))?;
        }
        appender.flush()?;
    }
    let columns = contract
        .columns
        .iter()
        .map(|column| match column.logical_type {
            "timestamp" => format!("to_timestamp(recorded_at_us // 1000000) AS {}", column.name),
            _ => column.name.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE pair_append AS SELECT {columns}, seq, what FROM pair_append_read"
        ))
        .context("DuckDB failed to read the rows to append")?;
    append_units(stage)
}

/// The load units of `pair_append`, in the order the rules wrote them.
fn append_units(stage: &DuckDbParquetStage) -> anyhow::Result<Vec<AppendUnit>> {
    let units = stage
        .connection()
        .prepare(
            "SELECT derivation_run_id, min(what), max(what), count(*) FROM pair_append \
             GROUP BY derivation_run_id ORDER BY min(seq)",
        )?
        .query_map([], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    units
        .into_iter()
        .map(|(unit, first, last, rows)| {
            let unit = unit.context("a row to append names no derivation_run_id")?;
            ensure!(
                first == last && matches!(first.as_deref(), Some("steward" | "change")),
                "the load unit {unit} is not steward rows or changes alone"
            );
            Ok(AppendUnit {
                steward: first.as_deref() == Some("steward"),
                rows: u64::try_from(rows)?,
                unit,
            })
        })
        .collect()
}

/// `pair_unit`: the rows of one load unit of `pair_append`, as the table's columns.
///
/// # Errors
/// `DuckDB` fails, or the unit lost rows.
pub fn stage_unit(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    unit: &AppendUnit,
) -> anyhow::Result<()> {
    stage
        .connection()
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE pair_unit AS SELECT {columns} FROM pair_append \
             WHERE derivation_run_id = {unit} ORDER BY seq",
            columns = column_names(contract).join(", "),
            unit = literal(&unit.unit),
        ))
        .context("DuckDB failed to stage a load unit")?;
    ensure!(
        count(stage, "pair_unit")? == unit.rows,
        "the load unit {} lost rows",
        unit.unit
    );
    Ok(())
}

/// The newest full table `source` holds: its day and Bronze key.
///
/// `source` is the snapshot table, pinned. `None` when it holds none.
///
/// # Errors
/// Two tables on the newest day: which one to pair is a person's call, not this command's. Or
/// `DuckDB` fails.
pub fn newest_snapshot(
    stage: &DuckDbParquetStage,
    source: &str,
) -> anyhow::Result<Option<(NaiveDate, String)>> {
    let mut statement = stage.connection().prepare(&format!(
        "SELECT DISTINCT strftime(snapshot_date, '%Y-%m-%d'), source_record_id FROM {source} \
         WHERE snapshot_date = (SELECT max(snapshot_date) FROM {source}) ORDER BY 2"
    ))?;
    let newest = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    match newest.as_slice() {
        [] => Ok(None),
        [(day, record)] => Ok(Some((
            NaiveDate::parse_from_str(day, "%Y-%m-%d")?,
            record.clone(),
        ))),
        [(day, _), ..] => bail!(
            "{SNAPSHOT_TABLE} holds {} tables on {day}: {:?}; which one to pair is a person's call",
            newest.len(),
            newest.iter().map(|(_, record)| record).collect::<Vec<_>>()
        ),
    }
}

/// One build of the crosswalk, staged as the temp table `crosswalk_build`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CrosswalkBuild {
    /// The SHA-256 of what the build holds: the same projection is the same build.
    pub build_id: String,
    /// Its rows.
    pub rows: u64,
}

/// The crosswalk rows of the projection: level, old code, new code, effective date, source.
fn crosswalk_rows(projection: &Value) -> anyhow::Result<Vec<[Option<String>; 5]>> {
    let text = |value: &Value, name: &str| {
        value[name]
            .as_str()
            .map(str::to_owned)
            .with_context(|| format!("the projection names no {name}"))
    };
    // A field the rules leave empty is no value.
    let optional = |value: &Value, name: &str| {
        value[name]
            .as_str()
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let list = |value: &Value, name: &str| {
        value[name]
            .as_array()
            .cloned()
            .with_context(|| format!("the projection names no {name} list"))
    };
    let mut rows: Vec<[Option<String>; 5]> = Vec::new();
    for sido in list(projection, "sido")? {
        let new_code = text(&sido, "new_code")?;
        for old in list(&sido, "old_codes")? {
            let old = old.as_str().context("a sido old code is not text")?;
            rows.push([
                Some("sido".to_owned()),
                Some(old.to_owned()),
                Some(new_code.clone()),
                optional(&sido, "effective_date"),
                None,
            ]);
        }
    }
    for pair in list(projection, "sigungu")? {
        rows.push([
            Some("sigungu".to_owned()),
            Some(text(&pair, "old_code")?),
            Some(text(&pair, "new_code")?),
            optional(&pair, "effective_date"),
            optional(&pair, "source"),
        ]);
    }
    Ok(rows)
}

/// Stages the projection the rules wrote as one build of the crosswalk.
///
/// The rows are `contract`'s columns, in the temp table `crosswalk_build`: a `sido` row per
/// superseded 시도 code, a `sigungu` row per pair (`--projection-output`).
///
/// The build id hashes the rows and the snapshots they were built from, not when: a pairing that
/// finds the same view again makes the same build, which the table records once.
///
/// # Errors
/// The projection lacks a field, or `DuckDB` fails.
pub fn stage_crosswalk(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    projection: &Value,
) -> anyhow::Result<CrosswalkBuild> {
    let text = |name: &str| {
        projection[name]
            .as_str()
            .map(str::to_owned)
            .with_context(|| format!("the projection names no {name}"))
    };
    let snapshot_date = text("legal_dong_snapshot_date")?;
    let snapshot_record = text("legal_dong_snapshot_record")?;
    let change_snapshot = text("change_table_snapshot_id")?;
    let built_at = chrono::DateTime::parse_from_rfc3339(&text("built_at_utc")?)
        .context("the projection's built_at_utc is not RFC 3339")?
        .timestamp();
    let mut rows = crosswalk_rows(projection)?;
    rows.sort();
    let build_id = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&serde_json::json!([
            snapshot_date,
            snapshot_record,
            change_snapshot,
            rows
        ]))?)
    );
    let connection = stage.connection();
    connection
        .execute_batch(
            "CREATE OR REPLACE TEMP TABLE crosswalk_read (level VARCHAR, old_code VARCHAR, \
             new_code VARCHAR, effective_date VARCHAR, source VARCHAR)",
        )
        .context("DuckDB failed to make the crosswalk rows")?;
    {
        let mut appender = connection.appender("crosswalk_read")?;
        for row in &rows {
            appender.append_row(duckdb::appender_params_from_iter(row.iter().map(|value| {
                value
                    .clone()
                    .map_or(duckdb::types::Value::Null, duckdb::types::Value::Text)
            })))?;
        }
        appender.flush()?;
    }
    let values = [
        ("build_id", literal(&build_id)),
        ("legal_dong_snapshot_date", literal(&snapshot_date)),
        ("legal_dong_snapshot_record", literal(&snapshot_record)),
        ("change_table_snapshot_id", literal(&change_snapshot)),
        ("built_at_utc", format!("to_timestamp({built_at})")),
    ];
    let columns = column_names(contract)
        .into_iter()
        .map(|name| {
            values
                .iter()
                .find(|(column, _)| *column == name)
                .map_or_else(
                    || name.to_owned(),
                    |(_, value)| format!("{value} AS {name}"),
                )
        })
        .collect::<Vec<_>>()
        .join(", ");
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE crosswalk_build AS SELECT {columns} FROM crosswalk_read \
             ORDER BY level, old_code, new_code"
        ))
        .context("DuckDB failed to stage the crosswalk build")?;
    Ok(CrosswalkBuild {
        build_id,
        rows: count(stage, "crosswalk_build")?,
    })
}

#[cfg(test)]
mod tests;
