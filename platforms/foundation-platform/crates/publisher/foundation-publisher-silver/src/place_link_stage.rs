//! Placing the rows of every source the method list names, in the three steps of root ADR-0646.
//!
//! The sources are the method list's `place_sources` (`parcel-lineage.contract.json`): each names
//! its Silver table, the column of its own code, its step-1 recipe, the column of its own date and
//! the panel its documents join. Its row key is its table contract's key (§2.1: the key columns
//! joined in their declared order), named nowhere else. One engine places them all, one source at a
//! time; no source has code of its own.
//!
//! 1. **The source's PNU** (§1): the source's own code made a PNU by its recipe (a `pnu` line of the
//!    method list), as it is. No crosswalk rewrites it toward the served edition: that is the
//!    bridge's work alone (§1.6). A code that makes no PNU states why (the building register's hub
//!    key: `block_lot`, `no_legal_dong`, `no_lot`, `unparsed`).
//! 2. **(PNU, date) → place id** (§2): the bridge read as of the row's date (§0: its own date column,
//!    else the day its Bronze was extracted). The period that covers the date gives the id;
//!    with none, the code's one id; a redirected id is followed to its end. The method is the
//!    line's: a code change's line, dated from the day the change took effect, names
//!    `code_change_official`; a period the registry gave names none, the source's PNU. Every row leaves one line of
//!    `gold.place_link`: an id and the method that placed it, or the reason none did.
//! 3. **Joins on place id only** (§3): the panel reads the links and the source's documents through
//!    relations that hold no PNU column ([`ensure_no_pnu_column`]), so a join on a PNU does not bind.
//!
//! The methods are the place and pnu lines of the one method list (§2.3), named here and never
//! restated.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use duckdb::Connection;

use crate::parcel_lineage_stage::PLACE_STAGE;
use crate::parcel_nearby_stage::{current_rows, Source};
pub use crate::place_id_join::BRIDGE_SOURCE;

/// The place-id registry: where a redirected id leads.
pub const REGISTRY_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::GOLD_PLACE_ID_REGISTRY.table_name;
/// The method of a PNU the bridge holds a period of.
pub const SOURCE_PNU_METHOD: &str = "source_pnu";
/// The method of a bridge period a steward's decision carried.
///
/// It is the lineage row's `evidence_kind` (root ADR-0115 §9). A person's decision is no official
/// record: its line is `inferred`, shown as such, and with no line its periods place nothing (the
/// run is refused, root ADR-0646 §4).
pub const STEWARD_METHOD: &str = "steward";
/// The method of a bridge line a code pair carried (the official code change table's): the line
/// names it (`gold.place_id_bridge` `method`, root ADR-0646 §2.2, PR 3).
pub use crate::place_id_release_stage::CODE_CHANGE_METHOD as CODE_PAIR_METHOD;
/// The version of this stage's rules, before each method's.
pub const RULES_VERSION: &str = "place-link.v1";

const METHODS_CONTRACT: &str =
    include_str!("../../../../infra/lakehouse/contracts/parcel-lineage.contract.json");

/// A method line this stage places with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlaceMethod {
    /// The method's name.
    pub name: String,
    /// `official` or `inferred`.
    pub kind: String,
    /// The method's version.
    pub version: u32,
}

/// The methods this stage places with, in the order it tries them, from the contract.
///
/// # Errors
/// As [`parse_place_methods`].
pub fn place_methods() -> anyhow::Result<Vec<PlaceMethod>> {
    parse_place_methods(
        &serde_json::from_str(METHODS_CONTRACT)
            .context("parcel-lineage.contract.json is not JSON")?,
    )
}

