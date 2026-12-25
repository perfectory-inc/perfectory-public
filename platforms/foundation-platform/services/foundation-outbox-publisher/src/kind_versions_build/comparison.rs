// one-off: until the lanes of COMPARISONS are built from their dataset folders: a comparison goes in the change that
// switches its lane, and this module with the last one, `DuckDbParquetStage::hold_to` along.
//! A lane's rehearsal while its dataset folder waits to replace its stage: one 시도 (every 시도 of a lane whose two sides
//! place its rows by rules of their own) built twice from the same input snapshots, by the stage that serves and by the
//! folder, and the two results compared. Nothing is committed.
//!
//! Both sides read each input's own rows at its pin, by the contract's current-rows rule, and not its current
//! table: which rows are current is the same either way, and the current tables are first built by the national run.

use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::with_contract_columns,
    place_id_join::BRIDGE_SOURCE,
    row_fold::{content_columns, rows_on_one_side_sql},
};

use super::*;

/// One lane's stage beside its folder.
pub(super) struct Comparison {
    job: &'static str,
    /// The folder's path under `datasets/`.
    folder: &'static str,
    /// What a document holds, as SQL: a side whose documents hold nothing has nothing to compare.
    held: &'static str,
    /// Of a lane whose two sides place its rows by rules of their own. Every 시도 of it is compared.
    placed: Option<Placed>,
    /// What a document lists, of a lane whose folder files rows under other parcels than its stage does: what only
    /// the stage lists is counted.
    listed: Option<Listed>,
    /// Of a lane whose rows need not all stand on a parcel: the spool of them and the column of their key. Each side
    /// counts the nation's keys it gives a parcel and, where its spool keeps them, those it gives none.
    keyed: Option<(&'static str, &'static str)>,
}

/// The entries of a document, as SQL.
struct Listed {
    /// The list of them, each JSON.
    entries: &'static str,
    /// What names one of them, over `entry`.
    key: &'static str,
}

impl Listed {
    /// The document's entries, a list of `{key, via}`.
    fn keyed(&self) -> String {
        format!(
            "list_transform({}, lambda entry: {{'key': {}, 'via': entry->>'attached_via'}})",
            self.entries, self.key
        )
    }
}

/// What tells two placements apart.
struct Placed {
    /// The folder's steps whose rows are entries (`entry_json`), each under the number it was filed by.
    steps: &'static [&'static str],
    /// The one of them whose rows are the documents' `rounds`: a parcel with more of them than its document holds
    /// is one the document's ceiling cuts.
    rounds: &'static str,
    /// When a round closes, as SQL over its row: a document lists its rounds in this order and drops the last.
    closes: &'static str,
    /// Whether a round is still to close, as SQL over its row.
    open: &'static str,
    /// The lists of what a round's entry holds, and of what stands beside it, that rounds of one parcel may share, as
    /// SQL over its row and its `entry`.
    shared: [&'static str; 2],
    /// The bytes a document gives its rounds.
    ceiling: u32,
}

static COMPARISONS: [Comparison; 4] = [
    // The folder files a register row under the number its parcel stands under now, the stage under the one it names.
    Comparison {
        job: "build-building-profile-versions",
        folder: "by-pnu/building-profile",
        held: "json_array_length(buildings_json) + json_array_length(unlinked_units_json)",
        placed: None,
        listed: Some(Listed {
            entries: "list_concat(json_extract(buildings_json, '$[*]'), json_extract(buildings_json, '$[*].units[*]'), \
               json_extract(unlinked_units_json, '$[*]'))",
            key: "entry->>'register_pk'",
        }),
        keyed: None,
    },
    Comparison {
        job: "build-unit-price-versions",
        folder: "by-pnu/unit-price",
        held: "json_array_length(units_json)",
        placed: None,
        listed: Some(Listed {
            entries: "json_extract(units_json, '$[*]')",
            key: "entry->>'id'",
        }),
        keyed: Some(("prices", "mgm_bldrgst_pk")),
    },
    Comparison {
        job: "build-parcel-public-auction-versions",
        folder: "by-pnu/public-auction",
        held: "json_array_length(public_auction_json, '$.rounds')",
        placed: Some(Placed {
            steps: &["entries"],
            rounds: "entries",
            closes: "ends_us",
            open: "CAST(ends_us AS BIGINT) >= epoch_us(now())",
            shared: ["[entry->'$.photos']", "[item_json, announcement_json]"],
            ceiling: 261_120,
        }),
        listed: Some(Listed {
            entries: "json_extract(public_auction_json, '$.rounds[*]')",
            key: "[entry->>'cltr_mng_no', entry->>'pbct_cdtn_no']",
        }),
        keyed: None,
    },
    Comparison {
        job: "build-parcel-court-auction-versions",
        folder: "by-pnu/court-auction",
        held: "json_array_length(court_auction_json, '$.rounds') \
               + json_array_length(court_auction_json, '$.sale_results')",
        placed: Some(Placed {
            steps: &["rounds", "sale_results"],
            rounds: "rounds",
            closes: "sale_date",
            // The day in Korea. A 시도 of no round is loaded with text columns, so the column says its type.
            open: "CAST(sale_date AS DATE) >= CAST(make_timestamp(epoch_us(now())) + INTERVAL 9 HOUR AS DATE)",
            shared: ["list_concat([entry->'$.photos'], json_extract(entry, '$.detail.*'))", "[]"],
            ceiling: 195_584,
        }),
        // An item in progress has photos, if none; a sale result has no such field.
        listed: Some(Listed {
            entries: "list_concat(json_extract(court_auction_json, '$.rounds[*]'), \
               json_extract(court_auction_json, '$.sale_results[*]'))",
            key: "[CAST(json_exists(entry, '$.photos') AS VARCHAR), entry->>'court_office_code', entry->>'case_no', \
               entry->>'property_seq', entry->>'item_seq']",
        }),
        keyed: None,
    },
];

