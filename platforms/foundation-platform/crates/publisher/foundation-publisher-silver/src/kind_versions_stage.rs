//! What every parcel kind Gold built as a table of appended row versions shares.
//!
//! A kind's stage declares its row sets (its Silver, the columns it keeps) and folds one 시도's rows into `built`. The reading is
//! shared and regional (rules.txt "DuckDB ports are regional, one pass"): [`spool`] reads each input at its pin once, the
//! standing places with their numbers ([`crate::place_door`]) and every row set under the number its source wrote, into local
//! Parquet split by 시도; [`load_region`] then loads the places born in one 시도 with their rows, the build folds them, and the
//! next 시도 replaces them. The nation is never one table. The publisher's one build command (`kind_versions_build`) plans, diffs
//! and appends whatever stage it is handed, so a new lane is a stage, a kind line and a job: no build command of its own
//! ("레인마다 다른 것은 자기 단계와 빌드 명령뿐").

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use anyhow::{bail, ensure, Context};
use duckdb::Connection;
use foundation_shared_kernel::pnu::sidos_range;
use lakehouse_domain::LakehouseRowVersions;

use crate::duckdb_parquet_stage::{in_any_order, with_contract_columns};
pub(crate) use crate::input_source::is_plain;
use crate::input_source::Source;
use crate::place_door;
use crate::silver_changes::AppendedColumns;

pub use crate::kind_versions_parts::{build_in_parts, BUILD_PART, PART_DIGITS};
pub use crate::place_door::{load_region, targets_from_spools};

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "2";

/// The parcel places; those that stand today are every kind's universe.
pub use crate::place_id_join::PLACES_SOURCE;

/// What one [`spool`] left behind: the served parcels, the 시도 they lie in, and each input's read
/// time.
#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub struct Spooled {
    /// The parcels that stand today.
    pub served_parcels: u64,
    /// The 시도 (the two digits of their codes) they were born in.
    pub sidos: BTreeSet<String>,
    /// Milliseconds each input took to read, by table name.
    pub read_millis: BTreeMap<String, u64>,
}

/// One table of a kind's rows: a Silver's current rows, each spooled under the number (`pnu`) its source wrote.
#[derive(Clone, Debug)]
pub struct RowSet {
    /// The table a region load leaves (`<name><suffix>`).
    pub name: &'static str,
    /// The Silver it reads, at its pin, by its contract's current-row rule; with `prepared`, the
    /// table the stage's [`KindVersionsStage::prepare`] left (`<source><suffix>`), read as it is.
    pub source: &'static str,
    /// The Silver's columns the expressions read (as `m.<column>`). A set that names `pnu` among them keeps it.
    pub reads: Vec<&'static str>,
    /// `(expression over the current row m, column)`, in the table's order after its place.
    pub columns: Vec<(String, &'static str)>,
    /// The inputs `source` was made from, when it is a table the stage prepared rather than a Silver at its pin.
    pub prepared: Option<Vec<&'static str>>,
    /// Whether the table keeps a row once (the kind's rows are distinct on their columns).
    pub distinct: bool,
}

impl RowSet {
    /// The inputs its rows come from.
    pub(crate) fn inputs(&self) -> &[&'static str] {
        self.prepared
            .as_deref()
            .unwrap_or_else(|| std::slice::from_ref(&self.source))
    }
}

/// The check of a kind whose documents are exactly its input's places.
///
/// Every place the input holds is built with a non-empty section, and no other is: the auctions
/// serve the Silver current set, so a round the source took off its list leaves by rule and no count
/// of places can tell that from a loss.
pub const INPUT_PLACES_CHECK: &str = "every_input_place_is_built_and_no_other";

/// [`INPUT_PLACES_CHECK`] over the loaded input `inputs` and `built`'s `section`.
#[must_use]
pub fn input_places_check(inputs: &str, section: &str) -> ResultCheck {
    let breaches = |select: &str, missing: &str, extra: &str| {
        format!(
            "SELECT {select} FROM ( \
               SELECT {missing} AS breach FROM (SELECT DISTINCT place_id FROM {inputs}) i \
               WHERE NOT EXISTS (SELECT 1 FROM built b WHERE b.place_id = i.place_id \
                 AND coalesce(b.{section}, '') NOT IN ('[]', '{{}}', 'null', '')) \
               UNION ALL \
               SELECT {extra} AS breach FROM built b \
               WHERE coalesce(b.{section}, '') NOT IN ('[]', '{{}}', 'null', '') \
                 AND NOT EXISTS (SELECT 1 FROM {inputs} i WHERE i.place_id = b.place_id))"
        )
    };
    ResultCheck {
        name: INPUT_PLACES_CHECK,
        sql: breaches("count(*)", "i.place_id", "b.place_id"),
        blocking: true,
        samples_sql: Some(breaches(
            "breach",
            "'not built: ' || i.place_id",
            "'no input: ' || b.place_id",
        )),
    }
}

/// A check of one 시도's result, run before that 시도 is appended.
///
/// `sql` counts the rows that break the rule, over the 시도's `built` (the documents the run built),
/// `appended` (the rows it would append) and `current_rows` (the head's rows it diffed against).
/// A `blocking` check that counts any row refuses the 시도: nothing of it is appended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResultCheck {
    /// The check's name, as the orchestrator records it.
    pub name: &'static str,
    /// One statement returning one count.
    pub sql: String,
    /// Whether a breach refuses the 시도.
    pub blocking: bool,
    /// One statement returning one text column, the breaching keys: the driver records the first
    /// few, so a failure names what to look at without a second query. `None` when the count says
    /// it all.
    pub samples_sql: Option<String>,
}