/// [`SOURCE_PNU_METHOD`], then every lineage method, then [`STEWARD_METHOD`] when the list holds
/// it, as `contract`'s `link_methods` states them.
///
/// A bridge period names the method of the link that carried its id (root ADR-0646 §4), the code
/// pair line [`CODE_PAIR_METHOD`].
///
/// # Errors
/// [`SOURCE_PNU_METHOD`] is missing, not a place line, not official or of no positive version;
/// [`STEWARD_METHOD`] is not an inferred place line of a positive version; the lineage methods are
/// refused ([`crate::parcel_lineage_stage::parse_link_methods`]) or do not hold
/// [`CODE_PAIR_METHOD`].
pub fn parse_place_methods(contract: &serde_json::Value) -> anyhow::Result<Vec<PlaceMethod>> {
    let listed = contract["link_methods"]
        .as_array()
        .context("link_methods is not a list")?;
    let entry = listed
        .iter()
        .find(|entry| entry["method"].as_str() == Some(SOURCE_PNU_METHOD))
        .with_context(|| format!("the method list has no {SOURCE_PNU_METHOD} line"))?;
    ensure!(
        entry["stage"].as_str() == Some(PLACE_STAGE),
        "{SOURCE_PNU_METHOD} is not a {PLACE_STAGE} line"
    );
    ensure!(
        entry["kind"].as_str() == Some("official"),
        "{SOURCE_PNU_METHOD} reads an official record but is declared {}",
        entry["kind"]
    );
    let version = entry["version"]
        .as_u64()
        .filter(|version| *version > 0)
        .and_then(|version| u32::try_from(version).ok())
        .with_context(|| format!("{SOURCE_PNU_METHOD} has no positive version"))?;
    let mut methods = vec![PlaceMethod {
        name: SOURCE_PNU_METHOD.to_owned(),
        kind: "official".to_owned(),
        version,
    }];
    methods.extend(
        crate::parcel_lineage_stage::parse_link_methods(contract)?
            .into_iter()
            .map(|method| PlaceMethod {
                name: method.name,
                kind: method.kind.as_str().to_owned(),
                version: method.version,
            }),
    );
    ensure!(
        methods.iter().any(|method| method.name == CODE_PAIR_METHOD),
        "the method list has no {CODE_PAIR_METHOD} line"
    );
    if let Some(entry) = listed
        .iter()
        .find(|entry| entry["method"].as_str() == Some(STEWARD_METHOD))
    {
        ensure!(
            entry["stage"].as_str() == Some(PLACE_STAGE)
                && entry["kind"].as_str() == Some("inferred"),
            "{STEWARD_METHOD} is a person's decision: an inferred {PLACE_STAGE} line, not {entry}"
        );
        methods.push(PlaceMethod {
            name: STEWARD_METHOD.to_owned(),
            kind: "inferred".to_owned(),
            version: entry["version"]
                .as_u64()
                .filter(|version| *version > 0)
                .and_then(|version| u32::try_from(version).ok())
                .with_context(|| format!("{STEWARD_METHOD} has no positive version"))?,
        });
    }
    Ok(methods)
}

/// [`RULES_VERSION`], `+`, each method's name and version, `+`, the source's recipe's: a link line
/// carries it, so a method's or a recipe's new version is seen on every line it placed.
#[must_use]
pub fn rules_version(methods: &[PlaceMethod], recipe: &PlaceMethod) -> String {
    let listed = methods
        .iter()
        .map(|method| format!("{}.{}", method.name, method.version))
        .collect::<Vec<_>>();
    format!(
        "{RULES_VERSION}+{}+{}.{}",
        listed.join(","),
        recipe.name,
        recipe.version
    )
}

/// The stage of a step-1 recipe line (`parcel_lineage_stage::PNU_STAGE`).
const RECIPE_STAGE: &str = crate::parcel_lineage_stage::PNU_STAGE;

/// The recipes this engine knows, each a PNU of the source's `code` column and the reason it makes
/// none (`NULL` when it makes one): the building register's hub key (시군구, 법정동, 대지구분, 본번,
/// 부번; 대지구분 `0` is a 일반 lot and `1` a 산 lot), and a PNU a source already holds: a PNU is
/// what the one canonical test says (`is_pnu`, `pnu.contract.json`: 대장구분 1, 2 and the closed
/// ledgers' 8, 9), never a pattern of its own (2026-12-18: closed-ledger PNUs of 토지특성 were
/// `unparsed`, 987 in 시도 36).
const RECIPES: &[(&str, &str, &str)] = &[
    (
        "hub_register_key",
        "substr(code, 1, 10) || CASE substr(code, 11, 1) WHEN '0' THEN '1' ELSE '2' END \
         || substr(code, 12, 8)",
        "CASE WHEN NOT regexp_full_match(coalesce(code, ''), '[0-9]{19}') THEN 'unparsed' \
           WHEN substr(code, 6, 5) = '00000' THEN 'no_legal_dong' \
           WHEN substr(code, 11, 1) = '2' THEN 'block_lot' \
           WHEN substr(code, 11, 1) NOT IN ('0', '1') THEN 'unparsed' \
           WHEN substr(code, 12, 4) = '0000' THEN 'no_lot' END",
    ),
    (
        "pnu_as_given",
        "code",
        "CASE WHEN NOT is_pnu(code) THEN 'unparsed' \
           WHEN substr(code, 6, 5) = '00000' THEN 'no_legal_dong' \
           WHEN substr(code, 12, 4) = '0000' THEN 'no_lot' END",
    ),
];

/// A source the method list's `place_sources` names (root ADR-0646 §1.1).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlaceSource {
    /// Its name: the `source` column of `gold.place_link`, and its slice's asset.
    pub source: String,
    /// Its Silver table.
    pub table: String,
    /// The columns of its row key: its table contract's key, in order (§2.1).
    pub row_key: Vec<String>,
    /// The column of its own code.
    pub code: String,
    /// Its step-1 recipe: a `pnu` line of the method list this engine knows.
    pub recipe: PlaceMethod,
    /// The column of its own date; `None`: the Seoul day its Bronze was extracted (§0).
    pub vintage: Option<String>,
    /// The Gold its documents join on place id (step 3).
    pub panel: String,
    /// A row's panel document: (field, column), in order.
    pub document: Vec<(String, String)>,
}

