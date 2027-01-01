//! The door of the place: where a number a source wrote becomes the place that holds it, once.
//!
//! A source names its parcel by the number the lot had then (a PNU, often a former one). `gold.place_number` says which
//! standing place each number belongs to, and a 시도's load reads every row through it: after the door a row is kept,
//! joined and written by its `place_id`, and the number a document shows is its place's current one, a label. A number
//! under a code its 동 had before the registry's first edition, or took after its last, is looked up under the codes the
//! registry knows ([`other_codes_sql`]). One that no standing place holds either way, or two do, passes into no document.
//!
//! The 시도 here is the one a place was born in (the first digits of its `place_unit`, which nothing moves), so a place
//! is built in one 시도 for good, whatever 시도 the numbers of its rows begin with.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::LakehouseRowVersions;

use crate::{
    input_source::Source,
    kind_versions_stage::{
        contract, elapsed, fill, holds_parquet, insert_changed_keys, is_plain, range_of, sidos_of,
        spool_anew, sql_dir, KindVersionsStage, RowSet, BASE_SUFFIX,
    },
    legal_dong_code_change_stage::former_codes_sql,
    place_id_join::{current_lines_sql, PLACES_SOURCE},
};

/// The version of the rows this module shapes: raise it in the change that changes a row here.
pub const CODE_VERSION: &str = "1";

/// Which standing place each number belongs to.
pub const NUMBERS_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::GOLD_PLACE_NUMBER.table_name;

/// The code in force each 법정동 code stands for.
pub const CODES_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LEGAL_DONG_CODE_CURRENT.table_name;

/// The spool of the standing places, each with the number it shows, and the one of every number with its place.
pub const SERVED: &str = "served";
pub(crate) const NUMBERS: &str = "numbers";

/// [`other_codes_sql`] of the read, and the numbers it adds: each no place has held as written, with the one place that has
/// it under the 동's codes the registry knows (the columns of [`NUMBERS`]). A kind's spool of that name holds those its rows
/// were written under ([`keep_other_numbers`]).
const OTHER_CODES: &str = "other_codes";
pub(crate) const OTHER_NUMBERS: &str = "other_numbers";

/// The places whose shown number or numbers the two sides of a partial run hold differently ([`leave_moved_places`]).
const MOVED: &str = "moved_places";

/// The numbers of the places that have held more than one, each with its place and whether the place shows it.
const SEVERAL: &str = "several";

/// Of a row set under [`one_number_a_place`], the numbers whose rows are left for another number of their place.
const OLDER: &str = "older";

/// `(name, sido, passed)`: the rows of a row set each 시도's load let through ([`account`] sums them).
const PASSED: &str = "passed_rows";

/// The numbers the rows of a table no PNU cuts were written under.
const WRITTEN: &str = "written";

/// What this module leaves beside a build's inputs: no input takes one's name.
pub(crate) const DOOR_NAMES: [&str; 10] = [
    SERVED,
    NUMBERS,
    OTHER_CODES,
    OTHER_NUMBERS,
    MOVED,
    SEVERAL,
    OLDER,
    PASSED,
    WRITTEN,
    DOOR,
];

/// The tables the door is read from.
pub const TABLES: [lakehouse_domain::TableName; 3] = [PLACES_SOURCE, NUMBERS_SOURCE, CODES_SOURCE];

/// Whether `table` is one the door is read from.
pub(crate) fn is_of_door(table: &str) -> bool {
    TABLES.iter().any(|of| of.as_str() == table)
}

/// Whether the door of a partial run's base is another one: `moved` names a table of it, or nothing.
pub(crate) fn has_moved(moved: &BTreeSet<String>) -> bool {
    moved.is_empty() || moved.iter().any(|table| is_of_door(table))
}

/// What a step reads to follow another lot its row names: each number a standing place has held (`pnu`), its `place_id`,
/// the `place_unit` it was born in and `shown_pnu`, the number that place shows.
pub(crate) const DOOR: &str = "door";