/// An input a 시도's load reads straight from the lakehouse by the run's key ranges, never spooled.
///
/// Rows too wide to copy to the stage's disk, as the served parcel boundaries'
/// geometries (39,861,511 parcels). The read of a table ordered by PNU skips the files
/// outside the ranges, so each row is read once a run. Its input is one of the stage's whole-table
/// inputs: a partial run finds the changed keys by comparing two spools, and a ranged read has none.
#[derive(Clone, Debug)]
pub struct RangedRead {
    /// The table the load leaves, with a `place_unit` column: the build is shown a part of it at a time, as
    /// it is a row set's.
    pub name: &'static str,
    /// The input it reads.
    pub input: &'static str,
    /// The `SELECT` of its rows: `@table@` is the input at its pin, `@edition@` the served edition and
    /// `@range@` the predicate on `place_unit` the load gives. It may read the 시도's `served` and what the
    /// stage's `spool_more` left on the connection.
    pub query: fn() -> anyhow::Result<String>,
}

/// Loads `stage`'s ranged reads of the places `range` names (a predicate on `place_unit`) from `source`, each
/// as its table; returns their rows.
///
/// # Errors
/// Returns an error when the edition or a name is not plain, an input is not pinned, or `DuckDB`
/// cannot read it.
pub fn load_ranged(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    source: &Source<'_>,
    edition: &str,
    range: &str,
) -> anyhow::Result<u64> {
    ensure!(
        is_plain(edition),
        "the edition {edition:?} is not a plain snapshot id"
    );
    let mut rows = 0;
    for read in stage.ranged_reads() {
        ensure!(
            is_plain(read.name),
            "{:?} is not a plain table name",
            read.name
        );
        let query = fill(
            &(read.query)()?,
            &[
                ("table", &source.of(read.input)?),
                ("edition", edition),
                ("range", range),
            ],
        );
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE TABLE {} AS {query};",
                read.name
            ))
            .with_context(|| format!("reading {} of {} by its ranges", read.name, read.input))?;
        let count: i64 =
            connection.query_row(&format!("SELECT count(*) FROM {}", read.name), [], |row| {
                row.get(0)
            })?;
        rows += u64::try_from(count)?;
    }
    Ok(rows)
}

/// One parcel kind's Gold in `DuckDB`.
pub trait KindVersionsStage: Sync {
    /// The columns worked out only for the rows a commit appends ([`AppendedColumns`]). None by
    /// default.
    fn appended_columns(&self) -> Option<AppendedColumns> {
        None
    }
    /// The table that commits a 시도 at a time whose rows this one's are of, digest for digest: a
    /// 시도 the two built from the same parcels holds the same digests. The run reports whether it
    /// does. None by default.
    fn same_rows_as(&self) -> Option<&'static str> {
        None
    }
    /// The column that holds the document.
    fn section_column(&self) -> &'static str;
    /// Every input, in the order the summary names them.
    fn inputs(&self) -> Vec<&'static str>;
    /// The inputs whose change may move any parcel's document. None by default: a place's changes are found by its rows.
    fn whole_table_inputs(&self) -> Vec<&'static str> {
        Vec::new()
    }
    /// The tables of the kind's rows (each loaded per 시도 by [`load_region`]).
    fn row_sets(&self) -> Vec<RowSet>;
    /// Leaves, before [`Self::prepare`], what several of `sets` (the row sets this read spools) read of one input, read
    /// once into the directory `dir`, which goes when the row sets are spooled. Returns each input's read time.
    /// Nothing by default.
    ///
    /// # Errors
    /// Returns an error when an input cannot be read or `DuckDB` refuses a statement.
    fn read_shared(
        &self,
        _connection: &Connection,
        _source: &Source<'_>,
        _sets: &[&RowSet],
        _suffix: &str,
        _dir: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        Ok(BTreeMap::new())
    }
    /// Leaves what a row set reads beside its Silver, from the inputs at `source`: the tables a
    /// `prepared` row set names (each `<name><suffix>`).
    /// [`spool`] calls it after the places and before the row sets. A prepared table
    /// holds the whole nation, so a stage prepares only what is small, states its size and refuses
    /// a larger one. Returns each input's read time.
    ///
    /// # Errors
    /// Returns an error when an input cannot be read or a prepared table is larger than its bound.
    fn prepare(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        suffix: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        let _ = (connection, source, suffix);
        Ok(BTreeMap::new())
    }
    /// Reads what the kind places by its own rule rather than as a row set (a deal, by its address), once, into
    /// spools under `dir_text` split by 시도 (`<name><suffix>/sido=<시도>`, a `pnu` column each), after the standing
    /// places and the row sets; returns each input's read time by table name. Nothing by default.
    ///
    /// # Errors
    /// Returns an error when an input cannot be read or `DuckDB` refuses a statement.
    fn spool_more(
        &self,
        _connection: &Connection,
        _source: &Source<'_>,
        _edition: &str,
        _suffix: &str,
        _dir_text: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        Ok(BTreeMap::new())
    }
    /// Loads one 시도 of what [`Self::spool_more`] left (`read` gives the reader of a spool's
    /// `sido=<시도>` part, `None` when the 시도 has none); returns its rows. Nothing by default.
    ///
    /// # Errors
    /// Returns an error when `DuckDB` cannot read the spool.
    fn load_more(
        &self,
        _connection: &Connection,
        _read: &dyn Fn(&str) -> Option<String>,
        _suffix: &str,
    ) -> anyhow::Result<u64> {
        Ok(0)
    }
    /// The tables [`Self::load_more`] leaves that carry their part in a `part` column rather than
    /// in a PNU: rows a document reads by another key (a deal by its address
    /// code), and rows a part reads from another part.
    ///
    /// The stage spools such a row once for every part that reads it, with that part in `part` (and
    /// under that part's 시도), so each part's build sees what it reads and nothing else; the build
    /// writes only the documents of the places born in the part ([`BUILD_PART`] names it). A document
    /// built for another part's place would be built twice, which the diff refuses. None by default.
    fn part_tables(&self) -> Vec<&'static str> {
        Vec::new()
    }
    /// The spools whose `pnu` is a number a source wrote, which the door turns into a place: the row sets', by
    /// default.
    fn pnu_spools(&self) -> Vec<&'static str> {
        self.row_sets().iter().map(|set| set.name).collect()
    }
    /// The checks of a 시도's result the kind adds to the ones every table has: its domain's
    /// refusals. None by default.
    fn result_checks(&self) -> Vec<ResultCheck> {
        Vec::new()
    }
    /// The inputs a 시도's load reads by its key ranges instead of a spool ([`load_ranged`]). None by
    /// default.
    fn ranged_reads(&self) -> Vec<RangedRead> {
        Vec::new()
    }
    /// Leaves an empty `built`, the table [`Self::build`] inserts into.
    ///
    /// # Errors
    /// Returns an error when `DuckDB` refuses the statement.
    fn create_built(&self, connection: &Connection) -> anyhow::Result<()>;
    /// PNUs a partial run rebuilds beside the ones [`targets_from_spools`] finds by itself (the rows
    /// of a row set or the served parcels that differ between the two reads): one `SELECT` of a
    /// `pnu` column, repeats allowed. `@dir@` in it is the spool directory; it reads the spools of
    /// both sides (`<name>` and `<name>_old`) nationally and the tables [`Self::prepare`] left for
    /// both. A stage that gives one has its whole base side read again ([`spool_base`]). `None` by
    /// default.
    fn changed_keys_sql(&self) -> Option<String> {
        None
    }
    /// Builds the documents of every PNU (`all`) or of `targets` into `built`.
    ///
    /// # Errors
    /// Returns an error when the stamps are not plain ids or `DuckDB` refuses the statement.
    fn build(
        &self,
        connection: &Connection,
        all: bool,
        source_snapshot_id: &str,
        published_at_utc: &str,
    ) -> anyhow::Result<()>;
}