impl PlaceSource {
    /// The row key as one text: the one key column as it is, else the key columns joined by `/` in
    /// their declared order (§2.1).
    fn key_sql(&self) -> String {
        match self.row_key.as_slice() {
            [one] => one.clone(),
            columns => format!(
                "concat_ws('/', {})",
                columns
                    .iter()
                    .map(|column| format!("CAST({column} AS VARCHAR)"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    /// Whether its own code is one of its key columns: then every row of a key holds the same code,
    /// so a key lies in one 시도 ([`Part`]).
    fn keyed_by_code(&self) -> bool {
        self.row_key.contains(&self.code)
    }

    /// Whether a key's current rows lie in one 시도, so a national run places the source one 시도 at
    /// a time ([`Part`]): its code is a key column, or its table keeps no ties, so a key has one
    /// current row. On 2026-12-16 the first national run with 실거래 (keyed by its deal, not its
    /// PNU) placed it whole and ran out of its 9.4 GiB after two hours.
    fn splits_by_sido(&self) -> anyhow::Result<bool> {
        if self.keyed_by_code() {
            return Ok(true);
        }
        let contract = lakehouse_domain::industrial_complex_lakehouse_contracts()
            .iter()
            .find(|contract| contract.table_name == self.table.as_str())
            .with_context(|| format!("no lakehouse contract for {}", self.table))?;
        Ok(contract
            .current_row_latest()
            .is_some_and(|latest| !latest.keep_ties))
    }
}

/// The sources the contract's `place_sources` names, in its order.
///
/// # Errors
/// As [`parse_place_sources`].
pub fn place_sources() -> anyhow::Result<Vec<PlaceSource>> {
    parse_place_sources(
        &serde_json::from_str(METHODS_CONTRACT)
            .context("parcel-lineage.contract.json is not JSON")?,
        &contract_key,
    )
}

/// `table`'s key as its table contract declares it: the columns whose newest rows are current.
///
/// # Errors
/// No table contract names `table`, or it keeps no latest row per key.
pub fn contract_key(table: &str) -> anyhow::Result<Vec<String>> {
    let contract = lakehouse_domain::industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no table contract names {table}"))?;
    match &contract.row_versions {
        lakehouse_domain::LakehouseRowVersions::LatestPerKey(latest) => Ok(latest
            .key
            .iter()
            .map(|column| (*column).to_owned())
            .collect()),
        _ => anyhow::bail!("{table} keeps no latest row per key: it has no row key to place by"),
    }
}

/// A plain name: lower-case letters, digits and `_`, optionally `<namespace>.<table>`.
fn plain(name: &str, dotted: bool) -> bool {
    let mut parts = name.split('.');
    let ok = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    };
    match (parts.next(), parts.next(), parts.next()) {
        (Some(one), None, None) => !dotted && ok(one),
        (Some(namespace), Some(table), None) => dotted && ok(namespace) && ok(table),
        _ => false,
    }
}

/// `contract`'s `place_sources`.
///
/// Each source's row key is `key_of` its table ([`contract_key`]).
///
/// # Errors
/// The list is missing or empty, two entries share a source, a name is not plain, a recipe is no
/// official `pnu` line of `link_methods` with a positive version or one this engine does not know,
/// a document is empty, or `key_of` refuses a table or gives a key of no plain column.
pub fn parse_place_sources(
    contract: &serde_json::Value,
    key_of: &dyn Fn(&str) -> anyhow::Result<Vec<String>>,
) -> anyhow::Result<Vec<PlaceSource>> {
    let listed = contract["place_sources"]
        .as_array()
        .filter(|listed| !listed.is_empty())
        .context("place_sources is no list of sources")?;
    let lines = contract["link_methods"]
        .as_array()
        .context("link_methods is not a list")?;
    let text = |entry: &serde_json::Value, field: &str, dotted: bool| -> anyhow::Result<String> {
        let value = entry[field]
            .as_str()
            .with_context(|| format!("a place source has no {field}"))?;
        ensure!(
            plain(value, dotted),
            "{field} {value:?} is not a plain name"
        );
        Ok(value.to_owned())
    };
    let mut sources: Vec<PlaceSource> = Vec::new();
    for entry in listed {
        let source = text(entry, "source", false)?;
        ensure!(
            sources.iter().all(|seen| seen.source != source),
            "place_sources names {source} twice"
        );
        let name = text(entry, "recipe", false)?;
        ensure!(
            RECIPES.iter().any(|(known, _, _)| *known == name),
            "{source}'s recipe {name} is none this engine knows"
        );
        let line = lines
            .iter()
            .find(|line| line["method"].as_str() == Some(name.as_str()))
            .with_context(|| format!("the method list has no {name} line"))?;
        ensure!(
            line["stage"].as_str() == Some(RECIPE_STAGE)
                && line["kind"].as_str() == Some("official"),
            "{name} is no official {RECIPE_STAGE} line"
        );
        let version = line["version"]
            .as_u64()
            .filter(|version| *version > 0)
            .and_then(|version| u32::try_from(version).ok())
            .with_context(|| format!("{name} has no positive version"))?;
        let vintage = match &entry["vintage"] {
            serde_json::Value::Null => None,
            _ => Some(text(entry, "vintage", false)?),
        };
        let document = entry["document"]
            .as_array()
            .filter(|fields| !fields.is_empty())
            .with_context(|| format!("{source} has no document"))?
            .iter()
            .map(|pair| {
                let (field, column) = (pair[0].as_str(), pair[1].as_str());
                match (field, column) {
                    (Some(field), Some(column)) if plain(field, false) && plain(column, false) => {
                        Ok((field.to_owned(), column.to_owned()))
                    }
                    _ => anyhow::bail!("{source}'s document field {pair} is no [field, column]"),
                }
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let table = text(entry, "table", true)?;
        let row_key = key_of(&table)?;
        ensure!(
            !row_key.is_empty() && row_key.iter().all(|column| plain(column, false)),
            "{table}'s key {row_key:?} is no list of plain columns"
        );
        sources.push(PlaceSource {
            table,
            row_key,
            code: text(entry, "code", false)?,
            recipe: PlaceMethod {
                name,
                kind: "official".to_owned(),
                version,
            },
            vintage,
            panel: text(entry, "panel", true)?,
            document,
            source,
        });
    }
    Ok(sources)
}

/// Seoul's offset from UTC in microseconds: Korea keeps no daylight saving, so the Seoul day of an
/// instant is the UTC day of the instant nine hours on (no time zone database needed).
const SEOUL_OFFSET_US: i64 = 9 * 3_600 * 1_000_000;

/// What [`load_shared`] read.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Shared {
    /// Parcel rows of the bridge kept.
    pub bridge_rows: u64,
    /// Redirected ids of the registry.
    pub redirects: u64,
}

/// What [`load_source`] read.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Loaded {
    /// Current rows read: of the whole table, or of its part alone for a source keyed by its
    /// code ([`Part`]).
    pub current_rows: u64,
    /// Row keys kept: one link each (a key's tied current rows count once; each is a document).
    pub rows: u64,
    /// Row keys of the part whose current rows tie (a contract may keep ties): the key is placed by
    /// the first by its code, then the newest by its date, then by its extraction, then by its
    /// document; every tied row is a document of the place.
    pub tied_keys: u64,
    /// Current rows whose own date column holds no date: they are dated by their extraction.
    pub undated_rows: u64,
}

impl std::ops::AddAssign for Loaded {
    fn add_assign(&mut self, part: Self) {
        self.current_rows += part.current_rows;
        self.rows += part.rows;
        self.tied_keys += part.tied_keys;
        self.undated_rows += part.undated_rows;
    }
}

/// Which rows of a source one [`load_source`] reads.
///
/// A source whose own code is a key column ([`PlaceSource::keyed_by_code`]) holds every row of a key in one 시도,
/// so its parts are read one at a time and the filter reaches the table's scan, before its
/// current rows are chosen: a table sorted by its code skips the row groups of other 시도. Another
/// source's current rows are chosen over the nation first, then filtered, since a key's rows may
/// lie in two 시도.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Part<'a> {
    /// Every row.
    Nation,
    /// The rows whose code lies in a 시도: two digits.
    Sido(&'a str),
    /// The rows whose code begins with no two digits.
    NoSido,
}

impl Part<'_> {
    /// `column` lies in the part. A 시도 is also a range, which a scan can skip row groups by.
    fn filter(self, column: &str) -> anyhow::Result<String> {
        Ok(match self {
            Part::Nation => "TRUE".to_owned(),
            Part::Sido(sido) => {
                checked(Some(sido))?;
                let (first, second) = (char::from(sido.as_bytes()[0]), sido.as_bytes()[1]);
                let next = char::from(second + 1);
                format!(
                    "{column} >= '{sido}' AND {column} < '{first}{next}' \
                     AND substr({column}, 1, 2) = '{sido}'"
                )
            }
            Part::NoSido => {
                format!("NOT regexp_full_match(coalesce(substr({column}, 1, 2), ''), '[0-9]{{2}}')")
            }
        })
    }
}

/// `sido` checked: two digits.
fn checked(sido: Option<&str>) -> anyhow::Result<()> {
    if let Some(sido) = sido {
        ensure!(
            sido.len() == 2 && sido.bytes().all(|byte| byte.is_ascii_digit()),
            "the 시도 {sido:?} is not two digits"
        );
    }
    Ok(())
}

/// `column` lies in `sido`, or `TRUE` for the nation.
fn in_sido(sido: Option<&str>, column: &str) -> String {
    sido.map_or_else(
        || "TRUE".to_owned(),
        |sido| format!("substr({column}, 1, 2) = '{sido}'"),
    )
}

fn count(connection: &Connection, sql: &str) -> anyhow::Result<u64> {
    let value: i64 = connection.query_row(sql, [], |row| row.get(0))?;
    Ok(u64::try_from(value)?)
}

/// Reads the shared inputs at `source` into `bridge_rows` and `redirects`, once a run; with `sido`,
/// only the bridge codes of that 시도 (a row's PNU lies in its code's 시도).
///
/// # Errors
/// An input cannot be read, `sido` is not two digits, or `DuckDB` refuses a statement.
pub fn load_shared(
    connection: &Connection,
    source: &Source<'_>,
    sido: Option<&str>,
) -> anyhow::Result<Shared> {
    checked(sido)?;
    let bridge = current_rows(
        connection,
        source,
        BRIDGE_SOURCE.as_str(),
        &[
            "unit",
            "place_id",
            "code",
            "valid_from",
            "valid_to",
            "method",
        ],
        "bridge_current",
    )?;
    // An empty bridge places nothing and would leave every row a reason: a run reads none.
    let held: i64 = connection.query_row(
        "SELECT count(*) FROM bridge_current WHERE unit = 'parcel'",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        held > 0,
        "{BRIDGE_SOURCE} holds no parcel line: nothing can be placed"
    );
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE bridge_rows AS \
         SELECT place_id, code, valid_from, valid_to, method FROM ({bridge}) \
         WHERE unit = 'parcel' AND {};",
        in_sido(sido, "code")
    ))?;
    let registry = current_rows(
        connection,
        source,
        REGISTRY_SOURCE.as_str(),
        &["unit", "place_id", "status", "redirect_to"],
        "registry_current",
    )?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE redirects AS \
         SELECT place_id, redirect_to FROM ({registry}) \
         WHERE unit = 'parcel' AND status = 'redirected' AND redirect_to IS NOT NULL;"
    ))?;
    let shared = Shared {
        bridge_rows: count(connection, "SELECT count(*) FROM bridge_rows")?,
        redirects: count(connection, "SELECT count(*) FROM redirects")?,
    };
    connection.execute_batch("DROP TABLE bridge_current; DROP TABLE registry_current;")?;
    Ok(shared)
}

