//! Loads the broker sign-up roster from Silver, by changed office only.
//!
//! The changed offices are the keys of the Silver rows at or after the last load's watermark, read
//! at one pinned snapshot of each table; their current rows come from the contract's newest-per-key
//! rule, rendered by `LakehouseCurrentRowLatest::current_rows_sql`. Each batch of offices is
//! one transaction that retires their roster rows, inserts their current rows and records the
//! batch; the last batch completes the load. A run stopped at its limit keeps its batches and the
//! next run goes on with the offices they did not hold. The first load has no
//! watermark and reads every office: the declared exception.
//!
//! The Silver tables are read by the publisher's own `DuckDB` at the snapshot
//! the catalog's REST history names as `main`'s head, through the AWS lane's Lakekeeper client and the
//! read credential the catalog vends (`LakehouseReader`). Measured 2026-11-18 on the host against Trino at
//! the same pinned snapshots: the same 106,319 current offices and 178,973 current members, the same
//! changed-key counts (content digests equal), 4-5 s against Trino's 2 s.
//!
//! Each changed office is placed as every Silver load places an address: its 지번 address, else its
//! road address, through the one place-identity resolver (`place_identity_stage::place_addresses`)
//! to a PNU, and that PNU to the place id the place-id bridge holds (`place_id_join`). An office
//! the resolver cannot place is loaded all the same, with no place id and the reason: the roster
//! answers the sign-up check by name and number, and a place is a signal beside it. Its 동·층·호 is
//! `unit_key`'s, the one form a business's address is compared in.
//!
//! Where an office stands is an answer of the tables its address is placed through, so each load writes down their
//! heads (`place_inputs`). A run that finds one moved places every office again and loads those that stand elsewhere
//! now with the changed ones: an office's own row does not change when its road address gets a lot.
//!
//! Each run first places the addresses the member service left for it, the same way and with the same pins, each in
//! its own row: a business claim's (`member.claim`), which the member service then decides against the roster
//! (`x-member.broker_office`), and the one read off a title deed or a power of attorney (`member.document_reading`),
//! which staff compare with the listing's place. The lane observes the head of both (`collect.observed_sources`
//! `business_claims`), so a new address starts it and is placed within minutes whether or not the roster changed.
//!
//! A file cut short says that offices are gone which are not. A district that loses more than [`MISSING_OVER`] of its
//! offices and more than [`MISSING_OVER_PERCENT`] percent of them in one load is written down with that load
//! (`member.roster_gap`): its missing offices keep what the roster last said, and each run names it for a person
//! (`findings.to_see`) until they are back.
//!
//! What the roster says of an office we hold is in the office's own row (`member.organization`): the database counts it
//! (`member.organization_standing`) as the transaction that completes a load commits, after that load's gaps are noted.
//!
//! It runs as the AWS lane `real_estate_broker_lookup_load` and writes
//! the roster in the AWS ledger, which it fills from Silver by its own first load: the roster is not the
//! record, the Silver tables are. Its result is the run's outcome (`changed`, `unchanged`, or `waiting`
//! while a broker Silver table holds no rows yet) with the load's counts as its summary.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{bail, Context};
use catalog_domain::real_estate_broker::{name_key, number_key, unit_key};
use foundation_publisher_core::code_change;
use foundation_publisher_silver::duckdb_parquet_stage::LAKEHOUSE_CATALOG;
use foundation_publisher_silver::input_source::{InputPins, Source};
use foundation_publisher_silver::place_follow::PlacedBy;
use foundation_publisher_silver::place_id_join::{place_ids_sql, BRIDGE_SOURCE};
use foundation_publisher_silver::place_identity_stage::{self, PlacePins};
use foundation_publisher_silver::silver_load_pass;
use lakehouse_domain::lakehouse::LakehouseTableContract;
use lakehouse_domain::{
    industrial_complex_lakehouse_contract_by_table_name, SILVER_BUILDING_REGISTER_TITLES,
    SILVER_REAL_ESTATE_BROKER_MEMBER, SILVER_REAL_ESTATE_BROKER_OFFICE,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::{Connection, PgConnection, Row};

use crate::gold_versions_support::served_edition;
use crate::handoff_object_support::copy_text_escape;
use crate::lakehouse_reader::{self, LakehouseReader};
use foundation_shared_kernel::settings;

/// Where the `DuckDB` the load reads with keeps its database and spill (the job's state root).
const WORK_ENV: &str = "FOUNDATION_PLATFORM_REAL_ESTATE_BROKER_LOOKUP_WORK";
/// Changed offices per query, so one statement stays a few tens of kilobytes.
const KEYS_PER_QUERY: usize = 500;
/// Offices per committed batch: the first load's 106,429 offices are six batches, and a run stopped
/// at its limit keeps every batch it committed.
const OFFICES_PER_BATCH: usize = 20_000;
/// A district loses an office or two in a month; more than this many of them, and more than this share, at once is a file
/// cut short (coordinator 2026-12-24).
const MISSING_OVER: i64 = 10;
const MISSING_OVER_PERCENT: i64 = 5;
/// The offices `f` that left the roster open and are neither back nor in another district, where one is the same by its
/// representative or its name as `member.organization_standing` says: old numbers repeat between districts.
const MISSING: &str = "f.status_name IS DISTINCT FROM '폐업' AND NOT EXISTS (\
    SELECT FROM member.real_estate_broker_office here WHERE here.retired_by_load_id IS NULL \
       AND here.sigungu_code = f.sigungu_code AND here.registration_no = f.registration_no) AND NOT EXISTS (\
    SELECT FROM member.real_estate_broker_office moved WHERE moved.retired_by_load_id IS NULL \
       AND moved.registration_key = f.registration_key AND moved.status_name IS DISTINCT FROM '폐업' \
       AND (replace(moved.representative_name, ' ', '') = replace(f.representative_name, ' ', '') \
            OR replace(moved.office_name, ' ', '') = replace(f.office_name, ' ', '')))";
/// The watermark of a load that has not completed once: every Silver row is at or after it.
const UNLOADED_WATERMARK: &str = "1970-01-01 00:00:00";

const OFFICE_COLUMNS: &[&str] = &[
    "sigungu_code",
    "registration_no",
    "office_name",
    "status_code",
    "status_name",
    "data_reference_date",
    "representative_name",
    "phone_number",
    "jibun_address",
    "road_address",
];
/// The address columns an office is placed by, the first first.
const ADDRESS_COLUMNS: [&str; 2] = ["jibun_address", "road_address"];
const MEMBER_COLUMNS: &[&str] = &[
    "sigungu_code",
    "registration_no",
    "member_name",
    "member_kind_code",
    "member_kind_name",
    "license_no",
    "position_code",
    "position_name",
    "data_reference_date",
];

type OfficeKey = (String, String);
/// Where a row of an office stands: its PNU, its place id, why it has none.
type Place = (Option<String>, Option<String>, Option<String>);

#[derive(Deserialize)]
struct ChangedKey {
    sigungu_code: String,
    registration_no: String,
    newest: String,
}

#[derive(Deserialize)]
struct NewestFile {
    file: Option<String>,
}

#[derive(Deserialize)]
struct OfficeRow {
    sigungu_code: String,
    registration_no: String,
    office_name: Option<String>,
    status_code: Option<String>,
    status_name: Option<String>,
    data_reference_date: Option<String>,
    representative_name: Option<String>,
    phone_number: Option<String>,
    jibun_address: Option<String>,
    road_address: Option<String>,
    /// The PNU the resolver placed the office on.
    pnu: Option<String>,
    place_id: Option<String>,
    /// Why the office has no place id: the resolver's reason, or `no_place_id` for a PNU the
    /// bridge holds no id of.
    place_unresolved_reason: Option<String>,
}

#[derive(Deserialize)]
struct MemberRow {
    sigungu_code: String,
    registration_no: String,
    member_name: Option<String>,
    member_kind_code: Option<String>,
    member_kind_name: Option<String>,
    license_no: Option<String>,
    position_code: Option<String>,
    position_name: Option<String>,
    data_reference_date: Option<String>,
}

/// One Silver table at the snapshot this load pinned.
struct Pinned {
    contract: &'static LakehouseTableContract,
    snapshot_id: i64,
}

impl Pinned {
    fn source(&self) -> anyhow::Result<String> {
        lakehouse_reader::source(self.contract.table_name.as_str(), Some(self.snapshot_id))
    }
}

/// What a run places addresses by, each table at one snapshot.
struct Places {
    pins: PlacePins,
    bridge: InputPins,
    /// The snapshots and the resolver's rule, as a load writes them down.
    inputs: String,
}

impl Places {
    async fn pin(reader: &LakehouseReader) -> anyhow::Result<Self> {
        let pins =
            PlacePins::pin(reader.catalog(), served_edition(reader.catalog()).await?).await?;
        let lines = industrial_complex_lakehouse_contract_by_table_name(BRIDGE_SOURCE.as_str())
            .and_then(LakehouseTableContract::current_table)
            .with_context(|| format!("{BRIDGE_SOURCE} keeps no current table"))?
            .table_name;
        let bridge = silver_load_pass::pinned(reader.catalog(), lines).await?;
        Ok(Self {
            inputs: format!(
                "{}+place_ids={bridge}+rule={}",
                PlacedBy::Address.inputs(&pins),
                place_identity_stage::CODE_VERSION
            ),
            pins,
            bridge: InputPins(BTreeMap::from([(lines.to_string(), bridge)])),
        })
    }
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// A watermark is a UTC timestamp as the load writes it (`2026-11-18 07:15:11.131736 UTC`, the form
/// Trino wrote and the load keeps); anything else is not put into SQL.
fn valid_watermark(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 19
        && bytes[..19]
            .iter()
            .enumerate()
            .all(|(index, byte)| match index {
                4 | 7 => *byte == b'-',
                10 => *byte == b' ',
                13 | 16 => *byte == b':',
                _ => byte.is_ascii_digit(),
            })
        && value[19..]
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || " ._/+:-".contains(character))
}

/// The microseconds since the epoch a watermark names (`valid_watermark`), its zone UTC.
fn watermark_micros(watermark: &str) -> anyhow::Result<i64> {
    let text = watermark.strip_suffix(" UTC").unwrap_or(watermark);
    chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f")
        .with_context(|| format!("watermark {watermark:?} is not a UTC timestamp"))
        .map(|at| at.and_utc().timestamp_micros())
}

/// The snapshot the contract's table is read at, from the catalog's own history (no engine); `None`
/// while the table holds no row yet (its lane has not loaded a release).
async fn pin(
    reader: &LakehouseReader,
    contract: &'static LakehouseTableContract,
) -> anyhow::Result<Option<Pinned>> {
    let snapshot_id = reader
        .catalog()
        .load_input_pin(contract.table_name)
        .await?
        .with_context(|| format!("{} does not exist", contract.table_name))?;
    Ok(snapshot_id.map(|snapshot_id| Pinned {
        contract,
        snapshot_id,
    }))
}

/// The offices with a row at or after `watermark` (every office when there is none), and the
/// newest `ingested_at_utc` among those rows, in the form the load keeps.
fn changed_offices(
    reader: &LakehouseReader,
    pinned: &Pinned,
    watermark: Option<&str>,
) -> anyhow::Result<(BTreeSet<OfficeKey>, Option<String>)> {
    let filter = match watermark {
        None => "TRUE".to_owned(),
        Some(watermark) => format!(
            "epoch_us(ingested_at_utc) >= {}",
            watermark_micros(watermark)?
        ),
    };
    // Written from the microseconds, so no time zone setting of the engine changes the text.
    let sql = format!(
        "SELECT sigungu_code, registration_no, \
         strftime(make_timestamp(epoch_us(max(ingested_at_utc))), '%Y-%m-%d %H:%M:%S.%f') || ' UTC' AS newest \
         FROM {} WHERE {filter} GROUP BY sigungu_code, registration_no",
        pinned.source()?
    );
    let mut keys = BTreeSet::new();
    let mut newest: Option<String> = None;
    for row in reader.rows::<ChangedKey>(&sql)? {
        if !valid_watermark(&row.newest) {
            bail!(
                "{} carries an ingested_at_utc that is not a timestamp",
                pinned.contract.table_name
            );
        }
        // One fixed-width form, so the text orders as the time does.
        if newest
            .as_deref()
            .is_none_or(|current| row.newest.as_str() > current)
        {
            newest = Some(row.newest.clone());
        }
        keys.insert((row.sigungu_code, row.registration_no));
    }
    Ok((keys, newest))
}

/// The newest file the table holds rows of (`source_snapshot_id`, the file's date).
fn newest_file(reader: &LakehouseReader, pinned: &Pinned) -> anyhow::Result<String> {
    let sql = format!(
        "SELECT max(source_snapshot_id) AS file FROM {}",
        pinned.source()?
    );
    reader
        .rows::<NewestFile>(&sql)?
        .pop()
        .and_then(|row| row.file)
        .with_context(|| format!("{} has no rows", pinned.contract.table_name))
}

/// The current rows of `keys`, a chunk of keys per query; every office when `all`.
fn current_rows<T: serde::de::DeserializeOwned>(
    reader: &LakehouseReader,
    pinned: &Pinned,
    columns: &[&str],
    keys: &BTreeSet<OfficeKey>,
    all: bool,
) -> anyhow::Result<Vec<T>> {
    let latest = pinned.contract.current_row_latest().with_context(|| {
        format!(
            "{} keeps no newest-per-key rule",
            pinned.contract.table_name
        )
    })?;
    let mut rows = Vec::new();
    for filter in key_filters(keys, all) {
        rows.extend(reader.rows::<T>(&latest.current_rows_sql(
            &pinned.source()?,
            columns,
            &filter,
        ))?);
    }
    Ok(rows)
}

/// The filters that select `keys`, a chunk of keys each; one that selects every office when `all`.
fn key_filters(keys: &BTreeSet<OfficeKey>, all: bool) -> Vec<String> {
    if all {
        return vec!["TRUE".to_owned()];
    }
    keys.iter()
        .collect::<Vec<_>>()
        .chunks(KEYS_PER_QUERY)
        .map(|chunk| {
            let rows = chunk
                .iter()
                .map(|(sigungu, registration)| {
                    format!("({}, {})", quote(sigungu), quote(registration))
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("(sigungu_code, registration_no) IN ({rows})")
        })
        .collect()
}

/// The current office rows of `keys` (every office when `all`), each placed by its addresses and
/// given the place id of its PNU (the module's head).
fn placed_offices(
    reader: &LakehouseReader,
    places: &Places,
    pinned: &Pinned,
    keys: &BTreeSet<OfficeKey>,
    all: bool,
) -> anyhow::Result<Vec<OfficeRow>> {
    let latest = pinned.contract.current_row_latest().with_context(|| {
        format!(
            "{} keeps no newest-per-key rule",
            pinned.contract.table_name
        )
    })?;
    let filters = key_filters(keys, all);
    if filters.is_empty() {
        // Every changed office was committed by a stopped run: nothing to read or place.
        return Ok(Vec::new());
    }
    let source = pinned.source()?;
    let selects = filters
        .iter()
        .map(|filter| latest.current_rows_sql(&source, OFFICE_COLUMNS, filter))
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    reader.execute(&format!(
        "CREATE OR REPLACE TEMP TABLE broker_offices AS \
         SELECT row_number() OVER () AS _row, * FROM ({selects})"
    ))?;
    let staged: Vec<serde_json::Value> =
        reader.json_rows("SELECT 1 FROM broker_offices LIMIT 1")?;
    if staged.is_empty() {
        return Ok(Vec::new());
    }
    placed_rows(
        reader,
        places,
        "broker_offices",
        &ADDRESS_COLUMNS.map(str::to_owned),
    )
}

/// The offices of the roster (`roster_places`) that stand elsewhere in `offices`, the same offices placed again.
fn moved_offices(
    offices: &[OfficeRow],
    roster: &BTreeMap<OfficeKey, BTreeSet<Place>>,
) -> Vec<OfficeKey> {
    let mut placed: BTreeMap<OfficeKey, BTreeSet<Place>> = BTreeMap::new();
    for row in offices {
        placed
            .entry((row.sigungu_code.clone(), row.registration_no.clone()))
            .or_default()
            .insert((
                row.pnu.clone(),
                row.place_id.clone(),
                row.place_unresolved_reason.clone(),
            ));
    }
    placed
        .into_iter()
        .filter(|(key, places)| roster.get(key).is_some_and(|held| held != places))
        .map(|(key, _)| key)
        .collect()
}

/// Where each office of the roster stands.
async fn roster_places(
    conn: &mut PgConnection,
) -> anyhow::Result<BTreeMap<OfficeKey, BTreeSet<Place>>> {
    let rows: Vec<(
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    )> = sqlx::query_as(
        "SELECT sigungu_code, registration_no, pnu, place_id, place_unresolved_reason
         FROM member.real_estate_broker_office WHERE retired_by_load_id IS NULL",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut places: BTreeMap<OfficeKey, BTreeSet<Place>> = BTreeMap::new();
    for (sigungu, registration, pnu, place_id, reason) in rows {
        places
            .entry((sigungu, registration))
            .or_default()
            .insert((pnu, place_id, reason));
    }
    Ok(places)
}

/// The rows of the staged relation `input` (numbered `_row`), less `_row`, each placed by its address columns `cells`,
/// the first first, through the one place-identity resolver, with the place id the bridge holds for its PNU, or the
/// reason it has none (the module's head).
fn placed_rows<T: serde::de::DeserializeOwned>(
    reader: &LakehouseReader,
    places: &Places,
    input: &str,
    cells: &[String],
) -> anyhow::Result<Vec<T>> {
    reader.with_stage(|stage| {
        place_identity_stage::load_reference(stage, &places.pins)?;
        place_identity_stage::place_addresses(
            stage,
            input,
            cells,
            &places.pins,
            &SILVER_BUILDING_REGISTER_TITLES,
        )
    })?;
    let place_ids = reader.with_stage(|stage| {
        place_ids_sql(
            stage.connection(),
            &Source::Pinned {
                catalog: LAKEHOUSE_CATALOG,
                pins: &places.bridge,
            },
            "code IN (SELECT pnu FROM place_address_result WHERE pnu IS NOT NULL)",
        )
    })?;
    reader.rows(&format!(
        "WITH ids AS ({place_ids}) \
         SELECT o.* EXCLUDE (_row), a.pnu, CAST(i.place_id AS VARCHAR) AS place_id, \
                CASE WHEN a.pnu IS NULL THEN coalesce(a.reason, 'unresolved') \
                     WHEN i.place_id IS NULL THEN 'no_place_id' END AS place_unresolved_reason \
         FROM {input} o JOIN place_address_result a USING (_row) \
         LEFT JOIN ids i ON i.pnu = a.pnu"
    ))
}

/// Where an address a member gave is, or why nowhere.
#[derive(Deserialize)]
struct PlacedAddress {
    /// The claim's id, or the reading's.
    id: String,
    address: String,
    pnu: Option<String>,
    place_id: Option<String>,
    place_unresolved_reason: Option<String>,
}

/// The addresses of one table placed in one run, the oldest first: far more than a day's.
const ADDRESSES_PER_RUN: i64 = 1_000;

/// Places the addresses of `member.{table}` (its key `key`) that wait for it, as an office is placed and with the same
/// pins, each in its own row once: how many.
async fn place_waiting(
    reader: &LakehouseReader,
    places: &Places,
    conn: &mut PgConnection,
    table: &str,
    key: &str,
) -> anyhow::Result<usize> {
    let waiting: Vec<(String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {key}::text, address FROM member.{table} WHERE address IS NOT NULL AND placed_at IS NULL \
         ORDER BY recorded_at LIMIT $1"
    )))
    .bind(ADDRESSES_PER_RUN)
    .fetch_all(&mut *conn)
    .await?;
    if waiting.is_empty() {
        return Ok(0);
    }
    let values = waiting
        .iter()
        .enumerate()
        .map(|(row, (id, address))| format!("({}, {}, {})", row + 1, quote(id), quote(address)))
        .collect::<Vec<_>>()
        .join(", ");
    reader.execute(&format!(
        "CREATE OR REPLACE TEMP TABLE waiting_addresses AS \
         SELECT * FROM (VALUES {values}) AS t(_row, id, address)"
    ))?;
    let placed: Vec<PlacedAddress> =
        placed_rows(reader, places, "waiting_addresses", &["address".to_owned()])?;
    for place in &placed {
        // Its member may have put the address right meanwhile: that one waits for the next run.
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE member.{table} SET pnu = $2, place_id = $3, unresolved_reason = $4, placed_at = now() \
             WHERE {key} = $1::uuid AND placed_at IS NULL AND address = $5"
        )))
        .bind(&place.id)
        .bind(&place.pnu)
        .bind(&place.place_id)
        .bind(&place.place_unresolved_reason)
        .bind(&place.address)
        .execute(&mut *conn)
        .await?;
    }
    Ok(placed.len())
}