/// `template` with each `@name@` in it replaced by its value.
pub(crate) fn fill(template: &str, values: &[(&str, &str)]) -> String {
    values
        .iter()
        .fold(template.to_owned(), |text, (name, value)| {
            text.replace(&format!("@{name}@"), value)
        })
}

pub(crate) fn elapsed(at: Instant) -> u64 {
    u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// A spool directory as `DuckDB` SQL text.
pub(crate) fn sql_dir(dir: &Path) -> anyhow::Result<String> {
    let text = dir
        .to_str()
        .context("the spool directory must be UTF-8")?
        .replace('\\', "/");
    ensure!(
        !text.contains('\''),
        "the spool directory must not contain a quote"
    );
    Ok(text)
}

/// Writes `query` (which has a `pnu` column) as the spool `name` under `dir_text`.
///
/// One directory per 시도 of its PNU: what a stage's
/// [`KindVersionsStage::spool_more`] reads by its own rule. A row without a PNU is written under no
/// 시도 (`DuckDB` 2.0 names its directory `sido=__HIVE_DEFAULT_PARTITION__`): no region load reads
/// it, and a stage that counts or refuses such rows reads them back by `pnu IS NULL`.
///
/// # Errors
/// Returns an error when `name` is not plain or `DuckDB` refuses the statement.
pub fn spool_by_sido(
    connection: &Connection,
    query: &str,
    dir_text: &str,
    name: &str,
) -> anyhow::Result<()> {
    spool_anew(connection, query, "pnu", dir_text, name)
}

/// [`spool_by_sido`] of a query whose `column` begins with the 시도: the one split of every spool.
///
/// Its files are named by `file`, so a second read adds its rows to a spool under a name of its own. A query of no row
/// leaves a file without one in a part of no 시도 (`none`): whoever reads a spool finds a file, of the types its rows
/// would have (over text, a rule that reads one as a number is refused).
pub(crate) fn spool_by(
    connection: &Connection,
    query: &str,
    column: &str,
    dir_text: &str,
    name: &str,
    file: &str,
) -> anyhow::Result<()> {
    ensure!(is_plain(name), "{name:?} is not a plain spool name");
    connection
        .execute_batch(&format!(
            "COPY (SELECT *, substr({column}, 1, 2) AS sido FROM ({query})) TO '{dir_text}/{name}' \
             (FORMAT parquet, COMPRESSION zstd, PARTITION_BY (sido), OVERWRITE_OR_IGNORE, \
              FILENAME_PATTERN '{file}_{{i}}');"
        ))
        .with_context(|| format!("spooling {name} by the 시도 of its {column}"))?;
    let spool = Path::new(dir_text).join(name);
    if !holds_parquet(&spool) {
        std::fs::create_dir_all(spool.join("none"))?;
        connection.execute_batch(&format!(
            "COPY (FROM ({query}) LIMIT 0) TO '{dir_text}/{name}/none/none.parquet' (FORMAT parquet);"
        ))?;
    }
    Ok(())
}

/// [`spool_by`] of a spool one query writes whole: what an earlier read left under its name goes first.
///
/// The kinds of a run read into one directory, and a file another left there would be read as more of its rows.
pub(crate) fn spool_anew(
    connection: &Connection,
    query: &str,
    column: &str,
    dir_text: &str,
    name: &str,
) -> anyhow::Result<()> {
    ensure!(is_plain(name), "{name:?} is not a plain spool name");
    let spool = Path::new(dir_text).join(name);
    if spool.is_dir() {
        std::fs::remove_dir_all(&spool)
            .with_context(|| format!("cannot empty {}", spool.display()))?;
    }
    spool_by(connection, query, column, dir_text, name, "data")
}

/// The 시도 the numbers of `rows` (a table or a `read_parquet`, with a `pnu`) begin with: the parts of a spool that
/// hold them.
///
/// # Errors
/// Returns an error when `DuckDB` cannot read `rows`.
pub(crate) fn sidos_of(connection: &Connection, rows: &str) -> anyhow::Result<BTreeSet<String>> {
    Ok(connection
        .prepare(&format!(
            "SELECT DISTINCT substr(pnu, 1, 2) FROM {rows} ORDER BY 1"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<_, _>>()?)
}

/// The key range on the text `column` of the 시도 the numbers of `rows` begin with ([`sidos_of`]): literals a scan skips
/// files by. `FALSE` of no number.
///
/// # Errors
/// Returns an error when `DuckDB` cannot read `rows` or a number begins with no 시도.
pub(crate) fn range_of(
    connection: &Connection,
    column: &str,
    rows: &str,
) -> anyhow::Result<String> {
    let sidos: Vec<_> = sidos_of(connection, rows)?.into_iter().collect();
    if sidos.is_empty() {
        return Ok("FALSE".to_owned());
    }
    sidos_range(column, &sidos).with_context(|| format!("{sidos:?} are no 시도"))
}

/// One side of a read: the new pins' (no suffix) or the base's ([`BASE_SUFFIX`]).
struct Side<'a> {
    suffix: &'a str,
    dir: &'a Path,
    /// The suffix of the standing places it is read beside: the new side's when the places did not move.
    places: &'a str,
    /// The predicate on `m.pnu` of the rows it takes: those written under a number the places read for may have had.
    numbers: String,
}

impl<'a> Side<'a> {
    fn of(
        connection: &Connection,
        dir: &'a Path,
        suffix: &'a str,
        places: &'a str,
        born: Option<&BTreeSet<String>>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            suffix,
            dir,
            places,
            numbers: place_door::written_range(connection, dir, places, born)?,
        })
    }
}