/// `(code, held)`: every other code of a 동 the registry knows, with each code it knows the 동's lots by.
///
/// `numbers` are the registry's (a `pnu` each), `codes` the rows of [`CODES_SOURCE`]. Only a 동 that each change took whole
/// has any ([`former_codes_sql`]): its lots kept the other nine digits of their numbers, so a number under `code` no place
/// has held names the lot that has it under `held`. The lots of a `code` the registry knows itself are looked for under
/// the newer ones alone. Every reader that turns a number into a place asks by this, and takes the place it finds only
/// when that is one: a lot number given again is another lot's under each code.
#[must_use]
pub fn other_codes_sql(codes: &str, numbers: &str) -> String {
    format!(
        "WITH former AS ({former}), \
         dong AS (\
           SELECT old_code AS code, current_code, hops FROM former \
           UNION ALL SELECT DISTINCT current_code, current_code, 0 FROM former), \
         known AS (\
           SELECT code AS held, current_code, hops AS held_hops FROM dong \
           WHERE code IN (SELECT DISTINCT substr(pnu, 1, 10) FROM {numbers})) \
         SELECT code, held FROM dong JOIN known USING (current_code) \
         WHERE hops > held_hops OR code NOT IN (SELECT held FROM known)",
        former = former_codes_sql(codes)
    )
}

/// `(pnu, place_id, place_unit)`: each number under a code of [`other_codes_sql`] (`codes`) that no place has held as
/// written, with every place that has it among `numbers` under the codes the registry knows: one at most of a 동 it knows
/// by one code (`held` `=`), as many as the codes of one it knows by several (`held` `>`).
fn under_other_codes_sql(numbers: &str, codes: &str, held: &str) -> String {
    let codes = format!(
        "(SELECT code, held FROM {codes} QUALIFY count(*) OVER (PARTITION BY code) {held} 1)"
    );
    format!(
        "SELECT o.pnu, o.place_id, o.place_unit FROM (\
           SELECT c.code || substr(n.pnu, 11, 9) AS pnu, n.place_id, n.place_unit \
           FROM {numbers} n JOIN {codes} c ON c.held = substr(n.pnu, 1, 10)) o \
         ANTI JOIN (SELECT pnu FROM {numbers} WHERE substr(pnu, 1, 10) IN (SELECT code FROM {codes})) own \
         ON own.pnu = o.pnu"
    )
}

/// `(pnu, place_id, place_unit)`: the numbers no place has held as written, each with the one place that has it.
///
/// Each is under a code of [`other_codes_sql`] (`codes`), and its place has it among `numbers` under the codes the
/// registry knows. A number two places have names neither.
#[must_use]
pub fn other_numbers_sql(numbers: &str, codes: &str) -> String {
    // Only the few 동 held under several codes are grouped: the others' lots are tens of millions.
    format!(
        "{} UNION ALL SELECT pnu, min(place_id), min(place_unit) FROM ({}) GROUP BY pnu \
         HAVING min(place_id) = max(place_id)",
        under_other_codes_sql(numbers, codes, "="),
        under_other_codes_sql(numbers, codes, ">")
    )
}

/// `(place_id, pnu, scope)`: the standing places at `source`, each with the number it shows and the 시도 it was born in.
fn served_sql(connection: &Connection, source: &Source<'_>) -> anyhow::Result<String> {
    let places = current_lines_sql(
        connection,
        source,
        PLACES_SOURCE,
        &["scope", "place_id", "status", "current_code"],
        "unit = 'parcel'",
    )?;
    Ok(format!(
        "SELECT place_id, current_code AS pnu, scope FROM ({places}) \
         WHERE status = 'current' AND current_code IS NOT NULL"
    ))
}

/// `(pnu, place_id, place_unit)`: every number at `source` with its place.
fn numbers_sql(connection: &Connection, source: &Source<'_>) -> anyhow::Result<String> {
    current_lines_sql(
        connection,
        source,
        NUMBERS_SOURCE,
        &["pnu", "place_id", "place_unit"],
        "TRUE",
    )
}