/// The parts a national run reads `place` in ([`Part`]).
///
/// They are the 시도 its codes begin with, in order, and whether some code begins with no two
/// digits; `None` for a source a key of which may lie in two 시도 ([`PlaceSource::splits_by_sido`]), which is read whole. Read over every row of
/// the table, removed ones too, so a 시도 whose rows all left is still read (empty) and its links
/// of an earlier run are removed.
///
/// # Errors
/// The table cannot be read, or `DuckDB` refuses the query.
pub fn parts(
    connection: &Connection,
    source: &Source<'_>,
    place: &PlaceSource,
) -> anyhow::Result<Option<(Vec<String>, bool)>> {
    if !place.splits_by_sido()? {
        return Ok(None);
    }
    let code = &place.code;
    let mut statement = connection.prepare(&format!(
        "SELECT DISTINCT coalesce(substr({code}, 1, 2), '') AS scope FROM {} ORDER BY scope",
        source.of(&place.table)?
    ))?;
    let scopes: Vec<String> = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<_, _>>()?;
    let (sido, other): (Vec<String>, Vec<String>) = scopes
        .into_iter()
        .partition(|scope| scope.len() == 2 && scope.bytes().all(|byte| byte.is_ascii_digit()));
    Ok(Some((sido, !other.is_empty())))
}