/// Reads every input of `stage` at `source` once, for the served `edition`, into `dir`.
///
/// It writes the standing places and their numbers by the 시도 each place was born in (`served<suffix>`,
/// `numbers<suffix>`; [`spool_door`]) and each row set by the 시도 of the number its source wrote
/// (`<name><suffix>/sido=<시도>`; [`spool_rows`]). A run of several kinds reads the door once and the rows of each beside
/// it. `suffix` (`_old`) reads the base's pins beside the new ones for a partial run.
///
/// Of the row sets it takes the rows of the places born in `born` alone when that names some: of a table in the order of
/// its numbers it reads their files and no other. The places and their numbers are read whole either way: they say which
/// numbers those are ([`place_door::written_range`]).
///
/// The read is national, so it runs in any order (`duckdb_parquet_stage::in_any_order`): what it
/// leaves are spools split by 시도 and tables a 시도's load reads again, and every statement that
/// needs an order says `ORDER BY`. A national `CREATE TABLE … AS` that kept the order held its early
/// batches in memory (W143).
///
/// # Errors
/// Returns an error when the edition or suffix is not plain, an input cannot be read or ties where
/// its contract forbids it, or no parcel stands today.
pub fn spool(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    source: &Source<'_>,
    edition: &str,
    born: Option<&BTreeSet<String>>,
    suffix: &str,
    dir: &Path,
) -> anyhow::Result<Spooled> {
    let mut read = spool_door(connection, source, suffix, dir)?;
    read.read_millis.extend(spool_rows(
        stage, connection, source, edition, born, suffix, dir,
    )?);
    Ok(read)
}

/// Reads the door alone: the standing places at `source` and their numbers, which every kind reads its rows beside.
///
/// # Errors
/// Returns an error when the suffix is not plain, a table cannot be read or no parcel stands today.
pub fn spool_door(
    connection: &Connection,
    source: &Source<'_>,
    suffix: &str,
    dir: &Path,
) -> anyhow::Result<Spooled> {
    ensure!(
        suffix.is_empty()
            || suffix
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
        "the suffix {suffix:?} is not a plain name"
    );
    let dir_text = sql_dir(dir)?;
    in_any_order(connection, || {
        let read_millis = place_door::spool_places(connection, source, suffix, &dir_text)?;
        let served: i64 = connection.query_row(
            &format!("SELECT count(*) FROM read_parquet('{dir_text}/served{suffix}/*/*.parquet')"),
            [],
            |row| row.get(0),
        )?;
        ensure!(
            served > 0,
            "{PLACES_SOURCE} holds no parcel that stands today"
        );
        place_door::leave_door(connection, suffix, &dir_text)?;
        Ok(Spooled {
            served_parcels: u64::try_from(served)?,
            sidos: spool_sidos(dir, &format!("served{suffix}"))?,
            read_millis,
        })
    })
}