/// The text of [`DOOR`] over the numbers the relations `written` hold in their `pnu`: what the SQL of a table no PNU cuts
/// places its rows by. Only those numbers are kept, so the build holds none of the nation's others in memory.
///
/// # Errors
/// Returns an error when `source` does not pin a table or `DuckDB` cannot describe one.
pub(crate) fn door_sql(
    connection: &Connection,
    source: &Source<'_>,
    written: &[&str],
) -> anyhow::Result<String> {
    let numbers = numbers_sql(connection, source)?;
    let asked = written
        .iter()
        .map(|name| format!("SELECT pnu FROM {name}"))
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    Ok(format!(
        "WITH {WRITTEN} AS MATERIALIZED (SELECT DISTINCT pnu FROM ({asked}) WHERE pnu IS NOT NULL), \
         {OTHER_CODES} AS MATERIALIZED ({codes}), \
         {NUMBERS} AS MATERIALIZED (\
           SELECT * FROM ({numbers}) WHERE pnu IN (\
             SELECT pnu FROM {WRITTEN} UNION ALL \
             SELECT c.held || substr(w.pnu, 11, 9) FROM {WRITTEN} w JOIN {OTHER_CODES} c ON c.code = substr(w.pnu, 1, 10))) \
         SELECT n.pnu, n.place_id, n.place_unit, s.pnu AS shown_pnu \
         FROM (FROM {NUMBERS} UNION ALL ({others})) n JOIN ({served}) s USING (place_id) \
         WHERE n.pnu IN (SELECT pnu FROM {WRITTEN})",
        codes = other_codes_sql(
            &source.of(CODES_SOURCE.as_str())?,
            &format!("({numbers})")
        ),
        others = other_numbers_sql(NUMBERS, OTHER_CODES),
        served = served_sql(connection, source)?,
    ))
}

/// Every file of the spool `name` under `dir_text`: one at least, whatever was read ([`spool_by`]).
pub(crate) fn spooled(dir_text: &str, name: &str) -> String {
    format!("read_parquet('{dir_text}/{name}/*/*.parquet', hive_partitioning = false)")
}

/// Spools [`SERVED`] and [`NUMBERS`] at `source` under `dir_text` and leaves the [`OTHER_NUMBERS`] beside them; returns
/// each table's read time.
///
/// # Errors
/// Returns an error when `source` does not pin a table or `DuckDB` cannot read it.
pub(crate) fn spool_places(
    connection: &Connection,
    source: &Source<'_>,
    suffix: &str,
    dir_text: &str,
) -> anyhow::Result<BTreeMap<String, u64>> {
    let mut read_millis = BTreeMap::new();
    for (table, name, query, born) in [
        (
            PLACES_SOURCE,
            SERVED,
            served_sql(connection, source)?,
            "scope",
        ),
        (
            NUMBERS_SOURCE,
            NUMBERS,
            numbers_sql(connection, source)?,
            "place_unit",
        ),
    ] {
        let at = Instant::now();
        spool_anew(
            connection,
            &query,
            born,
            dir_text,
            &format!("{name}{suffix}"),
        )?;
        read_millis.insert(table.to_string(), elapsed(at));
    }
    let at = Instant::now();
    let numbers = spooled(dir_text, &format!("{NUMBERS}{suffix}"));
    let codes = format!("{OTHER_CODES}{suffix}");
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {codes} AS {other}; \
             CREATE OR REPLACE TEMP VIEW {OTHER_NUMBERS}{suffix} AS {others};",
            other = other_codes_sql(&source.of(CODES_SOURCE.as_str())?, &numbers),
            others = other_numbers_sql(&numbers, &codes),
        ))
        .context("the other codes of the 동 the registry knows")?;
    read_millis.insert(CODES_SOURCE.to_string(), elapsed(at));
    Ok(read_millis)
}