/// 세종, the 시도 of the fewest parcels.
const SIDO: &str = "36";

/// The comparison this run of `kind` is: a rehearsal of a lane whose folder waits.
///
/// # Errors
/// The rehearsal setting is neither on nor off.
pub(super) fn asked(kind: &KindBuild) -> anyhow::Result<Option<&'static Comparison>> {
    let waits = COMPARISONS.iter().find(|waits| waits.job == kind.job);
    Ok(if rehearses()? { waits } else { None })
}

/// Builds both sides and writes what differs to the run's summary.
///
/// # Errors
/// An input cannot be read, a side does not build, or a side is empty.
pub(super) async fn run(kind: &KindBuild, comparison: &Comparison) -> anyhow::Result<()> {
    let started = Instant::now();
    let summary_path = settings::required(SUMMARY_ENV)?;
    let table = kind.table;
    let stage = kind
        .sido_stage()?
        .with_context(|| format!("{} is not built by 시도", kind.job))?;
    let folder = dataset_folders::stage(comparison.folder)?;
    let inputs = stage.inputs();
    ensure!(
        folder.inputs().iter().all(|read| inputs.contains(read)),
        "the folder reads {:?}, the stage {inputs:?}",
        folder.inputs()
    );
    let Plan {
        opened: Opened { pins, edition, .. },
        ..
    } = plan(kind).await?;
    let snapshot = pins
        .get(PLACES_SOURCE.as_str())
        .with_context(|| format!("{PLACES_SOURCE} is not pinned"))?
        .to_string();
    let work = Path::new(&summary_path)
        .parent()
        .context("the summary has no folder")?;
    let read = LakehouseRead::from_env()?;
    let input = SideInput {
        work,
        read: &read,
        pins: &NearbyPins(pins.clone()),
        parcels: &parcels_filters(stage),
        every_sido: comparison.placed.is_some(),
        served_edition: &edition,
        snapshot: &snapshot,
        stamp: &chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        held: comparison.held,
        keyed: comparison.keyed,
        // One limit for both, under what the first side leaves the second: a session's own is what is free when it opens.
        memory: DuckDbParquetStage::open(work)?.memory_limit_bytes()? / 4 * 3,
    };
    let sides = BTreeMap::from([
        ("stage_rows", build_side(&input, "stage_rows", stage, None)?),
        (
            "folder_rows",
            build_side(
                &input,
                "folder_rows",
                folder,
                comparison.placed.as_ref().zip(comparison.listed.as_ref()),
            )?,
        ),
    ]);
    let duck = DuckDbParquetStage::open_reading_lakehouse(work, &read)?;
    let connection = duck.connection();
    for rows in ["stage_rows", "folder_rows"] {
        connection.execute_batch(&format!(
            "CREATE VIEW {rows} AS FROM read_parquet({})",
            built_file(work, rows, "*")?
        ))?;
    }
    let key = contract(table)?
        .current_row_latest()
        .with_context(|| format!("{table} has no row key"))?
        .key;
    let mut columns = content_columns(contract(table)?);
    let content = differ(connection, &columns.join(", "))?;
    let unlabelled = differ(connection, &unlabelled(stage.section_column()))?;
    let listed = comparison.listed.as_ref().map(Listed::keyed);
    columns.push("row_digest");
    let compared = json!({
        "sides": sides, "parcels": differ(connection, "pnu")?, "content": content,
        "unlabelled": unlabelled,
        "placed": comparison.placed.as_ref().zip(listed.as_ref())
            .map(|(_, listed)| placed_apart(connection, listed)).transpose()?,
        "lost": listed.as_ref().map(|listed| {
            let causes = comparison.placed.as_ref().map(|_| built_file(work, CAUSES, "*")).transpose()?;
            lost(connection, listed, causes.as_deref())
        }).transpose()?,
        "digest": differ(connection, "pnu, row_digest")?,
        "first_differences": first_differences(connection, key, &columns)?,
    });
    println!("dataset-rehearsal {table} {compared}");
    write_summary(
        &summary_path,
        &json!({
            "job": kind.job, "engine": "duckdb", "table": table, "outcome": "rehearsed",
            "served_edition": edition, "pins": pins, "compared": compared,
            "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
            "seconds": started.elapsed().as_secs_f64(),
        }),
    )
}