fn copy_field(value: Option<&str>) -> String {
    value.map_or_else(|| "\\N".to_owned(), copy_text_escape)
}

fn copy_line(fields: &[Option<&str>]) -> String {
    let mut line = fields
        .iter()
        .map(|field| copy_field(*field))
        .collect::<Vec<_>>()
        .join("\t");
    line.push('\n');
    line
}

async fn copy_rows(conn: &mut PgConnection, sql: &str, lines: &[String]) -> anyhow::Result<()> {
    let mut copy = conn.copy_in_raw(sql).await?;
    let mut buffer = String::with_capacity(1024 * 1024);
    for line in lines {
        buffer.push_str(line);
        if buffer.len() >= 1024 * 1024 {
            copy.send(buffer.as_bytes()).await?;
            buffer.clear();
        }
    }
    if !buffer.is_empty() {
        copy.send(buffer.as_bytes()).await?;
    }
    copy.finish().await?;
    Ok(())
}

/// The last load that completed: its id, the watermarks the next one reads from, what its offices were placed by.
async fn last_completed(
    conn: &mut PgConnection,
) -> Result<Option<(i64, String, String, Option<String>)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, office_watermark, member_watermark, place_inputs FROM member.real_estate_broker_lookup_load
         WHERE completes_load ORDER BY id DESC LIMIT 1",
    )
    .fetch_optional(&mut *conn)
    .await
}