/// The predicate on `m.pnu` of the rows that may be of the places born in `born`: every row, when it names no 시도.
///
/// A source writes a place's row under any number the place has had, one of another 시도 among them, and the registry alone
/// knows them all: the 시도 of the numbers [`spool_places`] left of those places, and of the codes their 동 had that the
/// registry does not know ([`OTHER_CODES`]). [`load_region`] opens the parts of the same 시도.
///
/// # Errors
/// Returns an error when `DuckDB` cannot read the numbers.
pub(crate) fn written_range(
    connection: &Connection,
    dir: &Path,
    suffix: &str,
    born: Option<&BTreeSet<String>>,
) -> anyhow::Result<String> {
    let Some(born) = born else {
        return Ok("TRUE".to_owned());
    };
    let numbers = format!("{NUMBERS}{suffix}");
    let Some(held) = parts_of(dir, &sql_dir(dir)?, &numbers, born) else {
        return Ok("FALSE".to_owned());
    };
    range_of(
        connection,
        "m.pnu",
        &format!(
            "(WITH held AS (SELECT DISTINCT substr(pnu, 1, 10) AS code FROM {held}) \
              SELECT code AS pnu FROM held \
              UNION ALL SELECT o.code FROM {OTHER_CODES}{suffix} o SEMI JOIN held ON held.code = o.held)"
        ),
    )
}

/// The parts of the spool `name` in `dir` that hold the 시도 `of`; `None` when no row of them was written to one.
pub(crate) fn parts_of(
    dir: &Path,
    dir_text: &str,
    name: &str,
    of: &BTreeSet<String>,
) -> Option<String> {
    let parts = of
        .iter()
        .filter(|sido| dir.join(name).join(format!("sido={sido}")).is_dir())
        .map(|sido| format!("'{dir_text}/{name}/sido={sido}/*.parquet'"))
        .collect::<Vec<_>>();
    (!parts.is_empty()).then(|| {
        format!(
            "read_parquet([{}], hive_partitioning = false)",
            parts.join(", ")
        )
    })
}

/// Spools beside the numbers of `side` those of [`OTHER_NUMBERS`] (as `read` left them) that the rows of `spools` were
/// written under: what a 시도's load places a row by, and a partial run finds a changed row's place by.
///
/// # Errors
/// Returns an error when `DuckDB` cannot read a spool or write the numbers.
pub(crate) fn keep_other_numbers(
    connection: &Connection,
    dir: &Path,
    spools: &[String],
    read: &str,
    side: &str,
) -> anyhow::Result<()> {
    let dir_text = sql_dir(dir)?;
    let written = spools
        .iter()
        .filter(|name| holds_parquet(&dir.join(name)))
        .map(|name| format!("SELECT pnu FROM {}", spooled(&dir_text, name)))
        .collect::<Vec<_>>();
    let wanted = if written.is_empty() {
        "FALSE".to_owned()
    } else {
        format!(
            "pnu IN (SELECT pnu FROM ({written}) WHERE substr(pnu, 1, 10) IN (SELECT code FROM {OTHER_CODES}{read}))",
            written = written.join(" UNION ALL ")
        )
    };
    spool_anew(
        connection,
        &format!("SELECT * FROM {OTHER_NUMBERS}{read} WHERE {wanted}"),
        "place_unit",
        &dir_text,
        &format!("{OTHER_NUMBERS}{side}"),
    )
}

/// Leaves [`MOVED`] from the two sides' spools of [`spool_places`]: empty unless the door `moved`.
///
/// # Errors
/// Returns an error when `DuckDB` cannot read a spool.
pub(crate) fn leave_moved_places(
    connection: &Connection,
    dir: &Path,
    moved: bool,
) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {MOVED} (place_id VARCHAR);"
    ))?;
    if moved {
        for name in [SERVED, NUMBERS] {
            insert_changed_keys(connection, dir, name, "place_id", MOVED)?;
        }
    }
    Ok(())
}

/// Leaves [`DOOR`] over the spools of [`spool_places`]. A row's own number needs none of it: the 시도's load places it.
///
/// # Errors
/// Returns an error when `DuckDB` cannot read a spool.
pub(crate) fn leave_door(
    connection: &Connection,
    suffix: &str,
    dir_text: &str,
) -> anyhow::Result<()> {
    Ok(connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP VIEW {DOOR}{suffix} AS \
         SELECT n.pnu, n.place_id, n.place_unit, s.pnu AS shown_pnu \
         FROM (FROM {} UNION ALL FROM {OTHER_NUMBERS}{suffix}) n JOIN {} s USING (place_id);",
        spooled(dir_text, &format!("{NUMBERS}{suffix}")),
        spooled(dir_text, &format!("{SERVED}{suffix}"))
    ))?)
}