/// Reads `place`'s current rows at `source`: each into `source_document_rows`, and one a key into
/// `source_rows`, which steps 1 and 2 place.
///
/// A document row holds its key, its 시도 (the first two digits of its code), its code, its date,
/// its extraction and its document columns (`d0`, `d1`, … in the document's order); a placed row its
/// key, 시도, code and date. Only the rows whose own code lies in `part` ([`Part`]).
///
/// A row's date (§0) is its own date column, read as a date or as `YYYYMMDD`, else the Seoul day of
/// `ingested_at_utc`, the extraction of its Bronze.
///
/// # Errors
/// The table cannot be read, a 시도 is not two digits, or `DuckDB` refuses a statement.
pub fn load_source(
    connection: &Connection,
    source: &Source<'_>,
    part: Part<'_>,
    place: &PlaceSource,
) -> anyhow::Result<Loaded> {
    let filter = part.filter(&place.code)?;
    let mut columns: Vec<&str> = place.row_key.iter().map(String::as_str).collect();
    columns.extend([place.code.as_str(), "ingested_at_utc"]);
    columns.extend(place.vintage.as_deref());
    for (_, column) in &place.document {
        columns.push(column);
    }
    let mut seen = std::collections::BTreeSet::new();
    columns.retain(|column| seen.insert(*column));
    let current = current_of(connection, source, part, place, &columns)?;
    let extracted =
        format!("CAST(make_timestamp(epoch_us(ingested_at_utc) + {SEOUL_OFFSET_US}) AS DATE)");
    let own = place.vintage.as_deref().map(|column| {
        format!(
            "coalesce(TRY_CAST({column} AS DATE), \
             CAST(try_strptime(CAST({column} AS VARCHAR), '%Y%m%d') AS DATE))"
        )
    });
    let vintage = own.as_ref().map_or_else(
        || extracted.clone(),
        |own| format!("coalesce({own}, {extracted})"),
    );
    let documents = place
        .document
        .iter()
        .enumerate()
        .map(|(at, (_, column))| format!("{column} AS d{at}"))
        .collect::<Vec<_>>()
        .join(", ");
    // The document columns, kept and last in the order of a key's tied rows.
    let listed = (0..place.document.len())
        .map(|at| format!(", d{at}"))
        .collect::<Vec<_>>()
        .concat();
    let (key, code) = (place.key_sql(), &place.code);
    let rows = format!(
        "SELECT {key} AS row_key, coalesce(substr({code}, 1, 2), '') AS scope, {code} AS code, \
           {vintage} AS vintage_date, ingested_at_utc AS extracted_at_utc, {documents} \
         FROM ({current}) WHERE {filter}"
    );
    // Every current row of the part is a document (a contract that keeps ties keeps every tied row
    // current: a parcel's many designations, owners or repeated history lines); the key is placed
    // once, by its first row.
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE source_document_rows AS {rows}; \
         CREATE OR REPLACE TABLE source_rows AS \
         SELECT row_key, scope, code, vintage_date FROM source_document_rows \
         QUALIFY row_number() OVER (PARTITION BY row_key \
           ORDER BY code, vintage_date DESC, extracted_at_utc DESC{listed}) = 1;"
    ))?;
    let loaded = Loaded {
        current_rows: count(connection, "SELECT count(*) FROM source_current")?,
        rows: count(connection, "SELECT count(*) FROM source_rows")?,
        tied_keys: count(
            connection,
            "SELECT count(*) FROM (SELECT row_key FROM source_document_rows \
             GROUP BY row_key HAVING count(*) > 1)",
        )?,
        undated_rows: match &own {
            Some(own) => count(
                connection,
                &format!("SELECT count(*) FROM source_current WHERE {own} IS NULL"),
            )?,
            None => 0,
        },
    };
    connection.execute_batch("DROP TABLE source_current;")?;
    Ok(loaded)
}