/// What every side is built from.
struct SideInput<'a> {
    work: &'a Path,
    read: &'a LakehouseRead,
    pins: &'a NearbyPins,
    /// [`parcels_filters`] of the serving stage.
    parcels: &'a BTreeMap<&'static str, Vec<String>>,
    /// Whether every 시도 is built, or [`SIDO`] alone.
    every_sido: bool,
    served_edition: &'a str,
    snapshot: &'a str,
    stamp: &'a str,
    held: &'static str,
    keyed: Option<(&'static str, &'static str)>,
    memory: u64,
}

/// Of each table of parcels' rows `stage` reads, the predicates that keep the 시도's: a row lies on every parcel a row
/// set reads it by. Both sides read through the serving stage's, so the rows it leaves out are missing from both alike.
fn parcels_filters(stage: &dyn KindVersionsStage) -> BTreeMap<&'static str, Vec<String>> {
    let mut filters = BTreeMap::<_, Vec<_>>::new();
    for set in stage.row_sets() {
        if set.prepared.is_none() {
            let pnu = set.pnu;
            filters
                .entry(set.source)
                .or_default()
                .push(format!("({pnu} >= '{SIDO}' AND {pnu} < '{SIDO}:')"));
        }
    }
    filters
}

/// Names each pinned input as the stage's `Source::Local` reads it (`<namespace>_<table>`): read so, a table's current
/// rows are its contract's rule over its rows at the pin.
fn name_inputs(connection: &Connection, input: &SideInput<'_>) -> anyhow::Result<()> {
    let pinned = Source::Pinned {
        catalog: LAKEHOUSE_CATALOG,
        pins: input.pins,
    };
    for table in input.pins.0.keys() {
        let kept = input
            .parcels
            .get(table.as_str())
            .map_or_else(String::new, |kept| format!(" WHERE {}", kept.join(" OR ")));
        connection
            .execute_batch(&format!(
                "CREATE VIEW {} AS FROM {}{kept};",
                Source::Local.of(table)?,
                pinned.of(table)?
            ))
            .with_context(|| format!("cannot read {table} at its pin"))?;
    }
    Ok(())
}