/// Loads the roster rows of the offices that changed since the last load, or that stand elsewhere now.
///
/// # Errors
/// Refuses missing configuration, a Silver table the catalog does not hold, failed reads, and a
/// failed write; a failed run writes nothing and the next one reads from the same watermark. A
/// Silver table without a snapshot yet is `waiting`, not a failure.
pub async fn run() -> anyhow::Result<()> {
    let reader = LakehouseReader::open(Path::new(&settings::required(WORK_ENV)?)).await?;
    let (Some(office), Some(member)) = (
        pin(&reader, &SILVER_REAL_ESTATE_BROKER_OFFICE).await?,
        pin(&reader, &SILVER_REAL_ESTATE_BROKER_MEMBER).await?,
    ) else {
        foundation_publisher_core::pipes::outcome(
            "waiting",
            Some(&json!({"reason": "a broker Silver table holds no rows yet"})),
        );
        return Ok(());
    };
    let mut conn =
        foundation_publisher_core::ledger_pool::connect(&settings::required("DATABASE_URL")?)
            .await?
            .acquire()
            .await?
            .detach();
    let places = Places::pin(&reader).await?;
    let claims_placed = place_waiting(&reader, &places, &mut conn, "claim", "claim_id").await?;
    let papers_placed = place_waiting(
        &reader,
        &places,
        &mut conn,
        "document_reading",
        "reading_id",
    )
    .await?;
    let completed = last_completed(&mut conn).await?;
    // A new code version reloads every office, as a first load does (code_change::whole).
    let whole = code_change::whole(code_change::rebuild()?.as_deref());
    let last = completed
        .as_ref()
        .filter(|_| !whole)
        .map(|(_, office, member, _)| (office.clone(), member.clone()));
    let first = last.is_none();
    let placed_by = completed
        .as_ref()
        .and_then(|(.., inputs)| inputs.as_deref());
    let place_all = first || placed_by != Some(places.inputs.as_str());
    // The batches a stopped run committed after the last completed load: their offices are loaded
    // already, and this run goes on with the rest.
    let resumed = loaded_since(&mut conn, completed.as_ref().map(|(id, ..)| *id)).await?;
    let (office_keys, office_newest) = changed_offices(
        &reader,
        &office,
        last.as_ref().map(|(office, _)| office.as_str()),
    )?;
    let (member_keys, member_newest) = changed_offices(
        &reader,
        &member,
        last.as_ref().map(|(_, member)| member.as_str()),
    )?;
    let mut changed: BTreeSet<OfficeKey> = office_keys
        .union(&member_keys)
        .filter(|key| !resumed.contains(*key))
        .cloned()
        .collect();
    if changed.is_empty() && resumed.is_empty() && !place_all {
        foundation_publisher_core::pipes::outcome(
            "unchanged",
            Some(&json!({
                "office_snapshot": office.snapshot_id,
                "member_snapshot": member.snapshot_id,
                "business_claims_placed": claims_placed,
                "papers_placed": papers_placed,
                "roster": roster_coverage(&mut conn).await?,
                "findings": { "to_see": missing_offices(&mut conn).await? },
            })),
        );
        return Ok(());
    }
    let offices = placed_offices(&reader, &places, &office, &changed, place_all)?;
    if place_all {
        // Those a stopped run committed too: it may have placed them by other inputs.
        changed.extend(moved_offices(&offices, &roster_places(&mut conn).await?));
    }
    let members: Vec<MemberRow> = current_rows(&reader, &member, MEMBER_COLUMNS, &changed, first)?;

    let office_watermark = office_newest
        .or_else(|| last.as_ref().map(|(office, _)| office.clone()))
        .context("silver.real_estate_broker_office has no rows")?;
    let member_watermark = member_newest
        .or_else(|| last.as_ref().map(|(_, member)| member.clone()))
        .context("silver.real_estate_broker_member has no rows")?;
    let office_file = newest_file(&reader, &office)?;
    // A batch before the last carries the watermarks the load started from: a run stopped after it
    // reads the same changes again and skips the offices it committed (`resumed`).
    let (start_office, start_member) = last
        .clone()
        .unwrap_or_else(|| (UNLOADED_WATERMARK.to_owned(), UNLOADED_WATERMARK.to_owned()));

    let keys: Vec<&OfficeKey> = changed.iter().collect();
    let mut batches: Vec<&[&OfficeKey]> = keys.chunks(OFFICES_PER_BATCH).collect();
    if batches.is_empty() {
        // Every changed office was committed by a stopped run, or none moved with the inputs: this run only completes
        // the load.
        batches.push(&[]);
    }
    let (mut retired, mut offices_written, mut members_written, mut skipped) = (0, 0, 0, 0);
    let mut load_id = 0;
    for (index, batch) in batches.iter().enumerate() {
        let completes = index + 1 == batches.len();
        let in_batch: BTreeSet<&OfficeKey> = batch.iter().copied().collect();
        let key_of = |sigungu: &String, registration: &String| {
            in_batch.contains(&(sigungu.clone(), registration.clone()))
        };
        let batch_offices: Vec<&OfficeRow> = offices
            .iter()
            .filter(|row| key_of(&row.sigungu_code, &row.registration_no))
            .collect();
        let batch_members: Vec<&MemberRow> = members
            .iter()
            .filter(|row| key_of(&row.sigungu_code, &row.registration_no))
            .collect();
        let (office_lines, office_skipped) = office_copy_lines(&batch_offices);
        let (member_lines, member_skipped) = member_copy_lines(&batch_members);
        let load = Load {
            office: &office,
            member: &member,
            office_watermark: if completes {
                &office_watermark
            } else {
                &start_office
            },
            member_watermark: if completes {
                &member_watermark
            } else {
                &start_member
            },
            place_inputs: &places.inputs,
            office_file: &office_file,
            changed: batch,
            office_lines: &office_lines,
            member_lines: &member_lines,
            completes,
            after: completed.as_ref().map_or(0, |(id, ..)| *id),
        };
        let (id, batch_retired) = write_load(&mut conn, &load).await?;
        load_id = id;
        retired += batch_retired;
        offices_written += office_lines.len();
        members_written += member_lines.len();
        skipped += office_skipped + member_skipped;
    }
    foundation_publisher_core::pipes::outcome(
        if changed.is_empty() && resumed.is_empty() {
            "unchanged"
        } else {
            "changed"
        },
        Some(&json!({
            "load": load_id,
            "first": first,
            "placed_all": place_all,
            "business_claims_placed": claims_placed,
            "papers_placed": papers_placed,
            "changed_offices": changed.len(),
            "resumed_offices": resumed.len(),
            "batches": batches.len(),
            "offices": offices_written,
            "members": members_written,
            "retired": retired,
            "skipped": skipped,
            "office_snapshot": office.snapshot_id,
            "member_snapshot": member.snapshot_id,
            "roster": roster_coverage(&mut conn).await?,
            "findings": { "to_see": missing_offices(&mut conn).await? },
        })),
    );
    Ok(())
}