/// Reads the rows of `stage` at `source` beside the door [`spool_door`] left under `suffix`; returns each input's read
/// time.
///
/// # Errors
/// As [`spool`].
pub fn spool_rows(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    source: &Source<'_>,
    edition: &str,
    born: Option<&BTreeSet<String>>,
    suffix: &str,
    dir: &Path,
) -> anyhow::Result<BTreeMap<String, u64>> {
    let side = Side::of(connection, dir, suffix, suffix, born)?;
    Ok(spool_side(stage, connection, source, edition, None, &side)?.read_millis)
}

/// Reads the rows of `stage` on `side`: every row set's and what the stage spools by its own rule, or with `moved` those
/// of the row sets one of these inputs is of alone, the others' being the new side's. Returns what it read.
fn spool_side(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    source: &Source<'_>,
    edition: &str,
    moved: Option<&BTreeSet<String>>,
    side: &Side<'_>,
) -> anyhow::Result<BaseSpool> {
    ensure!(
        is_plain(edition),
        "the edition {edition:?} is not a plain snapshot id"
    );
    let dir_text = sql_dir(side.dir)?;
    let sets = stage.row_sets();
    let read: Vec<_> = sets
        .iter()
        .filter(|set| {
            moved.is_none_or(|moved| set.inputs().iter().any(|input| moved.contains(*input)))
        })
        .collect();
    let is_read = |name: &str| moved.is_none() || read.iter().any(|set| set.name == name);
    in_any_order(connection, || {
        let prepares = moved.is_none() || read.iter().any(|set| set.prepared.is_some());
        let mut read_millis = spool_row_sets(stage, connection, source, &read, prepares, side)?;
        if moved.is_none() {
            read_millis.extend(stage.spool_more(
                connection,
                source,
                edition,
                side.suffix,
                &dir_text,
            )?);
        }
        let rows: Vec<_> = stage
            .pnu_spools()
            .into_iter()
            .map(|name| format!("{name}{}", if is_read(name) { side.suffix } else { "" }))
            .collect();
        place_door::keep_other_numbers(connection, side.dir, &rows, side.places, side.suffix)?;
        Ok(BaseSpool {
            compared: every_spool(stage)
                .into_iter()
                .filter(|name| is_read(name))
                .collect(),
            sidos: BTreeSet::new(),
            read_millis,
        })
    })
}

/// Spools `sets`, after what they read beside their Silver when it `prepares` that; returns each input's read time.
fn spool_row_sets(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    source: &Source<'_>,
    sets: &[&RowSet],
    prepares: bool,
    side: &Side<'_>,
) -> anyhow::Result<BTreeMap<String, u64>> {
    let suffix = side.suffix;
    let shared = side.dir.join(format!("shared{suffix}"));
    std::fs::create_dir_all(&shared)?;
    let mut read_millis = BTreeMap::new();
    if prepares {
        read_millis.extend(stage.read_shared(
            connection,
            source,
            sets,
            suffix,
            &sql_dir(&shared)?,
        )?);
        read_millis.extend(stage.prepare(connection, source, suffix)?);
    }
    for set in sets {
        let at = Instant::now();
        spool_row_set(connection, source, set, side)?;
        // Two sets may read one table.
        *read_millis.entry(set.source.to_owned()).or_default() += elapsed(at);
    }
    std::fs::remove_dir_all(&shared)?;
    Ok(read_millis)
}

/// What [`spool_base`] read of the base commit's pins: the spools a partial run compares.
#[derive(Clone, Debug, Default)]
pub struct BaseSpool {
    /// The spools read at both pins (`<name>` and `<name>_old`): the only ones that can differ.
    pub compared: Vec<String>,
    /// The 시도 the base's parcels lie in, when they were read again.
    pub sidos: BTreeSet<String>,
    /// Milliseconds each input took to read, by table name.
    pub read_millis: BTreeMap<String, u64>,
}

/// The suffix of the base commit's side of a partial run.
pub const BASE_SUFFIX: &str = "_old";

/// Reads the base commit's side of a partial run into `dir`, after [`spool`] read the new side: its door
/// ([`spool_base_door`]) and its rows ([`spool_base_rows`]), of each only what can differ.
///
/// On 2026-11-24 the 총괄표제부 lane's first partial run read all three inputs twice, the 39,861,511
/// served parcels among them, and loaded both sides of each of 17 시도 to find 2,155 changed keys
/// in 323 seconds, longer than its whole first build; only its Silver had moved.
///
/// # Errors
/// As [`spool`].
pub fn spool_base(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    source: &Source<'_>,
    edition: &str,
    born: Option<&BTreeSet<String>>,
    dir: &Path,
    moved: &BTreeSet<String>,
) -> anyhow::Result<BaseSpool> {
    let door = spool_base_door(connection, source, dir, moved)?;
    let mut base = spool_base_rows(stage, connection, source, edition, born, dir, moved)?;
    base.sidos = door.sidos;
    base.read_millis.extend(door.read_millis);
    Ok(base)
}