/// `place`'s current rows of `part` into `source_current`, the query that reads them returned: for
/// a source keyed by its code, the part's rows alone, through a view of the table's name whose
/// filter reaches the scan ([`Part`]); for another, the nation's.
fn current_of(
    connection: &Connection,
    source: &Source<'_>,
    part: Part<'_>,
    place: &PlaceSource,
    columns: &[&str],
) -> anyhow::Result<String> {
    if part == Part::Nation {
        return current_rows(connection, source, &place.table, columns, "source_current");
    }
    if !place.keyed_by_code() {
        // A key's rows may lie in two 시도 until its current row is chosen: chosen over the nation
        // once a source, kept until [`release_nation`], and each part filtered from it.
        let nation = nation_table(place)?;
        let held: i64 = connection.query_row(
            "SELECT count(*) FROM duckdb_tables() WHERE temporary AND table_name = ?",
            [&nation],
            |row| row.get(0),
        )?;
        if held == 0 {
            current_rows(connection, source, &place.table, columns, &nation)?;
        }
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE source_current AS SELECT * FROM {nation} WHERE {};",
            part.filter(&place.code)?
        ))?;
        return Ok("SELECT * FROM source_current".to_owned());
    }
    let local = place.table.replace('.', "_");
    let mut read = source.current(&place.table)?;
    if read == local {
        // A table of the connection under that name (the tests' inputs), read past the view.
        let database: String =
            connection.query_row("SELECT current_database()", [], |row| row.get(0))?;
        read = format!("{database}.main.{local}");
    }
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP VIEW {local} AS SELECT * FROM {read} WHERE {};",
        part.filter(&place.code)?
    ))?;
    let current = current_rows(
        connection,
        &Source::Local,
        &place.table,
        columns,
        "source_current",
    );
    connection.execute_batch(&format!("DROP VIEW temp.main.{local};"))?;
    current
}

/// The temporary table that holds `place`'s current rows of the nation while its parts are read.
fn nation_table(place: &PlaceSource) -> anyhow::Result<String> {
    ensure!(
        place
            .source
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'),
        "{} is not a plain source name",
        place.source
    );
    Ok(format!("nation_current_{}", place.source))
}

/// Drops the nation's current rows of `place` that its parts were read from, once its last part is
/// placed.
///
/// # Errors
/// The source name is not plain, or `DuckDB` refuses the statement.
pub fn release_nation(connection: &Connection, place: &PlaceSource) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "DROP TABLE IF EXISTS temp.main.{};",
        nation_table(place)?
    ))?;
    Ok(())
}

/// Step 1 (§1): each row's PNU from its own code by its recipe (`@pnu@`, `@reason@`), or why it
/// has none.
const STEP_ONE_SQL: &str = "CREATE OR REPLACE TABLE step_one AS \
    SELECT row_key, scope, vintage_date, CASE WHEN reason IS NULL THEN @pnu@ END AS source_pnu, \
      reason \
    FROM (SELECT row_key, scope, vintage_date, code, @reason@ AS reason FROM source_rows);";