/// Writes down each district that lost too many of its offices at once since the load `completed`, with every load that
/// took some of them off the roster.
async fn note_gaps(conn: &mut PgConnection, completed: i64) -> anyhow::Result<()> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "WITH missing AS (
             SELECT f.sigungu_code, f.registration_no, f.retired_by_load_id AS load_id
               FROM member.real_estate_broker_office f WHERE f.retired_by_load_id > $1 AND {MISSING}
         ), district AS (
             SELECT sigungu_code, count(DISTINCT registration_no) AS lost,
                    (SELECT count(DISTINCT o.registration_no) FROM member.real_estate_broker_office o
                      WHERE o.sigungu_code = missing.sigungu_code AND o.retired_by_load_id IS NULL) AS kept
               FROM missing GROUP BY sigungu_code
         )
         INSERT INTO member.roster_gap (load_id, sigungu_code, held, lost)
         SELECT DISTINCT load_id, sigungu_code, kept + lost, lost FROM missing JOIN district USING (sigungu_code)
          WHERE lost > $2 AND lost * 100 > (kept + lost) * $3"
    )))
    .bind(completed)
    .bind(MISSING_OVER)
    .bind(MISSING_OVER_PERCENT)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The districts whose offices a cut file left out and that still miss too many of them, each with what it misses:
/// `load_clean` (`orchestration/foundation_dagster/findings.py`) names them to a person.
async fn missing_offices(conn: &mut PgConnection) -> anyhow::Result<BTreeMap<String, String>> {
    let gaps: Vec<(String, i64, i32)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT p.sigungu_code, count(DISTINCT f.registration_no), max(p.held)
           FROM member.roster_gap p
           JOIN member.real_estate_broker_office f
             ON f.retired_by_load_id = p.load_id AND f.sigungu_code = p.sigungu_code
          WHERE {MISSING}
          GROUP BY p.sigungu_code
         HAVING count(DISTINCT f.registration_no) > $1
            AND count(DISTINCT f.registration_no) * 100 > max(p.held) * $2"
    )))
    .bind(MISSING_OVER)
    .bind(MISSING_OVER_PERCENT)
    .fetch_all(&mut *conn)
    .await?;
    Ok(gaps
        .into_iter()
        .map(|(sigungu, lost, held)| {
            (
                sigungu,
                format!(
                    "{lost} of its {held} offices are not in the file and keep what it last said"
                ),
            )
        })
        .collect())
}

/// How many current offices the roster holds, and how many of them have a place and a 동·층·호: a business claim is
/// a broker office's only by the office's place and unit, so a unit share near none would decide every claim
/// `joined` without a word (EGM 2026-12-21). Each run says it.
async fn roster_coverage(conn: &mut PgConnection) -> anyhow::Result<serde_json::Value> {
    let (offices, placed, with_unit): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*), count(place_id), count(address_unit) FROM member.real_estate_broker_office \
         WHERE retired_by_load_id IS NULL",
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(json!({ "offices": offices, "placed": placed, "with_unit": with_unit }))
}