/// The 시도 of the numbers that the places born in each 시도 show, over the standing places [`spool_places`] left in `dir`: a
/// source tells of a place under the 시도 of its number, whichever 시도 it was born in.
///
/// # Errors
/// Returns an error when `DuckDB` cannot read the spool.
pub fn shown_in(
    connection: &Connection,
    dir: &Path,
) -> anyhow::Result<BTreeMap<String, BTreeSet<String>>> {
    let served = spooled(&sql_dir(dir)?, SERVED);
    let mut shown: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut statement = connection.prepare(&format!(
        "SELECT DISTINCT scope, substr(pnu, 1, 2) FROM {served}"
    ))?;
    for row in statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))? {
        let (born, now) = row?;
        shown.entry(born).or_default().insert(now);
    }
    Ok(shown)
}

/// Loads the places born in `sido` of what `spool` (`kind_versions_stage`) left in `dir` under `suffix`, with their rows.
///
/// It leaves `served<suffix>(place_id, place_unit, pnu)`, the places with the number each shows, and each row set as
/// `<name><suffix>`, its rows on those places by `place_id` in the column's place ([`one_number_a_place`]); with an empty
/// suffix also an empty `built`. A set that reads its own `pnu` keeps it: the number its source wrote. `numbers<suffix>`
/// stays for what [`KindVersionsStage::load_more`] places. Returns the row sets' rows. A 시도 the spool holds nothing of
/// loads empty.
///
/// # Errors
/// Returns an error when `sido` is not two digits, a standing place's own number is not among the numbers (the two tables
/// are of two releases) or `DuckDB` cannot read a spool.
pub fn load_region(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    dir: &Path,
    suffix: &str,
    sido: &str,
) -> anyhow::Result<u64> {
    ensure!(
        sido.len() == 2 && sido.bytes().all(|byte| byte.is_ascii_digit()),
        "the 시도 {sido:?} is not two digits"
    );
    let dir_text = sql_dir(dir)?;
    let read = |name: &str, of: &BTreeSet<String>| parts_of(dir, &dir_text, name, of);
    let born = BTreeSet::from([sido.to_owned()]);
    let rows_of = |name: &str, columns: &[&str]| {
        let name = format!("{name}{suffix}");
        read(&name, &born).map_or_else(
            || none_of(&dir_text, &name, columns),
            |rows| format!("SELECT {} FROM {rows}", columns.join(", ")),
        )
    };
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP VIEW {NUMBERS}{suffix} AS {numbers} UNION ALL {others}; \
         CREATE OR REPLACE TABLE {SERVED}{suffix} AS \
           SELECT s.place_id, n.place_unit, s.pnu FROM ({served}) s \
           LEFT JOIN {NUMBERS}{suffix} n ON n.pnu = s.pnu AND n.place_id = s.place_id; \
         CREATE OR REPLACE TABLE {SEVERAL} AS \
           WITH former AS (\
             SELECT n.pnu, place_id, s.pnu AS shown FROM {NUMBERS}{suffix} n JOIN {SERVED}{suffix} s USING (place_id) \
             WHERE n.pnu <> s.pnu) \
           SELECT pnu, place_id, false AS own FROM former UNION ALL SELECT DISTINCT shown, place_id, true FROM former;",
        numbers = rows_of(NUMBERS, &["pnu", "place_id", "place_unit"]),
        others = rows_of(OTHER_NUMBERS, &["pnu", "place_id", "place_unit"]),
        served = rows_of(SERVED, &["place_id", "pnu"]),
    ))?;
    let apart: i64 = connection.query_row(
        &format!("SELECT count(*) FROM {SERVED}{suffix} WHERE place_unit IS NULL"),
        [],
        |row| row.get(0),
    )?;
    ensure!(
        apart == 0,
        "{apart} standing places of 시도 {sido} show a number {NUMBERS_SOURCE} does not give them: it is of another \
         release than {PLACES_SOURCE}"
    );
    // The rows of these places were spooled by the numbers their sources wrote.
    let written = sidos_of(connection, &format!("{NUMBERS}{suffix}"))?;
    connection.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS {PASSED} \
           (name VARCHAR, sido VARCHAR, passed UBIGINT, PRIMARY KEY (name, sido));"
    ))?;
    let mut rows = 0;
    for set in stage.row_sets() {
        rows += load_row_set(connection, dir, suffix, sido, &written, &set)?;
    }
    connection.execute_batch(&format!(
        "DROP TABLE {SEVERAL}; DROP TABLE IF EXISTS {OLDER};"
    ))?;
    rows += stage.load_more(connection, &|name| read(name, &written), suffix)?;
    if suffix.is_empty() {
        stage.create_built(connection)?;
    }
    Ok(rows)
}