/// Leaves the base commit's door beside the new side's: read at `source` when `moved` names one of its tables or nothing,
/// else the new side's own.
///
/// With it stands `moved_places`, the places whose shown number or numbers the two hold differently, found once for every
/// kind of a run ([`targets_from_spools`] names them).
///
/// # Errors
/// As [`spool_door`].
pub fn spool_base_door(
    connection: &Connection,
    source: &Source<'_>,
    dir: &Path,
    moved: &BTreeSet<String>,
) -> anyhow::Result<Spooled> {
    let read = if place_door::has_moved(moved) {
        spool_door(connection, source, BASE_SUFFIX, dir)?
    } else {
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP VIEW {door}{BASE_SUFFIX} AS FROM {door};",
            door = place_door::DOOR
        ))?;
        Spooled::default()
    };
    place_door::leave_moved_places(connection, dir, place_door::has_moved(moved))?;
    Ok(read)
}

/// Reads the rows of the base commit's side of a partial run, beside the door [`spool_base_door`] left.
///
/// Only the row sets one of whose inputs is in `moved` are read at `source` (the base's pins, as `<name>_old`): another
/// holds the same rows, and a place they pass to since the door moved is among `moved_places`. A stage that finds changed
/// keys by its own rule or spools what is no row set has its whole side read, as one does when `moved` names nothing, or
/// an input no row set is of.
///
/// # Errors
/// As [`spool`].
pub fn spool_base_rows(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    source: &Source<'_>,
    edition: &str,
    born: Option<&BTreeSet<String>>,
    dir: &Path,
    moved: &BTreeSet<String>,
) -> anyhow::Result<BaseSpool> {
    let sets = stage.row_sets();
    let narrow = !moved.is_empty()
        && stage.changed_keys_sql().is_none()
        && stage
            .pnu_spools()
            .iter()
            .all(|name| sets.iter().any(|set| set.name == *name))
        && moved.iter().all(|input| {
            place_door::is_of_door(input)
                || sets
                    .iter()
                    .any(|set| set.inputs().contains(&input.as_str()))
        });
    let door = place_door::has_moved(moved);
    let places = if door { BASE_SUFFIX } else { "" };
    let side = Side::of(connection, dir, BASE_SUFFIX, places, born)?;
    let mut base = spool_side(
        stage,
        connection,
        source,
        edition,
        narrow.then_some(moved),
        &side,
    )?;
    if door {
        base.compared.push(place_door::OTHER_NUMBERS.to_owned());
    }
    Ok(base)
}

/// Takes away what the reads and the loads of `stage` left in `dir` and on the connection, all but the door: the next kind
/// of a run has the room.
///
/// # Errors
/// Returns an error when a spool or a table cannot be removed.
pub fn forget(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    dir: &Path,
) -> anyhow::Result<()> {
    for name in every_spool(stage) {
        for side in ["", BASE_SUFFIX] {
            let spool = dir.join(format!("{name}{side}"));
            if spool.is_dir() {
                std::fs::remove_dir_all(&spool)
                    .with_context(|| format!("cannot remove {}", spool.display()))?;
            }
            connection.execute_batch(&format!("DROP TABLE IF EXISTS {name}{side};"))?;
        }
    }
    Ok(connection.execute_batch("DROP TABLE IF EXISTS built; DROP TABLE IF EXISTS targets;")?)
}