/// The offices whose current roster rows a load after `completed` wrote: the batches of a run that
/// stopped before its last batch (every office when no load has completed).
async fn loaded_since(
    conn: &mut PgConnection,
    completed: Option<i64>,
) -> anyhow::Result<BTreeSet<OfficeKey>> {
    let rows = sqlx::query(
        "SELECT DISTINCT sigungu_code, registration_no FROM (
             SELECT sigungu_code, registration_no, loaded_by_load_id
             FROM member.real_estate_broker_office WHERE retired_by_load_id IS NULL
             UNION ALL
             SELECT sigungu_code, registration_no, loaded_by_load_id
             FROM member.real_estate_broker_member WHERE retired_by_load_id IS NULL
         ) AS current WHERE loaded_by_load_id > $1",
    )
    .bind(completed.unwrap_or(0))
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|row| Ok((row.try_get(0)?, row.try_get(1)?)))
        .collect()
}

/// The lines not seen before, in order: two Silver rows of one key that load the same columns are
/// one roster row. A key is a set of rows (`keep_ties`): the 2026-11-11 file repeats 10 office keys
/// within one 시군구, 3 of them as identical rows (measured 2026-11-13).
fn distinct_lines(lines: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    lines
        .into_iter()
        .filter(|line| seen.insert(line.clone()))
        .collect()
}

/// The COPY lines of the office rows, and how many had no comparable 등록번호.
fn office_copy_lines(offices: &[&OfficeRow]) -> (Vec<String>, usize) {
    let mut skipped = 0_usize;
    let lines = offices
        .iter()
        .filter_map(|row| {
            let Some(registration_key) = number_key(&row.registration_no) else {
                skipped += 1;
                return None;
            };
            let unit = row
                .road_address
                .as_deref()
                .and_then(unit_key)
                .or_else(|| row.jibun_address.as_deref().and_then(unit_key));
            Some(copy_line(&[
                Some(&row.sigungu_code),
                Some(&row.registration_no),
                Some(&registration_key),
                row.office_name.as_deref(),
                row.status_code.as_deref(),
                row.status_name.as_deref(),
                row.data_reference_date.as_deref(),
                row.representative_name.as_deref(),
                row.phone_number.as_deref(),
                row.jibun_address.as_deref(),
                row.road_address.as_deref(),
                row.pnu.as_deref(),
                row.place_id.as_deref(),
                unit.as_deref(),
                row.place_unresolved_reason.as_deref(),
            ]))
        })
        .collect();
    (distinct_lines(lines), skipped)
}

/// The COPY lines of the people, and how many had no name or no comparable 등록번호.
fn member_copy_lines(members: &[&MemberRow]) -> (Vec<String>, usize) {
    let mut skipped = 0_usize;
    let lines = members
        .iter()
        .filter_map(|row| {
            let (Some(registration_key), Some(name), Some(name_key)) = (
                number_key(&row.registration_no),
                row.member_name.as_deref(),
                row.member_name.as_deref().and_then(name_key),
            ) else {
                skipped += 1;
                return None;
            };
            let license_key = row.license_no.as_deref().and_then(number_key);
            Some(copy_line(&[
                Some(&row.sigungu_code),
                Some(&row.registration_no),
                Some(&registration_key),
                Some(name),
                Some(&name_key),
                row.member_kind_code.as_deref(),
                row.member_kind_name.as_deref(),
                row.license_no.as_deref(),
                license_key.as_deref(),
                row.position_code.as_deref(),
                row.position_name.as_deref(),
                row.data_reference_date.as_deref(),
            ]))
        })
        .collect();
    (distinct_lines(lines), skipped)
}

/// One load, everything read and ready to write.
struct Load<'a> {
    office: &'a Pinned,
    member: &'a Pinned,
    office_watermark: &'a str,
    member_watermark: &'a str,
    place_inputs: &'a str,
    office_file: &'a str,
    changed: &'a [&'a OfficeKey],
    office_lines: &'a [String],
    member_lines: &'a [String],
    /// The load's last batch: its watermarks are the ones the next load reads from.
    completes: bool,
    /// The last load that completed, 0 before the first.
    after: i64,
}