/// Loads `<name><suffix>` of `set` on the numbers [`load_region`] loaded, from the parts of the 시도 `written`. Returns its
/// rows.
fn load_row_set(
    connection: &Connection,
    dir: &Path,
    suffix: &str,
    sido: &str,
    written: &BTreeSet<String>,
    set: &RowSet,
) -> anyhow::Result<u64> {
    let dir_text = sql_dir(dir)?;
    let name = format!("{}{suffix}", set.name);
    let one_number = one_number_a_place(set)?;
    let written_number = set.reads.contains(&"pnu").then_some("pnu");
    let columns = written_number
        .into_iter()
        .chain(set.columns.iter().map(|(_, column)| *column))
        .collect::<Vec<_>>();
    let spooled = parts_of(dir, &dir_text, &name, written);
    if let (true, Some(spooled)) = (one_number, &spooled) {
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {OLDER} AS \
             SELECT pnu FROM {SEVERAL} WHERE pnu IN (SELECT pnu FROM {spooled}) \
             QUALIFY row_number() OVER (PARTITION BY place_id ORDER BY own DESC, pnu DESC) > 1;"
        ))?;
    }
    let body = spooled.as_ref().map_or_else(
        || {
            format!(
                "SELECT CAST(NULL AS VARCHAR) AS place_id, CAST(NULL AS VARCHAR) AS place_unit, * FROM ({})",
                none_of(&dir_text, &name, &columns)
            )
        },
        |spooled| {
            let columns = ["n.place_id", "n.place_unit"]
                .map(str::to_owned)
                .into_iter()
                .chain(columns.iter().map(|column| format!("r.{column}")))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "SELECT {}{columns} FROM {spooled} r JOIN {NUMBERS}{suffix} n ON n.pnu = r.pnu{}",
                if set.distinct { "DISTINCT " } else { "" },
                if one_number {
                    format!(" ANTI JOIN {OLDER} o ON o.pnu = r.pnu")
                } else {
                    String::new()
                }
            )
        },
    );
    connection.execute_batch(&format!("CREATE OR REPLACE TABLE {name} AS {body};"))?;
    let held = count(connection, &name)?;
    // What the door let through, before a table kept a row once or a place's rows under one of its numbers.
    let passed = match &spooled {
        Some(spooled) if set.distinct => count(
            connection,
            &format!("{spooled} SEMI JOIN {NUMBERS}{suffix} USING (pnu)"),
        )?,
        Some(spooled) if one_number => {
            held + count(
                connection,
                &format!("{spooled} SEMI JOIN {OLDER} USING (pnu)"),
            )?
        }
        _ => held,
    };
    connection.execute(
        &format!("INSERT OR REPLACE INTO {PASSED} VALUES (?, ?, ?)"),
        duckdb::params![name, sido, passed],
    )?;
    Ok(held)
}