/// Step 2 (§2.2): the bridge read as of each row's date, redirects followed, one line a row. The
/// method is the line's (a code change's line names `code_change_official`), else the source's PNU.
///
/// The reasons, first that holds (§2.1): step 1's; `vintage_ambiguous` (no period covers the date
/// and the code has two ids or more, or two periods do); `registry_pending` (no bridge code of the
/// row's 법정동); `lot_absent` (the 본번 has codes, the lot none); `retired_without_history`.
const STEP_TWO_SQL: &str = "CREATE OR REPLACE TABLE periods AS \
      SELECT code, place_id, TRY_CAST(valid_from AS DATE) AS from_date, \
        TRY_CAST(valid_to AS DATE) AS to_date, method \
      FROM bridge_rows; \
    CREATE OR REPLACE TABLE code_ids AS \
      SELECT code, count(DISTINCT place_id) AS ids, min(place_id) AS place_id, max(method) AS method \
      FROM periods GROUP BY code; \
    CREATE OR REPLACE TABLE known_dongs AS SELECT DISTINCT substr(code, 1, 10) AS dong FROM bridge_rows; \
    CREATE OR REPLACE TABLE known_lots AS SELECT DISTINCT substr(code, 1, 15) AS lot FROM bridge_rows; \
    CREATE OR REPLACE TABLE covering AS \
      SELECT s.row_key, count(DISTINCT p.place_id) AS ids, min(p.place_id) AS place_id, \
        max(p.method) AS method \
      FROM step_one s JOIN periods p ON p.code = s.source_pnu \
        AND p.from_date <= s.vintage_date AND (p.to_date IS NULL OR s.vintage_date < p.to_date) \
      GROUP BY s.row_key; \
    CREATE OR REPLACE TABLE redirect_final AS \
      WITH RECURSIVE walk(place_id, target, hops) AS ( \
        SELECT place_id, redirect_to, 1 FROM redirects \
        UNION ALL \
        SELECT w.place_id, r.redirect_to, w.hops + 1 FROM walk w \
          JOIN redirects r ON r.place_id = w.target WHERE w.hops < 16) \
      SELECT place_id, arg_max(target, hops) AS target FROM walk GROUP BY place_id; \
    CREATE OR REPLACE TABLE placed AS \
      SELECT s.row_key, s.scope, s.vintage_date, s.source_pnu, \
        CASE WHEN s.reason IS NOT NULL THEN s.reason \
          WHEN c.ids = 1 THEN NULL \
          WHEN c.ids > 1 THEN 'vintage_ambiguous' \
          WHEN k.ids = 1 THEN NULL \
          WHEN k.ids > 1 THEN 'vintage_ambiguous' \
          WHEN d.dong IS NULL THEN 'registry_pending' \
          WHEN l.lot IS NOT NULL THEN 'lot_absent' \
          ELSE 'retired_without_history' END AS reason, \
        CASE WHEN s.reason IS NOT NULL THEN NULL WHEN c.ids = 1 THEN c.place_id \
          WHEN c.ids IS NULL AND k.ids = 1 THEN k.place_id END AS found_id, \
        CASE WHEN s.reason IS NOT NULL THEN NULL WHEN c.ids = 1 THEN coalesce(c.method, '@source_pnu@') \
          WHEN c.ids IS NULL AND k.ids = 1 THEN coalesce(k.method, '@source_pnu@') END AS method \
      FROM step_one s \
      LEFT JOIN covering c ON c.row_key = s.row_key \
      LEFT JOIN code_ids k ON k.code = s.source_pnu \
      LEFT JOIN known_dongs d ON d.dong = substr(s.source_pnu, 1, 10) \
      LEFT JOIN known_lots l ON l.lot = substr(s.source_pnu, 1, 15); \
    CREATE OR REPLACE TABLE link_rows AS \
      SELECT '@source@' AS source, p.scope, p.row_key, p.vintage_date, p.source_pnu, \
        CASE WHEN p.reason IS NULL THEN coalesce(f.target, p.found_id) END AS place_id, \
        CASE WHEN p.reason IS NULL THEN p.method END AS method, \
        CASE WHEN p.reason IS NULL THEN m.kind END AS method_kind, \
        CASE WHEN p.reason IS NULL THEN m.version END AS method_version, \
        p.reason AS unresolved_reason, '@rules@' AS rules_version \
      FROM placed p \
      LEFT JOIN redirect_final f ON f.place_id = p.found_id \
      LEFT JOIN place_methods m ON m.method = p.method;";