/// Builds the 시도 with `stage`, each into its file of `rows`, and what that took; with `placed` (the folder's side) also
/// what the document's ceiling cuts ([`Cut`]), and why a document may not list an entry ([`CAUSES`]).
fn build_side(
    input: &SideInput<'_>,
    rows: &str,
    stage: &dyn KindVersionsStage,
    placed: Option<(&Placed, &Listed)>,
) -> anyhow::Result<Value> {
    let at = Instant::now();
    // A session of its own: what one side read stays in no cache the other reads from.
    let duck = DuckDbParquetStage::open_reading_lakehouse(input.work, input.read)?;
    duck.hold_to(input.memory)?;
    let connection = duck.connection();
    connection.execute_batch(MEASURED_SQL)?;
    name_inputs(connection, input)?;
    let dir = Spool::new(input.work.join("spool"))?;
    let spooled = spool(
        stage,
        connection,
        &Source::Local,
        input.served_edition,
        "",
        dir.path(),
    )?;
    let read_seconds = at.elapsed().as_secs_f64();
    // Before the 시도 is loaded, every byte read came from the lakehouse.
    let lakehouse_bytes = measured(connection)?.bytes_read;
    let keys = input
        .keyed
        .map(|(rows, key)| keys_placed(connection, dir.path(), rows, key))
        .transpose()?;
    if let Some((placed, listed)) = placed {
        leave_causes(
            connection,
            dir.path(),
            placed.steps,
            listed.key,
            &built_file(input.work, CAUSES, "all")?,
        )?;
    }
    let sidos = if input.every_sido {
        spooled.sidos.clone()
    } else {
        BTreeSet::from([SIDO.to_owned()])
    };
    let (mut loaded, mut cut) = (0, Cut::default());
    for sido in &sidos {
        loaded += load_region(stage, connection, dir.path(), "", sido)?;
        build_in_parts(stage, connection, true, input.snapshot, input.stamp)?;
        connection.execute_batch(&format!(
            "COPY built TO {} (FORMAT parquet)",
            built_file(input.work, rows, sido)?
        ))?;
        if let Some((placed, _)) = placed {
            cut.add(&cut_of(connection, placed, stage.section_column())?);
        }
    }
    let peaks = measured(connection)?;
    let seconds = at.elapsed().as_secs_f64();
    let (documents, records): (i64, i64) = connection.query_row(
        &format!(
            "SELECT count(*), CAST(coalesce(sum({}), 0) AS BIGINT) FROM read_parquet({})",
            input.held,
            built_file(input.work, rows, "*")?
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        documents > 0 && records > 0 && loaded > 0,
        "{rows} of 시도 {sidos:?} is empty: nothing to compare"
    );
    Ok(
        json!({"sidos": sidos, "documents": documents, "records_held": records,
               "cut": placed.map(|_| cut), "keys": keys,
               "input_rows": loaded, "served_parcels": spooled.served_parcels,
               "seconds": seconds, "read_seconds": read_seconds,
               "read_millis": spooled.read_millis, "lakehouse_bytes_read": lakehouse_bytes,
               "duckdb_peak_buffer_bytes": peaks.buffer_bytes,
               "duckdb_peak_spill_bytes": peaks.spill_bytes,
               "duckdb_memory_limit_bytes": duck.memory_limit_bytes()?}),
    )
}

/// How many of the `key`s the spool `rows` under `dir` holds stand on a parcel, and how many on none.
fn keys_placed(
    connection: &Connection,
    dir: &Path,
    rows: &str,
    key: &str,
) -> anyhow::Result<Value> {
    let files = foundation_publisher_silver::duckdb_parquet_stage::sql_path(
        &dir.join(rows).join("*").join("*.parquet"),
    )?;
    Ok(connection.query_row(
        &format!(
            "SELECT count(DISTINCT {key}) FILTER (pnu IS NOT NULL), count(DISTINCT {key}) FILTER (pnu IS NULL) \
             FROM read_parquet('{files}', hive_partitioning = false)"
        ),
        [],
        |row| Ok(json!({"on_a_parcel": row.get::<_, i64>(0)?, "on_none": row.get::<_, i64>(1)?})),
    )?)
}

/// What the documents' ceiling cuts.
#[derive(Debug, Default, Eq, PartialEq, serde::Serialize)]
struct Cut {
    /// Parcels with more rounds than their document lists.
    parcels: i64,
    /// The rounds their documents drop, and those of them still to close.
    rounds: i64,
    open_rounds: i64,
    /// Of the parcels, those still past the ceiling were what their rounds share written once.
    parcels_once: i64,
    /// The most rounds a parcel has, and the most bytes the rounds of one would take uncut: as they are written, and
    /// were what they share written once. With each, how many parcels would take more than [`HEAVY`].
    most_rounds: i64,
    most_bytes: i64,
    heavy_parcels: i64,
    most_bytes_once: i64,
    heavy_parcels_once: i64,
}

/// The bytes past which a phone is not handed a document in one read.
const HEAVY: u32 = 1024 * 1024;

impl Cut {
    fn add(&mut self, other: &Self) {
        self.parcels += other.parcels;
        self.rounds += other.rounds;
        self.open_rounds += other.open_rounds;
        self.parcels_once += other.parcels_once;
        self.most_rounds = self.most_rounds.max(other.most_rounds);
        self.most_bytes = self.most_bytes.max(other.most_bytes);
        self.heavy_parcels += other.heavy_parcels;
        self.most_bytes_once = self.most_bytes_once.max(other.most_bytes_once);
        self.heavy_parcels_once += other.heavy_parcels_once;
    }
}

/// What the ceiling cuts of the loaded rounds of `placed`, beside the `document` built of them.
fn cut_of(connection: &Connection, placed: &Placed, document: &str) -> anyhow::Result<Cut> {
    let Placed {
        rounds,
        closes,
        open,
        shared: [within, beside],
        ceiling,
        ..
    } = placed;
    connection
        .query_row(
            &format!(
                "WITH counted AS ( \
                   SELECT pnu, count(*) AS held, \
                     held - coalesce(any_value(json_array_length({document}, '$.rounds')), 0) AS dropped \
                   FROM {rounds} LEFT JOIN built USING (pnu) GROUP BY pnu), \
                 held AS ( \
                   SELECT *, CAST(entry_json AS JSON) AS entry, \
                     row_number() OVER (PARTITION BY pnu ORDER BY {closes} DESC) <= dropped AND {open} AS lost_open \
                   FROM {rounds} JOIN (FROM counted WHERE dropped > 0) USING (pnu)), \
                 entries AS ( \
                   SELECT pnu, any_value(dropped) AS dropped, count(*) FILTER (lost_open) AS open_dropped, \
                     sum(length(entry_json) + 1) AS bytes, \
                     sum(coalesce(list_sum(list_transform({within}, \
                       lambda part: length(CAST(part AS VARCHAR)))), 0)) AS repeated \
                   FROM held GROUP BY pnu), \
                 parts AS ( \
                   SELECT pnu, coalesce(sum(length(part)) FILTER (within), 0) AS within_once, \
                     coalesce(sum(length(part)) FILTER (NOT within), 0) AS beside_once \
                   FROM (SELECT DISTINCT pnu, true AS within, unnest(CAST({within} AS VARCHAR[])) AS part FROM held \
                     UNION ALL \
                     SELECT DISTINCT pnu, false, unnest(CAST({beside} AS VARCHAR[])) FROM held) \
                   GROUP BY pnu), \
                 sized AS ( \
                   SELECT dropped, open_dropped, CAST(bytes + coalesce(beside_once, 0) AS BIGINT) AS whole, \
                     CAST(whole - repeated + coalesce(within_once, 0) AS BIGINT) AS once \
                   FROM entries LEFT JOIN parts USING (pnu)) \
                 SELECT count(*), CAST(coalesce(sum(dropped), 0) AS BIGINT), \
                   CAST(coalesce(sum(open_dropped), 0) AS BIGINT), count(*) FILTER (once > {ceiling}), \
                   coalesce((SELECT max(held) FROM counted), 0), \
                   coalesce(max(whole), 0), count(*) FILTER (whole > {HEAVY}), \
                   coalesce(max(once), 0), count(*) FILTER (once > {HEAVY}) \
                 FROM sized"
            ),
            [],
            |row| {
                Ok(Cut {
                    parcels: row.get(0)?,
                    rounds: row.get(1)?,
                    open_rounds: row.get(2)?,
                    parcels_once: row.get(3)?,
                    most_rounds: row.get(4)?,
                    most_bytes: row.get(5)?,
                    heavy_parcels: row.get(6)?,
                    most_bytes_once: row.get(7)?,
                    heavy_parcels_once: row.get(8)?,
                })
            },
        )
        .context("what the ceiling cuts")
}

/// The file of why a document of the folder's side may not list an entry.
const CAUSES: &str = "causes";

/// Writes `(key, why)` of each entry of the folder's `steps` under `dir` to `file`. Of one whose number no parcel stands
/// under, `no_line` when no place of the bridge has held the number, else how many numbers the place that held it last
/// holds open (`place_id_join::OFFICIAL_PNUS_SQL` carries a number to the one its place holds alone). One on a parcel is
/// missing from its document only `past_the_ceiling`.
fn leave_causes(
    connection: &Connection,
    dir: &Path,
    steps: &[&str],
    key: &str,
    file: &str,
) -> anyhow::Result<()> {
    let spooled = |name: &str| -> anyhow::Result<String> {
        Ok(format!(
            "read_parquet('{}', hive_partitioning = false)",
            foundation_publisher_silver::duckdb_parquet_stage::sql_path(
                &dir.join(name).join("*").join("*.parquet")
            )?
        ))
    };
    let entries = steps
        .iter()
        .map(|step| {
            Ok(format!(
                "SELECT pnu, CAST(entry_json AS JSON) AS entry FROM {}",
                spooled(step)?
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?
        .join(" UNION ALL ");
    let ledger = contract(BRIDGE_SOURCE.as_str())?;
    let bridge = with_contract_columns(
        connection,
        ledger,
        &Source::Local.current(BRIDGE_SOURCE.as_str())?,
    )?;
    let lines = ledger
        .current_row_latest()
        .with_context(|| format!("{BRIDGE_SOURCE} has no row key"))?
        .current_rows_sql(
            &bridge,
            &["code", "place_id", "valid_to"],
            &format!(
                "unit = 'parcel' AND place_id IN (SELECT place_id FROM {bridge} \
                 WHERE unit = 'parcel' AND code IN (SELECT pnu FROM stranded))"
            ),
        );
    connection
        .execute_batch(&format!(
            "COPY (WITH entries AS ({entries}), \
               stranded AS (FROM entries ANTI JOIN {served} USING (pnu)), \
               lines AS ({lines}), \
               held AS (SELECT code AS pnu, place_id FROM lines QUALIFY row_number() OVER ( \
                 PARTITION BY code ORDER BY valid_to IS NOT NULL, valid_to DESC, place_id) = 1), \
               open AS (SELECT place_id, count(DISTINCT code) AS numbers FROM lines \
                 WHERE valid_to IS NULL GROUP BY place_id) \
             SELECT {key} AS key, CASE WHEN held.pnu IS NULL THEN 'no_line' \
               WHEN numbers IS NULL THEN 'no_open_number' WHEN numbers = 1 THEN 'one_open_number' \
               ELSE 'several_open_numbers' END AS why \
             FROM stranded LEFT JOIN held USING (pnu) LEFT JOIN open USING (place_id) \
             UNION ALL SELECT {key}, 'past_the_ceiling' FROM entries SEMI JOIN {served} USING (pnu)) \
             TO {file} (FORMAT parquet)",
            served = spooled("served")?,
        ))
        .context("why a document may not list an entry")
}

/// How many entries (`listed` of a document) the stage lists and the folder lists on no parcel, by why
/// ([`leave_causes`]) when its file `causes` is given.
fn lost(connection: &Connection, listed: &str, causes: Option<&str>) -> anyhow::Result<Vec<Value>> {
    let keys = |rows: &str| {
        format!("(SELECT DISTINCT key FROM (SELECT unnest({listed}, max_depth := 2) FROM {rows}))")
    };
    let why = causes.map_or_else(
        || "(SELECT NULL AS key, NULL AS why WHERE false)".to_owned(),
        |file| format!("(SELECT DISTINCT key, why FROM read_parquet({file}))"),
    );
    let mut statement = connection.prepare(&format!(
        "SELECT coalesce(why, 'unknown') AS because, count(*) \
         FROM (FROM {} ANTI JOIN {} USING (key)) LEFT JOIN {why} USING (key) \
         GROUP BY because ORDER BY because",
        keys("stage_rows"),
        keys("folder_rows"),
    ))?;
    let rows = statement.query_map([], |row| {
        Ok(json!({"why": row.get::<_, String>(0)?, "entries": row.get::<_, i64>(1)?}))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// `pnu` and the `document` without how its entries were placed: what the two sides must hold alike.
fn unlabelled(document: &str) -> String {
    format!(
        "pnu, regexp_replace({document}, '\"attached_via\":\"[^\"]*\"', '\"attached_via\":null', 'g') AS document"
    )
}

/// Keeps every statement's peaks and bytes read where [`measured`] sums them.
const MEASURED_SQL: &str = "\
SET tracked_metrics = ['system.peak_buffer_memory', 'system.peak_temp_dir_size', \
    'io.total_bytes_read']; \
CALL enable_logging('Metrics', storage = 'memory');";

/// The most memory and spilled disk one statement of a session held, and the bytes all of them read.
struct Measured {
    buffer_bytes: i64,
    spill_bytes: i64,
    bytes_read: i64,
}

fn measured(connection: &Connection) -> anyhow::Result<Measured> {
    connection
        .query_row(
            "SELECT CAST(coalesce(max(value::DOUBLE) \
                 FILTER (metric = 'system.peak_buffer_memory'), 0) AS BIGINT), \
               CAST(coalesce(max(value::DOUBLE) \
                 FILTER (metric = 'system.peak_temp_dir_size'), 0) AS BIGINT), \
               CAST(coalesce(sum(value::DOUBLE) \
                 FILTER (metric = 'io.total_bytes_read'), 0) AS BIGINT) \
             FROM duckdb_logs_parsed('Metrics')",
            [],
            |row| {
                Ok(Measured {
                    buffer_bytes: row.get(0)?,
                    spill_bytes: row.get(1)?,
                    bytes_read: row.get(2)?,
                })
            },
        )
        .context("DuckDB kept no measure of its statements")
}

/// The file a side's rows of `sido` are kept in (`*` for every one), as SQL text.
fn built_file(work: &Path, rows: &str, sido: &str) -> anyhow::Result<String> {
    Ok(format!(
        "'{}'",
        foundation_publisher_silver::duckdb_parquet_stage::sql_path(
            &work.join(format!("{rows}.{sido}.parquet"))
        )?
    ))
}

/// Up to five rows that differ, each by its `key` with the names of the columns that do; no value.
fn first_differences(
    connection: &Connection,
    key: &[&str],
    columns: &[&str],
) -> anyhow::Result<Vec<Value>> {
    let key = key.join(", ");
    let differs = |column: &&str| format!("s.{column} IS DISTINCT FROM f.{column}");
    let named = columns
        .iter()
        .map(|column| format!("CASE WHEN {} THEN '{column}' END", differs(column)))
        .collect::<Vec<_>>()
        .join(", ");
    let any = columns.iter().map(differs).collect::<Vec<_>>().join(" OR ");
    let mut statement = connection.prepare(&format!(
        "SELECT to_json({{'key': [{key}], 'columns': list_filter([{named}], lambda name: name IS NOT NULL)}})::VARCHAR \
         FROM stage_rows s FULL JOIN folder_rows f USING ({key}) WHERE {any} ORDER BY {key} LIMIT 5"
    ))?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    rows.iter()
        .map(|row| serde_json::from_str(row).context("a difference is not JSON"))
        .collect()
}

/// The entries (`entries` of a document) the two sides do not place alike, counted by how the stage and the folder each
/// placed them: `not_there` where a side has the entry on no such parcel.
fn placed_apart(connection: &Connection, entries: &str) -> anyhow::Result<Vec<Value>> {
    let side = |rows: &str| {
        format!("(SELECT pnu, unnest({entries}, max_depth := 2), true AS there FROM {rows})")
    };
    let via = |side: &str| {
        format!("CASE WHEN {side}.there THEN coalesce({side}.via, 'its_own_number') ELSE 'not_there' END")
    };
    let mut statement = connection.prepare(&format!(
        "SELECT {} AS by_stage, {} AS by_folder, count(*) \
         FROM {} s FULL JOIN {} f USING (pnu, key) \
         GROUP BY ALL HAVING by_stage <> by_folder ORDER BY ALL",
        via("s"),
        via("f"),
        side("stage_rows"),
        side("folder_rows"),
    ))?;
    let rows = statement.query_map([], |row| {
        Ok(
            json!({"stage": row.get::<_, String>(0)?, "folder": row.get::<_, String>(1)?,
                  "entries": row.get::<_, i64>(2)?}),
        )
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The rows of `columns` one side holds and the other does not.
fn differ(connection: &Connection, columns: &str) -> anyhow::Result<Value> {
    let side = |rows: &str| format!("(SELECT {columns} FROM {rows})");
    connection
        .query_row(
            &rows_on_one_side_sql(&side("stage_rows"), &side("folder_rows")),
            [],
            |row| {
                Ok(json!({"stage_only": row.get::<_, i64>(0)?, "folder_only": row.get::<_, i64>(1)?}))
            },
        )
        .with_context(|| format!("comparing {columns}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_waits_beside_a_stage_that_reads_all_it_reads() -> anyhow::Result<()> {
        for Comparison { job, folder, .. } in &COMPARISONS {
            let kind = named(job).with_context(|| format!("no lane {job}"))?;
            assert!(
                matches!(kind.partitioning, Partitioning::Sido { .. }),
                "{job}"
            );
            let served = kind.inputs()?;
            for read in dataset_folders::stage(folder)?.inputs() {
                assert!(served.contains(&read), "{job}: {read}");
            }
        }
        Ok(())
    }

    /// Two buildings of one parcel are two rows, and only the one that differs is named; a price no parcel holds is
    /// counted apart.
    #[test]
    fn a_table_of_more_than_one_row_a_parcel_is_compared_row_by_row() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE stage_rows AS FROM (VALUES ('9', 'a', '1'), ('9', 'b', '2')) v(pnu, building_id, units_json); \
             CREATE TABLE folder_rows AS FROM (VALUES ('9', 'a', '1'), ('9', 'b', '3')) v(pnu, building_id, units_json);",
        )?;
        let key = contract("gold.unit_official_price")?
            .current_row_latest()
            .context("a row key")?
            .key;
        assert_eq!(
            first_differences(&connection, key, &["pnu", "building_id", "units_json"])?,
            [json!({"key": ["9", "b"], "columns": ["units_json"]})]
        );
        let dir = tempfile::tempdir()?;
        foundation_publisher_silver::kind_versions_stage::spool_by_sido(
            &connection,
            "SELECT * FROM (VALUES ('99', 'u1'), ('99', 'u1'), (NULL, 'u2')) v(pnu, unit)",
            &foundation_publisher_silver::duckdb_parquet_stage::sql_path(dir.path())?,
            "prices",
        )?;
        assert_eq!(
            keys_placed(&connection, dir.path(), "prices", "unit")?,
            json!({"on_a_parcel": 1, "on_none": 1})
        );
        Ok(())
    }

    /// A round the folder leaves out, one it adds and one it places by another path, each counted by its cause.
    #[test]
    fn what_the_two_sides_place_apart_is_counted_by_how_each_placed_it() -> anyhow::Result<()> {
        for (job, column, list) in [
            (
                "build-parcel-public-auction-versions",
                "public_auction_json",
                "rounds",
            ),
            (
                "build-parcel-court-auction-versions",
                "court_auction_json",
                "sale_results",
            ),
        ] {
            let listed = COMPARISONS
                .iter()
                .find(|waits| waits.job == job)
                .and_then(|waits| waits.listed.as_ref())
                .with_context(|| format!("{job} compares no placement"))?;
            let entry = |item: u8, via: Option<&str>| {
                json!({"cltr_mng_no": item.to_string(), "pbct_cdtn_no": 1, "court_office_code": "B999999",
                       "case_no": item.to_string(), "property_seq": 1, "item_seq": 1, "attached_via": via})
            };
            let connection = Connection::open_in_memory()?;
            for (rows, held) in [
                (
                    "stage_rows",
                    [
                        entry(1, None),
                        entry(2, Some("earlier")),
                        entry(3, Some("code")),
                    ],
                ),
                (
                    "folder_rows",
                    [
                        entry(1, None),
                        entry(4, Some("later")),
                        entry(3, Some("later")),
                    ],
                ),
            ] {
                let mut document = json!({"rounds": [], "sale_results": []});
                document[list] = json!(held);
                connection.execute_batch(&format!(
                    "CREATE TABLE {rows} AS SELECT '9999900001' AS pnu, '{document}' AS {column};"
                ))?;
            }
            assert_eq!(
                placed_apart(&connection, &listed.keyed())?,
                [
                    json!({"stage": "code", "folder": "later", "entries": 1}),
                    json!({"stage": "earlier", "folder": "not_there", "entries": 1}),
                    json!({"stage": "not_there", "folder": "later", "entries": 1}),
                ],
                "{job}"
            );
        }
        Ok(())
    }

    /// An entry only the stage lists is counted by what the ledger holds of its number, read as the ledger's rows stand
    /// now: the closed line of the third is a newer version of its open one. The number of the first is a parcel's.
    #[test]
    fn a_lost_entry_is_counted_by_the_state_of_its_number() -> anyhow::Result<()> {
        let listed = Listed {
            entries: "json_extract(j, '$[*]')",
            key: "entry->>'n'",
        };
        let connection = Connection::open_in_memory()?;
        let dir = tempfile::tempdir()?;
        let root = foundation_publisher_silver::duckdb_parquet_stage::sql_path(dir.path())?;
        connection.execute_batch(
            r#"CREATE TABLE stage_rows AS SELECT '9999900001' AS pnu,
                 '[{"n":0},{"n":1},{"n":2},{"n":3},{"n":4}]' AS j;
               CREATE TABLE folder_rows AS SELECT '9999900001' AS pnu, '[{"n":0}]' AS j;
               CREATE TABLE gold_place_id_bridge AS FROM (VALUES
                 ('parcel', '99', 'p3', '9999900003', '2020', 1, NULL),
                 ('parcel', '99', 'p3', '9999900003', '2020', 2, '2021'),
                 ('parcel', '99', 'p4', '9999900004', '2020', 1, '2021'),
                 ('parcel', '99', 'p4', '9999900014', '2021', 1, NULL),
                 ('parcel', '99', 'p4', '9999900024', '2021', 1, NULL))
                 t(unit, scope, place_id, code, valid_from, version_seq, valid_to);"#,
        )?;
        for (name, rows) in [
            (
                "served",
                "SELECT unnest(['9999900000', '9999900001']) AS pnu",
            ),
            (
                "step",
                r#"SELECT '999990000' || n AS pnu, '{"n":' || n || '}' AS entry_json FROM range(6) t(n)"#,
            ),
        ] {
            foundation_publisher_silver::kind_versions_stage::spool_by_sido(
                &connection,
                rows,
                &root,
                name,
            )?;
        }
        let file = format!("'{root}/causes.parquet'");
        leave_causes(&connection, dir.path(), &["step"], listed.key, &file)?;
        assert_eq!(
            lost(&connection, &listed.keyed(), Some(&file))?,
            [
                json!({"why": "no_line", "entries": 1}),
                json!({"why": "no_open_number", "entries": 1}),
                json!({"why": "past_the_ceiling", "entries": 1}),
                json!({"why": "several_open_numbers", "entries": 1}),
            ]
        );
        assert_eq!(
            lost(&connection, &listed.keyed(), None)?,
            [json!({"why": "unknown", "entries": 4})]
        );
        Ok(())
    }

    /// A document that differs in how its entries were placed alone is the same document.
    #[test]
    fn a_label_alone_makes_no_difference() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            r#"CREATE TABLE stage_rows AS FROM (VALUES ('1', '[{"attached_via":null,"n":1}]'),
                 ('2', '[{"attached_via":null,"n":1}]')) t(pnu, j);
               CREATE TABLE folder_rows AS FROM (VALUES ('1', '[{"attached_via":"lineage:official","n":1}]'),
                 ('2', '[{"attached_via":"lineage:official","n":2}]')) t(pnu, j);"#,
        )?;
        assert_eq!(
            differ(&connection, &unlabelled("j"))?,
            json!({"stage_only": 1, "folder_only": 1})
        );
        Ok(())
    }

    /// The first document drops its later two rounds, one of them open; the second drops the only one it has. What the
    /// first's rounds share is counted once, and it still is past the ceiling.
    #[test]
    fn what_the_ceiling_cuts_is_counted_with_what_is_still_open() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            r#"CREATE TABLE rounds AS FROM (VALUES
                 ('9999900001', 1, '{"photos":["aaaaaaaa"],"n":1}', 'item'),
                 ('9999900001', 2, '{"photos":["aaaaaaaa"],"n":2}', 'item'),
                 ('9999900001', 3, '{"photos":["aaaaaaaa"],"n":3}', NULL),
                 ('9999900002', 1, '{"photos":[],"n":4}', NULL),
                 ('9999900003', 3, '{"photos":[],"n":5}', NULL)) t(pnu, day, entry_json, item_json);
               CREATE TABLE built AS FROM (VALUES ('9999900001', '{"rounds":[1]}'),
                 ('9999900003', '{"rounds":[1]}')) t(pnu, document);"#,
        )?;
        let placed = Placed {
            steps: &[],
            rounds: "rounds",
            closes: "day",
            open: "day >= 3",
            shared: ["[entry->'$.photos']", "[item_json]"],
            ceiling: 60,
        };
        assert_eq!(
            cut_of(&connection, &placed, "document")?,
            Cut {
                parcels: 2,
                rounds: 3,
                open_rounds: 1,
                parcels_once: 1,
                most_rounds: 3,
                // Three entries of 29 bytes and a comma, and one item; then less two of the three photo lists.
                most_bytes: 3 * 30 + 4,
                heavy_parcels: 0,
                most_bytes_once: 3 * 30 + 4 - 2 * 12,
                heavy_parcels_once: 0,
            }
        );
        Ok(())
    }

    /// The names and counts a person reads: which keys differ and where, never a value.
    #[test]
    fn a_difference_is_counted_and_named_without_its_value() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(MEASURED_SQL)?;
        connection.execute_batch(
            "CREATE TABLE stage_rows AS FROM (VALUES ('9999900001', 'same', 1), \
               ('9999900002', 'secret', 1), ('9999900003', 'gone', 1)) t(pnu, j, n); \
             CREATE TABLE folder_rows AS FROM (VALUES ('9999900001', 'same', 1), \
               ('9999900002', 'other', 1)) t(pnu, j, n);",
        )?;
        assert_eq!(
            differ(&connection, "pnu, j, n")?,
            json!({"stage_only": 2, "folder_only": 1})
        );
        assert_eq!(
            first_differences(&connection, &["pnu"], &["j", "n"])?,
            [
                json!({"key": ["9999900002"], "columns": ["j"]}),
                json!({"key": ["9999900003"], "columns": ["j", "n"]})
            ]
        );
        connection.execute_batch(
            "SET enable_profiling = 'no_output'; SET profiling_coverage = 'ALL'; \
             CREATE TABLE sorted AS SELECT hash(i) AS h FROM range(100000) t(i) ORDER BY h;",
        )?;
        assert!(measured(&connection)?.buffer_bytes > 0);
        Ok(())
    }
}