/// Every spool a read of the rows of `stage` may write: the row sets and the stage's own.
fn every_spool(stage: &dyn KindVersionsStage) -> Vec<String> {
    let mut names: Vec<_> = stage
        .row_sets()
        .iter()
        .map(|set| set.name)
        .chain(stage.pnu_spools())
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The 시도 (`sido=<시도>` directories) a spool `name` holds under `dir`.
pub(crate) fn spool_sidos(dir: &Path, name: &str) -> anyhow::Result<BTreeSet<String>> {
    let path = dir.join(name);
    let mut sidos = BTreeSet::new();
    if !path.is_dir() {
        // A spool nothing was read into has no directory.
        return Ok(sidos);
    }
    for entry in
        std::fs::read_dir(&path).with_context(|| format!("cannot list {}", path.display()))?
    {
        let file_name = entry?.file_name();
        let sido = file_name
            .to_str()
            .and_then(|text| text.strip_prefix("sido="));
        if let Some(sido) = sido {
            if sido.len() == 2 && sido.bytes().all(|byte| byte.is_ascii_digit()) {
                sidos.insert(sido.to_owned());
            }
        }
    }
    Ok(sidos)
}

/// Adds to `into` each `key` whose rows the two sides of the spool `name` hold differently, 시도 by 시도.
pub(crate) fn insert_changed_keys(
    connection: &Connection,
    dir: &Path,
    name: &str,
    key: &str,
    into: &str,
) -> anyhow::Result<()> {
    let dir_text = sql_dir(dir)?;
    let base_name = format!("{name}{BASE_SUFFIX}");
    let (new, base) = (spool_sidos(dir, name)?, spool_sidos(dir, &base_name)?);
    let read = |side: &str, sido: &str| {
        format!(
            "read_parquet('{dir_text}/{side}/sido={sido}/*.parquet', hive_partitioning = false)"
        )
    };
    for sido in new.union(&base) {
        let changed = match (new.contains(sido), base.contains(sido)) {
            (true, true) => crate::row_fold::changed_keys_sql(
                &[key],
                &read(name, sido),
                &read(&base_name, sido),
            ),
            (true, false) => format!("SELECT {key} FROM {}", read(name, sido)),
            _ => format!("SELECT {key} FROM {}", read(&base_name, sido)),
        };
        connection
            .execute_batch(&format!(
                "INSERT INTO {into} SELECT DISTINCT {key} FROM ({changed});"
            ))
            .with_context(|| format!("comparing the two reads of {name} in 시도 {sido}"))?;
    }
    Ok(())
}

pub(crate) fn contract(
    table: &str,
) -> anyhow::Result<&'static lakehouse_domain::LakehouseTableContract> {
    lakehouse_domain::industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// The current rows of `table` at `source` as SQL text, by its contract's one rendering, projecting
/// `columns`: what a stage's [`KindVersionsStage::prepare`] reads. `filter` keeps rows before the
/// rule ranks them, so it must keep or drop a key's rows together (it reads the key's columns only).
/// A table whose key must not tie is refused: only a row set's spool checks ties.
///
/// # Errors
/// Returns an error when `table` has no newest-per-key contract, forbids ties, or is not pinned.
pub(crate) fn current_rows_query(
    connection: &Connection,
    source: &Source<'_>,
    table: &str,
    columns: &[&str],
    filter: &str,
) -> anyhow::Result<String> {
    let contract = contract(table)?;
    ensure!(
        contract.current_row_predicate.is_none(),
        "{table} selects its current rows by a predicate too; this reader applies only the newest-per-key rule"
    );
    let latest = contract
        .current_row_latest()
        .with_context(|| format!("{table} keeps no versions per key"))?;
    if latest.keep_ties {
        return source.current_rows_sql(connection, contract, columns, filter);
    }
    let read = with_contract_columns(connection, contract, &source.current(table)?)?;
    Ok(latest.untied_rows_sql(&read, columns, filter))
}

/// The key columns a row set's spool carries for the tie check (`<column>` as `tie_<n>`).
const TIE_PREFIX: &str = "tie_";

/// How a row set's Silver names its current rows (its contract's rule: the newest row per key, or
/// the newest edition per group), and the columns that ride along so the spool can be checked for
/// a tie SQL keeps.
struct CurrentRule {
    /// Columns that ride along for the check.
    carried: Vec<&'static str>,
    /// How many of `carried` (the first ones) name a group a duplicate is counted in: the key of a
    /// newest-per-key table (each key once), the group of an editions table (each group's
    /// newest edition once).
    group: usize,
    /// Whether the check counts distinct `carried` tuples against distinct groups (editions) or
    /// rows against distinct keys (newest per key).
    editions: bool,
}

impl CurrentRule {
    fn of(contract: &lakehouse_domain::LakehouseTableContract) -> anyhow::Result<Self> {
        let table = contract.table_name;
        match contract.row_versions {
            LakehouseRowVersions::LatestPerKey(latest) => {
                ensure!(
                    contract.current_row_predicate.is_none(),
                    "{table} selects its current rows by a predicate too; this reader applies only \
                     the newest-per-key rule"
                );
                let carried = if latest.keep_ties {
                    Vec::new()
                } else {
                    latest.key.to_vec()
                };
                Ok(Self {
                    group: carried.len(),
                    carried,
                    editions: false,
                })
            }
            LakehouseRowVersions::Editions {
                edition_column,
                per,
                ..
            } => {
                ensure!(
                    contract.newest_edition_sql("t", &["pnu"], "TRUE").is_some(),
                    "{table} is read one pinned edition at a time, not by its newest edition"
                );
                Ok(Self {
                    carried: per.iter().copied().chain([edition_column]).collect(),
                    group: per.len(),
                    editions: true,
                })
            }
            _ => bail!("{table} keeps neither versions per key nor editions read newest first"),
        }
    }

    /// Whether each row says whose place it is.
    fn by_place(&self) -> bool {
        !self.editions && self.carried == ["place_id"]
    }

    /// The current rows of `contract`'s table at `source`, projecting `columns`.
    fn query(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        contract: &lakehouse_domain::LakehouseTableContract,
        columns: &[&str],
    ) -> anyhow::Result<String> {
        if !self.editions {
            return source.current_rows_sql(connection, contract, columns, "TRUE");
        }
        let table = contract.table_name;
        // A column the table gained after the pinned snapshot reads as NULL there.
        let read = with_contract_columns(connection, contract, &source.current(table.as_str())?)?;
        contract
            .newest_edition_sql(&read, columns, "TRUE")
            .with_context(|| format!("{table} has no newest edition"))
    }

    /// `(found, allowed)`: kept rows and their distinct keys, or kept editions and their groups.
    fn check_sql(&self, glob: &str) -> String {
        let tuple = |count: usize| {
            (0..count)
                .map(|index| format!("{TIE_PREFIX}{index}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let all = tuple(self.carried.len());
        if self.editions {
            let groups = if self.group == 0 {
                "CAST(count(*) > 0 AS BIGINT)".to_owned()
            } else {
                format!("count(DISTINCT ({}))", tuple(self.group))
            };
            format!(
                "SELECT (SELECT count(*) FROM (SELECT DISTINCT {all} FROM read_parquet({glob}))), \
                 (SELECT {groups} FROM read_parquet({glob}))"
            )
        } else {
            format!("SELECT count(*), count(DISTINCT ({all})) FROM read_parquet({glob})")
        }
    }
}

/// Whether a spool directory holds a Parquet file in one of its partitions.
pub(crate) fn holds_parquet(spool: &Path) -> bool {
    std::fs::read_dir(spool)
        .into_iter()
        .flatten()
        .flatten()
        .any(|part| {
            std::fs::read_dir(part.path())
                .into_iter()
                .flatten()
                .flatten()
                .any(|file| file.path().extension().is_some_and(|ext| ext == "parquet"))
        })
}

fn spool_row_set(
    connection: &Connection,
    source: &Source<'_>,
    set: &RowSet,
    side: &Side<'_>,
) -> anyhow::Result<()> {
    let (suffix, dir_text) = (side.suffix, sql_dir(side.dir)?);
    let mut projected: Vec<&str> = vec!["pnu"];
    projected.extend(set.reads.iter().copied().filter(|name| *name != "pnu"));
    // A prepared table is already the rows: the stage read its inputs by their current-row rule.
    let (rows, rule, pinned): (String, Option<CurrentRule>, String) = if set.prepared.is_some() {
        ensure!(
            set.source
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
            "the prepared table {} is not a plain name",
            set.source
        );
        let table = format!("{}{suffix}", set.source);
        (format!("SELECT * FROM {table}"), None, table)
    } else {
        let contract = contract(set.source)?;
        // The contract's one current-row rule. SQL keeps a tie, so the
        // columns that tell one ride along and the spool is checked: a key read twice, or two
        // editions of one group chosen.
        let rule = CurrentRule::of(contract)?;
        let pinned = source.current(set.source)?;
        for column in &rule.carried {
            if !projected.contains(column) {
                projected.push(column);
            }
        }
        (
            rule.query(connection, source, contract, &projected)?,
            Some(rule),
            pinned,
        )
    };
    let ties: &[&str] = match &rule {
        Some(rule) => &rule.carried,
        None => &[],
    };
    let kept = set
        .columns
        .iter()
        .map(|(expression, column)| format!("{expression} AS {column}"))
        .chain(
            ties.iter()
                .enumerate()
                .map(|(index, key)| format!("m.{key} AS {TIE_PREFIX}{index}")),
        )
        .collect::<Vec<_>>()
        .join(", ");
    let name = format!("{}{suffix}", set.name);
    // Of a table by place the number is the one the place shows now: the one beside the row is of when the row was built,
    // and may be another place's since.
    let (number, places) = if rule.as_ref().is_some_and(CurrentRule::by_place) {
        let served = format!("{}{}", place_door::SERVED, side.places);
        let served = place_door::spooled(&dir_text, &served);
        ("s.pnu", format!(" JOIN {served} s USING (place_id)"))
    } else {
        ("m.pnu", String::new())
    };
    // The number its source wrote: the door is where it becomes the place. The rows a rule of the table's or a step
    // chose are chosen before one is left out by its number.
    spool_by_sido(
        connection,
        &format!(
            "SELECT {number}, {kept} FROM ({rows}) m{places} WHERE m.pnu IS NOT NULL AND {}",
            side.numbers
        ),
        &dir_text,
        &name,
    )?;
    if let Some(rule) = rule.as_ref().filter(|rule| !rule.carried.is_empty()) {
        let glob = format!("'{dir_text}/{name}/*/*.parquet'");
        let (found, allowed): (i64, i64) =
            connection.query_row(&rule.check_sql(&glob), [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
        ensure!(
            found == allowed,
            "{} ({pinned}) holds {} current rows or editions tied on their version order",
            set.source,
            found - allowed
        );
    }
    Ok(())
}

/// The tables the publisher's commit (`gold_versions_commit`) creates on the stage's connection.
///
/// A stage must not leave a table of these names: a `TEMP` one would shadow the commit's own (`DuckDB`
/// reads `temp` before `main`), as the first lane-1 shadow build met (2026-11-22: the 총괄표제부
/// Silver rows read as the head's current rows).
pub const COMMIT_TABLES: [&str; 2] = ["current_rows", "appended"];

/// Errors when `connection` holds a `TEMP` table [`COMMIT_TABLES`] names.
///
/// Only a `TEMP` one shadows the commit's. The commit's own tables of the previous 시도 stay in
/// `main` and the next diff replaces them; refusing those stopped every build at its second 시도.
///
/// # Errors
/// Returns an error naming the table, or when `DuckDB` cannot list its tables.
pub fn ensure_no_commit_tables(connection: &Connection) -> anyhow::Result<()> {
    let names = COMMIT_TABLES.map(|name| format!("'{name}'")).join(", ");
    let held: Option<String> = connection.query_row(
        &format!(
            "SELECT string_agg(schema_name || '.' || table_name, ', ') FROM duckdb_tables() \
             WHERE temporary AND table_name IN ({names})"
        ),
        [],
        |row| row.get(0),
    )?;
    ensure!(
        held.is_none(),
        "the stage left {} on the connection, a name the commit creates",
        held.unwrap_or_default()
    );
    Ok(())
}

#[cfg(test)]
mod test_reads;
#[cfg(test)]
pub(crate) use test_reads::{account_for_test, changed_for_test, partial_for_test, read_for_test};

#[cfg(test)]
mod commit_table_tests;

/// The check of a kind held to its input's places, on synthetic rows.
#[cfg(test)]
mod input_places_tests;

#[cfg(test)]
mod rule_tests;