/// Writes one batch of a load in one transaction: retire the batch's offices' rows, insert their
/// current rows, record the batch. Returns the load id and the rows retired.
async fn write_load(conn: &mut PgConnection, load: &Load<'_>) -> anyhow::Result<(i64, u64)> {
    let mut tx = conn.begin().await?;
    let load_id: i64 = sqlx::query_scalar(
        "SELECT nextval(pg_get_serial_sequence('member.real_estate_broker_lookup_load', 'id'))",
    )
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("CREATE TEMP TABLE changed_broker_office (sigungu_code text, registration_no text) ON COMMIT DROP")
        .execute(&mut *tx)
        .await?;
    let key_lines: Vec<String> = load
        .changed
        .iter()
        .map(|(sigungu, registration)| {
            copy_line(&[Some(sigungu.as_str()), Some(registration.as_str())])
        })
        .collect();
    copy_rows(
        &mut tx,
        "COPY changed_broker_office (sigungu_code, registration_no) FROM STDIN WITH (FORMAT text)",
        &key_lines,
    )
    .await?;
    let mut retired = 0_u64;
    for table in [
        "member.real_estate_broker_office",
        "member.real_estate_broker_member",
    ] {
        retired += sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {table} AS t SET retired_by_load_id = $1 FROM changed_broker_office c
             WHERE t.retired_by_load_id IS NULL
               AND t.sigungu_code = c.sigungu_code AND t.registration_no = c.registration_no"
        )))
        .bind(load_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    }
    // Staged, then inserted with this load's id: no lock beyond the rows written.
    for (table, columns, lines) in [
        ("real_estate_broker_office",
         "sigungu_code, registration_no, registration_key, office_name, status_code, status_name, data_reference_date, \
          representative_name, phone_number, jibun_address, road_address, pnu, place_id, address_unit, place_unresolved_reason",
         load.office_lines),
        ("real_estate_broker_member",
         "sigungu_code, registration_no, registration_key, member_name, name_key, member_kind_code, member_kind_name, license_no, license_key, position_code, position_name, data_reference_date",
         load.member_lines),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE TEMP TABLE stage_{table} ON COMMIT DROP AS SELECT {columns} FROM member.{table} WITH NO DATA"
        )))
        .execute(&mut *tx)
        .await?;
        copy_rows(&mut tx, &format!("COPY stage_{table} ({columns}) FROM STDIN WITH (FORMAT text)"), lines).await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO member.{table} ({columns}, loaded_by_load_id) SELECT {columns}, $1 FROM stage_{table}"
        )))
        .bind(load_id)
        .execute(&mut *tx)
        .await?;
    }
    let inserted = load.office_lines.len() + load.member_lines.len();
    sqlx::query(
        "INSERT INTO member.real_estate_broker_lookup_load
             (id, office_snapshot_id, member_snapshot_id, office_watermark, member_watermark,
              changed_offices, inserted_rows, retired_rows, completes_load, place_inputs, office_file)
         OVERRIDING SYSTEM VALUE VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(load_id)
    .bind(load.office.snapshot_id)
    .bind(load.member.snapshot_id)
    .bind(load.office_watermark)
    .bind(load.member_watermark)
    .bind(i32::try_from(load.changed.len())?)
    .bind(i32::try_from(inserted)?)
    .bind(i32::try_from(retired)?)
    .bind(load.completes)
    .bind(load.place_inputs)
    .bind(load.office_file)
    .execute(&mut *tx)
    .await?;
    if load.completes {
        note_gaps(&mut tx, load.after).await?;
    }
    tx.commit().await?;
    Ok((load_id, retired))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_utc_timestamp_becomes_a_watermark() {
        assert!(valid_watermark("2026-11-12 03:00:00.123456 UTC"));
        assert!(valid_watermark("2026-11-12 03:00:00.123456"));
        assert!(!valid_watermark("2026-11-12' OR TRUE --"));
        assert!(!valid_watermark("2026-11-12 03:00:00') --"));
        assert!(!valid_watermark("yesterday"));
    }

    #[test]
    fn a_kept_watermark_is_read_as_the_microseconds_it_names() -> anyhow::Result<()> {
        // The form stored by every load so far (Trino's CAST AS varchar) and the one the DuckDB read
        // writes are the same text; the first load's watermark has no fraction and no zone.
        assert_eq!(
            watermark_micros("2026-11-18 07:15:11.131736 UTC")?,
            1_794_986_111_131_736
        );
        assert_eq!(watermark_micros(UNLOADED_WATERMARK)?, 0);
        assert!(watermark_micros("2026-11-18 07:15:11.131736 +09:00").is_err());
        Ok(())
    }

    /// Of 99001's 40 offices eleven left and one of them moved, of 99002's twelve and one had closed, of 99003's 400
    /// fifteen: only 99002 lost too many of its own at once, until the file has them again. Another office elsewhere has
    /// the number of one of 99002's.
    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn a_district_a_cut_file_left_out_is_named_until_its_offices_are_back(
    ) -> foundation_disposable_database::TestResult {
        foundation_disposable_database::run_in_production_database("roster_gap", |admin| async move {
            let pool = foundation_disposable_database::login(&admin, "foundation_broker_roster").await?;
            sqlx::query("SELECT setval(pg_get_serial_sequence('member.real_estate_broker_lookup_load', 'id'), 3)")
                .execute(&admin)
                .await?;
            sqlx::raw_sql(
                "INSERT INTO member.real_estate_broker_lookup_load
                     (id, office_snapshot_id, member_snapshot_id, office_watermark, member_watermark,
                      changed_offices, inserted_rows, retired_rows, completes_load)
                 OVERRIDING SYSTEM VALUE
                 SELECT id, 1, 1, '2099-01-01 00:00:00', '2099-01-01 00:00:00', 1, 1, 0, true
                   FROM generate_series(1, 3) id;
                 INSERT INTO member.real_estate_broker_office
                     (sigungu_code, registration_no, registration_key, office_name, status_name, loaded_by_load_id,
                      retired_by_load_id)
                 SELECT code, code || '-' || n, code || n, '합성 ' || code || n,
                        CASE WHEN code = '99002' AND n = 1 THEN '폐업' ELSE '영업중' END, 1, CASE WHEN n <= lost THEN 2 END
                   FROM (VALUES ('99001', 40, 11), ('99002', 40, 12), ('99003', 400, 15)) district (code, held, lost),
                        generate_series(1, held) n;
                 INSERT INTO member.real_estate_broker_office
                     (sigungu_code, registration_no, registration_key, office_name, status_name, loaded_by_load_id)
                 VALUES ('99009', '99001-1', '990011', '합성990011', '영업중', 2),
                        ('99009', '99002-2', '990022', '합성 남', '영업중', 1);",
            )
            .execute(&pool)
            .await?;
            let mut conn = pool.acquire().await?;
            note_gaps(&mut conn, 1).await?;
            let gaps: Vec<(i64, String, i32, i32)> =
                sqlx::query_as("SELECT load_id, sigungu_code, held, lost FROM member.roster_gap")
                    .fetch_all(&mut *conn)
                    .await?;
            assert_eq!(gaps, [(2, "99002".to_owned(), 39, 11)]);
            let missing = missing_offices(&mut conn).await?;
            assert_eq!(missing.keys().collect::<Vec<_>>(), ["99002"]);
            sqlx::query(
                "INSERT INTO member.real_estate_broker_office
                     (sigungu_code, registration_no, registration_key, status_name, loaded_by_load_id)
                 SELECT sigungu_code, registration_no, registration_key, status_name, 3
                   FROM member.real_estate_broker_office WHERE sigungu_code = '99002' AND retired_by_load_id = 2",
            )
            .execute(&mut *conn)
            .await?;
            assert!(missing_offices(&mut conn).await?.is_empty());

            let read = Pinned {
                contract: industrial_complex_lakehouse_contract_by_table_name(BRIDGE_SOURCE.as_str())
                    .context("contract")?,
                snapshot_id: 1,
            };
            let (office_lines, _) = office_copy_lines(&[&office("예시")]);
            let load = Load {
                office: &read,
                member: &read,
                office_watermark: "2099-01-02 00:00:00",
                member_watermark: "2099-01-02 00:00:00",
                place_inputs: "titles=2",
                office_file: "SYNTHETIC-2",
                changed: &[&("99009".to_owned(), "99001-1".to_owned())],
                office_lines: &office_lines,
                member_lines: &[],
                completes: true,
                after: 3,
            };
            let before = last_completed(&mut conn).await?.context("the loads before")?;
            assert_eq!((before.0, before.3), (3, None));
            assert_eq!(write_load(&mut conn, &load).await?.1, 1);
            let after = last_completed(&mut conn).await?.context("the load")?;
            assert_eq!((after.0, after.3.as_deref()), (4, Some("titles=2")));
            let file: Option<String> = sqlx::query_scalar(
                "SELECT office_file FROM member.real_estate_broker_lookup_load WHERE id = 4",
            )
            .fetch_one(&mut *conn)
            .await?;
            assert_eq!(file.as_deref(), Some("SYNTHETIC-2"));
            let places = roster_places(&mut conn).await?;
            assert_eq!(
                places.get(&("99999".to_owned(), "99999-2026-00001".to_owned())),
                Some(&BTreeSet::from([(None, None, Some("unresolved".to_owned()))]))
            );
            assert!(moved_offices(&[office("예시")], &places).is_empty());

            // A file leaves twelve of 99005's thirty offices out, and one of another district: an office of the first
            // stands as it did, for its district is noted in the load that leaves it out, the other one is stopped.
            sqlx::raw_sql(
                "INSERT INTO member.real_estate_broker_office
                     (sigungu_code, registration_no, registration_key, office_name, status_name, loaded_by_load_id)
                 SELECT '99005', '99005-' || n, '99005' || n, '합성 5-' || n, '영업중', 4 FROM generate_series(1, 30) n;
                 INSERT INTO member.organization (organization_id, kind, sigungu_code, registration_number)
                 VALUES (gen_random_uuid(), 'brokerage', '99001', '99001-20'),
                        (gen_random_uuid(), 'brokerage', '99005', '99005-1');",
            )
            .execute(&admin)
            .await?;
            let mut left: Vec<OfficeKey> = (1..=12)
                .map(|n| ("99005".to_owned(), format!("99005-{n}")))
                .collect();
            left.push(("99001".to_owned(), "99001-20".to_owned()));
            let load = Load {
                office_file: "SYNTHETIC-3",
                changed: &left.iter().collect::<Vec<_>>(),
                office_lines: &[],
                after: 4,
                ..load
            };
            assert_eq!(write_load(&mut conn, &load).await?.1, 13);
            let stand: Vec<(String, String)> = sqlx::query_as(
                "SELECT registration_number, standing FROM member.organization ORDER BY 1",
            )
            .fetch_all(&admin)
            .await?;
            let stand: Vec<(&str, &str)> = stand.iter().map(|(n, s)| (n.as_str(), s.as_str())).collect();
            assert_eq!(stand, [("99001-20", "paused"), ("99005-1", "open")]);
            Ok(())
        })
        .await
    }

    fn office(name: &str) -> OfficeRow {
        OfficeRow {
            sigungu_code: "99999".to_owned(),
            registration_no: "99999-2026-00001".to_owned(),
            office_name: Some(name.to_owned()),
            status_code: Some("1".to_owned()),
            status_name: None,
            data_reference_date: Some("2026-11-12".to_owned()),
            representative_name: None,
            phone_number: None,
            jibun_address: None,
            road_address: Some("경기도 예시시 예시로 99, 3층 301호".to_owned()),
            pnu: None,
            place_id: None,
            place_unresolved_reason: Some("unresolved".to_owned()),
        }
    }

    /// Of the roster's offices: a stands where it did, b moved, one of c's two rows did; the roster has no d.
    #[test]
    fn an_office_of_the_roster_that_stands_elsewhere_is_loaded_again() {
        let at = |number: &str, place: &str| OfficeRow {
            registration_no: number.to_owned(),
            place_id: Some(place.to_owned()),
            place_unresolved_reason: None,
            ..office("예시")
        };
        let held = |places: &[&str]| {
            places
                .iter()
                .map(|place| (None, Some((*place).to_owned()), None))
                .collect::<BTreeSet<Place>>()
        };
        let key = |number: &str| ("99999".to_owned(), number.to_owned());
        let roster = BTreeMap::from([
            (key("a"), held(&["1"])),
            (key("b"), held(&["1"])),
            (key("c"), held(&["1", "2"])),
        ]);
        let offices = [
            at("a", "1"),
            at("b", "2"),
            at("c", "1"),
            at("c", "3"),
            at("d", "1"),
        ];
        assert_eq!(moved_offices(&offices, &roster), [key("b"), key("c")]);
    }

    #[test]
    fn a_key_keeps_its_distinct_rows_and_one_of_each_copy() {
        // The 2026-11-11 file: one key as two identical rows, another as two offices by name.
        let (same, other) = (office("가 공인중개사사무소"), office("나 공인중개사사무소"));
        let (lines, skipped) = office_copy_lines(&[&same, &same, &other]);
        assert_eq!((lines.len(), skipped), (2, 0));
        assert!(
            lines[0].contains("가 공인중개사사무소") && lines[1].contains("나 공인중개사사무소")
        );
        // The office's 동·층·호 rides in its line, its place id empty with the reason.
        assert!(
            lines[0].contains("\t3층 301호\tunresolved\n"),
            "{}",
            lines[0]
        );
    }

    #[test]
    fn the_current_rows_follow_the_contract_rule() {
        let latest = SILVER_REAL_ESTATE_BROKER_MEMBER.current_row_latest();
        let sql = latest.map(|latest| {
            latest.current_rows_sql("r2.silver.t FOR VERSION AS OF 7", &["a"], "TRUE")
        });
        let sql = sql.unwrap_or_default();
        assert!(
            sql.contains("PARTITION BY sigungu_code, registration_no"),
            "{sql}"
        );
        assert!(
            sql.contains(
                "ORDER BY source_snapshot_id DESC NULLS LAST, ingested_at_utc DESC NULLS LAST"
            ),
            "{sql}"
        );
        assert!(sql.contains("row_state <> 'removed'"), "{sql}");
        assert_eq!(quote("a'b"), "'a''b'");
    }
}