/// Steps 1 and 2 over the loaded rows of `source` ([`load_shared`], [`load_source`]): `link_rows`,
/// one line a row, in `gold.place_link`'s content columns before its stamps.
///
/// # Errors
/// `source`'s recipe is none this engine knows, `DuckDB` refuses a statement, or a line holds both
/// an id and a reason, or neither.
pub fn place(
    connection: &Connection,
    methods: &[PlaceMethod],
    source: &PlaceSource,
) -> anyhow::Result<()> {
    let (_, pnu, reason) = RECIPES
        .iter()
        .find(|(name, _, _)| *name == source.recipe.name)
        .with_context(|| format!("no recipe {}", source.recipe.name))?;
    connection.execute_batch(
        "CREATE OR REPLACE TABLE place_methods (method VARCHAR, kind VARCHAR, version BIGINT);",
    )?;
    for method in methods {
        connection.execute(
            "INSERT INTO place_methods VALUES (?, ?, ?)",
            duckdb::params![method.name, method.kind, i64::from(method.version)],
        )?;
    }
    connection.execute_batch(
        &STEP_ONE_SQL
            .replace("@pnu@", pnu)
            .replace("@reason@", reason),
    )?;
    connection.execute_batch(
        &STEP_TWO_SQL
            .replace("@source_pnu@", SOURCE_PNU_METHOD)
            .replace("@source@", &source.source)
            .replace("@rules@", &rules_version(methods, &source.recipe)),
    )?;
    let broken: i64 = connection.query_row(
        "SELECT count(*) FROM link_rows \
         WHERE (place_id IS NULL) = (unresolved_reason IS NULL) \
            OR (place_id IS NOT NULL AND method_kind IS NULL)",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        broken == 0,
        "{broken} place links hold both an id and a reason, neither, or a method the list has not"
    );
    Ok(())
}

/// The relations step 3 reads (§3.1): the links that placed a row, and the source's documents.
/// Neither has a PNU column.
pub const STEP_THREE_RELATIONS: [&str; 2] = ["place_links", "source_documents"];

/// Refuses a relation among `relations` that has a column named `pnu` or ending in `_pnu`: after
/// step 2 a Gold reads place ids, so a join of two sources on a PNU does not bind (root ADR-0646 §3.1).
///
/// # Errors
/// A relation has such a column, or `DuckDB` cannot describe one.
pub fn ensure_no_pnu_column(connection: &Connection, relations: &[&str]) -> anyhow::Result<()> {
    for relation in relations {
        let columns = connection
            .prepare(&format!("DESCRIBE SELECT * FROM {relation}"))
            .with_context(|| format!("DuckDB could not describe {relation}"))?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let found: Vec<&String> = columns
            .iter()
            .filter(|column| *column == "pnu" || column.ends_with("_pnu"))
            .collect();
        ensure!(
            found.is_empty(),
            "{relation} holds {found:?}: a relation after step 2 is keyed by place id, never a PNU \
             (root ADR-0646 §3)"
        );
    }
    Ok(())
}

/// Step 3 (§3): `panel_rows`, the documents of `source`'s rows on each place id.
///
/// One list a place id, in the order of the rows' keys (a key's tied rows by their documents), each
/// document with the method that placed its key (`scope`, `source`, `place_id`, `row_count`,
/// `documents_json`).
///
/// # Errors
/// [`ensure_no_pnu_column`] refuses a relation, or `DuckDB` refuses a statement.
pub fn panel(connection: &Connection, source: &PlaceSource) -> anyhow::Result<()> {
    let columns = (0..source.document.len())
        .map(|at| format!("d{at}"))
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE OR REPLACE VIEW place_links AS \
           SELECT source, scope, row_key, place_id, method, method_kind FROM link_rows \
           WHERE place_id IS NOT NULL; \
         CREATE OR REPLACE VIEW source_documents AS SELECT row_key, {columns} FROM source_document_rows;"
    ))?;
    ensure_no_pnu_column(connection, &STEP_THREE_RELATIONS)?;
    let columns_of_t = (0..source.document.len())
        .map(|at| format!("t.d{at}"))
        .collect::<Vec<_>>()
        .join(", ");
    let fields = source
        .document
        .iter()
        .enumerate()
        .map(|(at, (field, _))| format!("'{field}': t.d{at}, "))
        .collect::<Vec<_>>()
        .concat();
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE panel_rows AS \
         SELECT l.scope, l.source, l.place_id, count(*) AS row_count, \
           to_json(list({{{fields}'method': l.method, 'method_kind': l.method_kind}} \
             ORDER BY t.row_key, {columns_of_t}))::VARCHAR AS documents_json \
         FROM place_links l JOIN source_documents t USING (row_key) \
         GROUP BY l.scope, l.source, l.place_id;"
    ))?;
    Ok(())
}

/// The 시도 the links hold, in order.
///
/// # Errors
/// `DuckDB` refuses the query.
pub fn scopes(connection: &Connection) -> anyhow::Result<Vec<String>> {
    Ok(connection
        .prepare("SELECT DISTINCT scope FROM link_rows ORDER BY scope")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<_, _>>()?)
}

/// The links of each 시도 by what placed them or why none did (`method:<name>` or `reason:<name>`):
/// the run's report.
///
/// # Errors
/// `DuckDB` refuses the query.
pub fn link_counts(
    connection: &Connection,
) -> anyhow::Result<BTreeMap<String, BTreeMap<String, u64>>> {
    let mut counts: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    let mut statement = connection.prepare(
        "SELECT scope, coalesce('method:' || method, 'reason:' || unresolved_reason), count(*) \
         FROM link_rows GROUP BY ALL ORDER BY ALL",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (scope, outcome, count) = row?;
        counts
            .entry(scope)
            .or_default()
            .insert(outcome, u64::try_from(count)?);
    }
    Ok(counts)
}

#[cfg(test)]
mod tests;