/// What the door did in a build that loaded every 시도 whole from the spools in `dir`.
///
/// Of each row set, the rows its source wrote and those under a number no standing place has; and the numbers two places
/// have under the codes the registry knows, which name neither. A row it stops is in no document, and nothing else says
/// how many there were.
///
/// # Errors
/// Returns an error when `DuckDB` cannot read a spool.
pub fn account(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    dir: &Path,
) -> anyhow::Result<serde_json::Value> {
    let dir_text = sql_dir(dir)?;
    let mut rows = BTreeMap::new();
    for set in stage.row_sets() {
        let written = if holds_parquet(&dir.join(set.name)) {
            count(connection, &spooled(&dir_text, set.name))?
        } else {
            0
        };
        let passed: u64 = connection.query_row(
            &format!("SELECT coalesce(sum(passed), 0)::UBIGINT FROM {PASSED} WHERE name = ?"),
            [set.name],
            |row| row.get(0),
        )?;
        rows.insert(
            set.name,
            serde_json::json!({"written": written, "unplaced": written.saturating_sub(passed)}),
        );
    }
    let two_places = count(
        connection,
        &format!(
            "(SELECT pnu FROM ({}) GROUP BY pnu HAVING min(place_id) < max(place_id))",
            under_other_codes_sql(&spooled(&dir_text, NUMBERS), OTHER_CODES, ">")
        ),
    )?;
    Ok(serde_json::json!({"rows": rows, "numbers_of_two_places": two_places}))
}

/// How many rows the `FROM` item `rows` has.
fn count(connection: &Connection, rows: &str) -> anyhow::Result<u64> {
    Ok(connection.query_row(
        &format!("SELECT count(*)::UBIGINT FROM {rows}"),
        [],
        |row| row.get(0),
    )?)
}

/// Whether a place takes the rows of `set` under one of its numbers: the one it shows when the source wrote it. A table
/// whose key holds the lot says what the lot is, so where a source still carries a lot under its former number beside
/// the new one, those rows are the older word and not more rows. An SQL that asks which number was written settles it
/// itself: a price of an earlier year, or a move of before the renumbering, stands under the number the lot had then.
fn one_number_a_place(set: &RowSet) -> anyhow::Result<bool> {
    if set.prepared.is_some() || set.reads.contains(&"pnu") {
        return Ok(false);
    }
    Ok(matches!(
        contract(set.source)?.row_versions,
        LakehouseRowVersions::LatestPerKey(latest) if latest.key.contains(&"pnu")
    ))
}

/// A `SELECT` of no row with `columns` of the spool `name`, of the types its rows have or would have; in parentheses,
/// for the limit of a bare one is the whole `UNION`'s it stands in.
fn none_of(dir_text: &str, name: &str, columns: &[&str]) -> String {
    format!(
        "(SELECT {} FROM {} LIMIT 0)",
        columns.join(", "),
        spooled(dir_text, name)
    )
}

/// Leaves `targets(place_id, place_unit)`: the places a partial run rebuilds, found once from the two sides' spools.
///
/// For each spool of `compared` (`<name>` and `<name>_old` under `dir`) and each 시도 either side holds, the numbers of
/// the rows one side has and the other has not, as a multiset (a row twice is another total); a 시도 only one side holds
/// gives every number of it. The two sides of a 시도 are compared by [`crate::row_fold::changed_keys_sql`]; one whose two
/// sides hold the same rows gives none, and the build never loads it. The stage's own rule
/// ([`KindVersionsStage::changed_keys_sql`]) adds its numbers. A place is named when a number it has on either side is,
/// or when its own label or numbers changed (`moved_places`: [`crate::kind_versions_stage::spool_base_door`]). For a kind
/// whose current rows a 시도's load chooses the spools hold every
/// version, so the set may be more than the changed places: one named for nothing builds the document it had and appends
/// nothing. Returns the places named.
///
/// # Errors
/// Returns an error when a spool cannot be listed or `DuckDB` cannot read it.
pub fn targets_from_spools(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    dir: &Path,
    compared: &[String],
) -> anyhow::Result<u64> {
    let dir_text = sql_dir(dir)?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE changed_numbers (pnu VARCHAR); \
         CREATE OR REPLACE TABLE changed_places AS FROM {MOVED};"
    ))?;
    for name in compared {
        ensure!(is_plain(name), "{name:?} is not a plain spool name");
        let (key, into) = if name == OTHER_NUMBERS {
            ("place_id", "changed_places")
        } else {
            ("pnu", "changed_numbers")
        };
        insert_changed_keys(connection, dir, name, key, into)?;
    }
    if let Some(more) = stage.changed_keys_sql() {
        connection
            .execute_batch(&format!(
                "INSERT INTO changed_numbers SELECT DISTINCT pnu FROM ({});",
                fill(&more, &[("dir", &dir_text)])
            ))
            .context("the stage's own rule of changed keys")?;
    }
    let numbers = [NUMBERS, OTHER_NUMBERS]
        .into_iter()
        .flat_map(|name| ["", BASE_SUFFIX].map(|side| format!("{name}{side}")))
        .filter(|name| holds_parquet(&dir.join(name)))
        .map(|name| {
            format!(
                "SELECT pnu, place_id, place_unit FROM {}",
                spooled(&dir_text, &name)
            )
        })
        .collect::<Vec<_>>();
    ensure!(
        !numbers.is_empty(),
        "no numbers were spooled under {}",
        dir.display()
    );
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE targets AS \
         SELECT DISTINCT place_id, place_unit FROM ({}) \
         WHERE pnu IN (SELECT pnu FROM changed_numbers) OR place_id IN (SELECT place_id FROM changed_places); \
         DROP TABLE changed_numbers; DROP TABLE changed_places;",
        numbers.join(" UNION ALL ")
    ))?;
    let count: i64 = connection.query_row("SELECT count(*) FROM targets", [], |row| row.get(0))?;
    Ok(u64::try_from(count)?)
}

/// The registry and the numbers of `places`, for a test: each its place id, the 동 it was born under, and the numbers it
/// has held, its current one first. No 동 changed its code, unless the test says so.
#[cfg(test)]
#[must_use]
pub fn test_places(places: &[(&str, &str, &[&str])]) -> String {
    let standing = places
        .iter()
        .map(|(place, unit, numbers)| {
            format!(
                "('parcel', '{}', '{place}', 'current', '{}', 1)",
                &unit[..2],
                numbers[0]
            )
        })
        .collect::<Vec<_>>();
    let held = places
        .iter()
        .flat_map(|(place, unit, numbers)| {
            numbers
                .iter()
                .map(move |number| format!("('{number}', '{place}', '{unit}', 1)"))
        })
        .collect::<Vec<_>>();
    format!(
        "CREATE OR REPLACE TABLE gold_place_id_registry (unit VARCHAR, scope VARCHAR, place_id VARCHAR, \
           status VARCHAR, current_code VARCHAR, version_seq BIGINT); \
         CREATE OR REPLACE TABLE gold_place_number (pnu VARCHAR, place_id VARCHAR, place_unit VARCHAR, \
           version_seq BIGINT); \
         CREATE TABLE IF NOT EXISTS silver_legal_dong_code_current (code VARCHAR, level VARCHAR, \
           current_code VARCHAR, status VARCHAR, hops BIGINT, last_hop_effective VARCHAR); \
         INSERT INTO gold_place_id_registry VALUES {}; \
         INSERT INTO gold_place_number VALUES {};",
        standing.join(", "),
        held.join(", ")
    )
}

/// The 법정동 codes in force for a test, over the empty table [`test_places`] leaves: each with those its 동 had before,
/// the newest first. A code written twice is of two 동 made into one.
#[cfg(test)]
#[must_use]
pub fn test_codes(codes: &[(&str, &[&str])]) -> String {
    let rows = codes
        .iter()
        .flat_map(|(code, former)| {
            std::iter::once(code)
                .chain(former.iter())
                .enumerate()
                .map(move |(hops, of)| {
                    format!("('{of}', 'dong', '{code}', 'current', {hops}, NULL)")
                })
        })
        .collect::<Vec<_>>();
    format!(
        "DELETE FROM silver_legal_dong_code_current; \
         INSERT INTO silver_legal_dong_code_current VALUES {};",
        rows.join(", ")
    )
}
