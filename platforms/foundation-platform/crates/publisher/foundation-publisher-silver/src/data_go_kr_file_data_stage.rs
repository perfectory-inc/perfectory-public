//! The data.go.kr bulk files as Silver rows, in `DuckDB` inside the publisher.
//!
//! It was the Spark job `data_go_kr_file_data.py`. One Bronze file is one edition of one table:
//!
//! - [`read_file`] reads its data (the CSV, every zip member the contract's name pattern matches, or
//!   a 표준데이터 pass of gzip JSON lines) strictly in the contract's encoding, refuses a header that
//!   is not the contract's, and puts every data row on the stage with its line number;
//! - [`keyed`] gives each row its `row_key` (the provider key's values joined by U+001F, or the
//!   SHA-256 of the row's cells joined so) and `provider_fields_json` (every cell under its header
//!   name, written as Spark's `to_json` wrote it);
//! - [`link`] links each row by the contract's `place_link`: an address or the provider's lot code
//!   through `place_identity_stage`, 도·시군구·읍면동 names to a 법정동 code, or a 행정동 code kept as it is;
//! - [`changes`] keeps the keys that are new or changed and one removal marker per key the edition
//!   no longer holds (`changes.sql`).
//!
//! A table whose links a 법정동 code change can move records the change table's snapshot its links
//! were made against ([`follow_record`]); [`changed_prefixes`] and [`affected`] select the current
//! rows a later change can reach, and they are linked again.
//!
//! It is the one Silver part of every file the contract lists: a file is an entry, and
//! what is its own is declared there, not written as a stage. A table that keeps the provider's columns
//! typed declares the SQL of each column over the header's names (`silver_columns`), and the rest of
//! the table's shape is its contract: a table of versions per key is compared key by key
//! ([`changes`]), a table of editions read newest first takes each edition whole and a follow that
//! moves a link appends the edition again ([`keeps_editions`]). A file whose entry names an
//! `own_job` runs in that job's lane ([`FileDataSource::compiled_for`]).

use std::path::PathBuf;

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use foundation_publisher_core::{acceptance_gates, pipes};
use lakehouse_domain::{LakehouseRowVersions, LakehouseTableContract};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{
    duckdb_parquet_stage::DuckDbParquetStage,
    place_identity_stage::{self, PlacePins, CODE_CHANGE_TABLE},
    silver_changes::{self, REMOVED},
    silver_load_plan::PLAN_SCHEMA,
};

mod file_rows;
pub use file_rows::FileRows;

pub(crate) const CONTRACT: &str = include_str!(
    "../../../../datasets/sources/data-go-kr-file-data/data-go-kr-file-data.contract.json"
);
/// What the collector receives: a file's format is this description's fact, not the contract's.
const SOURCE: &str = include_str!("../../../../datasets/sources/data-go-kr-file-data/source.yaml");
/// Every source contract whose files this part loads, and where each lists them.
///
/// The data.go.kr file contract lists its files under `files`, another source contract its Bronze
/// files under `silver_files`, in the same shape. A value `{"$ref": "#/<pointer>"}` is the value at
/// that JSON pointer of its own contract, so a contract states each fact once.
const SOURCE_CONTRACTS: [(&str, &str); 4] = [
    (CONTRACT, "files"),
    (
        include_str!(
            "../../../../datasets/gold/lineage-stewardship/vworld-parcel-number-change-history.contract.json"
        ),
        "silver_files",
    ),
    (
        include_str!("../../../../datasets/silver/industrial-complex-notice/industryland-or-kr.contract.json"),
        "silver_files",
    ),
    (
        include_str!(
            "../../../../datasets/silver/industrial-land-sale-notice/industrial-land-sale-notice.contract.json"
        ),
        "silver_files",
    ),
];
const CHANGES_SQL: &str = include_str!("data_go_kr_file_data_stage/changes.sql");
const SEPARATOR: char = '\u{1f}';
const PARCEL_LINK_COLUMNS: [&str; 5] = [
    "pnu",
    "pnu_basis",
    "pnu_unresolved_reason",
    "register_pnu",
    "legal_dong_code",
];
const AREA_LINK_COLUMNS: [&str; 3] = [
    "legal_dong_code",
    "administrative_dong_code",
    "legal_dong_unresolved_reason",
];

/// How a file's rows are linked to a place (`place_link.kind`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlaceLink {
    /// An address read as a lot, then as a road (`address_pnu`).
    AddressPnu,
    /// The provider's 19-digit lot code through the place-identity resolver.
    PlaceIdentity,
    /// 도·시군구·읍면동 names to a 법정동 code.
    LegalDongByNames,
    /// A 행정동 code kept for the linkage table to bridge.
    AdmDongViaLinkage,
    /// The 행정동 ↔ 법정동 bridge itself.
    IsTheBridge,
    /// No place: the rows are records of their own (`none`, e.g. the official PNU change record).
    Unlinked,
}

impl PlaceLink {
    /// Whether the link is a parcel (`pnu` and how), not an area code.
    #[must_use]
    pub const fn parcel(self) -> bool {
        matches!(self, Self::AddressPnu | Self::PlaceIdentity)
    }

    /// Whether a 법정동 code change can move the link; the 행정동 ones are bridged at read time.
    #[must_use]
    pub const fn followed(self) -> bool {
        matches!(
            self,
            Self::AddressPnu | Self::PlaceIdentity | Self::LegalDongByNames
        )
    }

    /// The table's link columns, in the contract's order.
    #[must_use]
    pub const fn columns(self) -> &'static [&'static str] {
        match self {
            Self::Unlinked => &[],
            _ if self.parcel() => &PARCEL_LINK_COLUMNS,
            _ => &AREA_LINK_COLUMNS,
        }
    }
}

/// One file of the contract: a dataset and its Silver table.
#[derive(Clone, Debug)]
pub struct FileEntry {
    /// The dataset slug: the Bronze source is `datagokr__<slug>`, unless the entry names its
    /// `bronze_source`.
    pub slug: String,
    /// The Silver table it loads, as the contract names it.
    table: String,
    entry: Value,
}

/// The files one lane loads, in the contract's order.
#[derive(Clone, Debug)]
pub struct FileDataSource {
    /// Every file of the lane's job: the files that name no `own_job`, or the files that name the
    /// job (the registered factories have their own lane).
    pub files: Vec<FileEntry>,
}

impl FileDataSource {
    /// The files of the lane that loads every file naming no `own_job`.
    ///
    /// # Errors
    /// As [`Self::compiled_for`].
    pub fn compiled() -> anyhow::Result<Self> {
        Self::compiled_for(None)
    }

    /// The files of `job` in the contract compiled into the publisher: the entries whose `own_job`
    /// is `job` (`None`: the entries that name none).
    ///
    /// # Errors
    /// The contract is not the JSON this reads, a file names a table no contract declares, or no
    /// file names the job.
    pub fn compiled_for(job: Option<&str>) -> anyhow::Result<Self> {
        let received: Value = serde_saphyr::from_str(SOURCE).context("source.yaml")?;
        let mut listed = Vec::new();
        for (text, list) in SOURCE_CONTRACTS {
            let contract: Value = serde_json::from_str(text)?;
            let entries = contract
                .get(list)
                .and_then(Value::as_object)
                .with_context(|| format!("a source contract lists no {list}"))?;
            for (slug, entry) in entries.iter().filter(|(slug, _)| !slug.starts_with('$')) {
                let mut entry = resolved(entry, &contract)?;
                if entry.get("format").is_none() {
                    entry["format"] = format_of(&received, slug)?;
                }
                listed.push((slug.clone(), entry));
            }
        }
        let files = listed
            .iter()
            .filter(|(_, entry)| entry.get("own_job").and_then(Value::as_str) == job)
            .map(|(slug, entry)| {
                // The contract names each file's table: a table's name is not its slug's (W121e: S
                // renamed three, and the load asked for silver.adm_dong_code_linkage on AWS).
                let table = text(&entry["table"], "table")?;
                ensure!(
                    lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(table)
                        .is_some(),
                    "{slug}: no contract declares the table {table}"
                );
                Ok(FileEntry {
                    slug: slug.clone(),
                    table: table.to_owned(),
                    entry: entry.clone(),
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        ensure!(
            !files.is_empty(),
            "no file of the contract is the job {job:?}'s"
        );
        Ok(Self { files })
    }

    /// The file of `slug`.
    ///
    /// # Errors
    /// No file of the contract has the slug.
    pub fn file(&self, slug: &str) -> anyhow::Result<&FileEntry> {
        self.files
            .iter()
            .find(|file| file.slug == slug)
            .with_context(|| format!("{slug} is not a file this load reads"))
    }
}

/// The format `slug` is received in: a file's own, or the pages of a 표준데이터 pass.
fn format_of(received: &Value, slug: &str) -> anyhow::Result<Value> {
    let mode = &received["datasets"][slug]["mode"];
    if mode.get("pages").is_some() {
        return Ok(Value::from("standard_pages"));
    }
    let format = &mode["files"]["format"];
    ensure!(format.is_string(), "source.yaml receives no {slug}");
    Ok(format.clone())
}

/// `value` with each `{"$ref": "#/<pointer>"}` replaced by the value at that pointer of `root`.
fn resolved(value: &Value, root: &Value) -> anyhow::Result<Value> {
    Ok(match value {
        Value::Object(map) => match map.get("$ref").and_then(Value::as_str) {
            Some(reference) => {
                let pointer = reference.strip_prefix('#').with_context(|| {
                    format!("{reference:?} is not a reference into its contract")
                })?;
                root.pointer(pointer)
                    .with_context(|| format!("{reference:?} names nothing in its contract"))?
                    .clone()
            }
            None => Value::Object(
                map.iter()
                    .map(|(key, item)| Ok((key.clone(), resolved(item, root)?)))
                    .collect::<anyhow::Result<_>>()?,
            ),
        },
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| resolved(item, root))
                .collect::<anyhow::Result<_>>()?,
        ),
        other => other.clone(),
    })
}

/// A file entry's `silver_load`: (window days, the most objects one plan owes).
pub(crate) fn silver_load_of(entry: &Value, slug: &str) -> anyhow::Result<(i64, usize)> {
    let load = &entry["silver_load"];
    let window = load["window_days"]
        .as_i64()
        .with_context(|| format!("{slug}'s silver_load names no window_days"))?;
    let bound = load["max_objects"]
        .as_u64()
        .with_context(|| format!("{slug}'s silver_load names no max_objects"))?;
    Ok((window, usize::try_from(bound)?))
}

fn text<'a>(value: &'a Value, what: &str) -> anyhow::Result<&'a str> {
    value
        .as_str()
        .with_context(|| format!("the file data contract has no {what}"))
}

fn texts(value: &Value, what: &str) -> anyhow::Result<Vec<String>> {
    value
        .as_array()
        .with_context(|| format!("the file data contract has no {what}"))?
        .iter()
        .map(|item| text(item, what).map(str::to_owned))
        .collect()
}

/// `name` as a quoted SQL identifier.
fn quoted(name: &str) -> anyhow::Result<String> {
    ensure!(!name.contains('"'), "the name {name:?} holds a quote");
    Ok(format!("\"{name}\""))
}

/// The column a parcel link writes when the table keeps how many parcels an address matched.
const CANDIDATE_COUNT: &str = "pnu_candidate_count";

/// Whether `contract`'s table appends whole editions read newest first, rather than versions per
/// key: an edition is then the unit of a change.
#[must_use]
pub const fn keeps_editions(contract: &LakehouseTableContract) -> bool {
    matches!(contract.row_versions, LakehouseRowVersions::Editions { .. })
}

/// Whether `contract`'s table keeps events: every row is current, and a row is appended once, when
/// no row of the table is the same event (its `row_key` columns, compared null-safe).
#[must_use]
pub const fn keeps_events(contract: &LakehouseTableContract) -> bool {
    matches!(contract.row_versions, LakehouseRowVersions::Events { .. })
}

/// `'text'` as a SQL literal.
pub(crate) fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

impl FileEntry {
    /// The Silver table it loads.
    #[must_use]
    pub fn table(&self) -> String {
        self.table.clone()
    }

    /// The Bronze source (`{provider}__{dataset}`).
    #[must_use]
    pub fn source_slug(&self) -> String {
        self.entry["bronze_source"]
            .as_str()
            .map_or_else(|| format!("datagokr__{}", self.slug), str::to_owned)
    }

    /// Every Bronze source the entry reads: its `bronze_sources` (one lane fed by several
    /// providers), or its one source.
    ///
    /// # Errors
    /// `bronze_sources` is not a list of texts.
    pub fn source_slugs(&self) -> anyhow::Result<Vec<String>> {
        if self.entry.get("bronze_sources").is_some() {
            return texts(&self.entry["bronze_sources"], "bronze_sources");
        }
        Ok(vec![self.source_slug()])
    }

    /// The file's `silver_load`: (window days, the most objects one plan owes).
    ///
    /// # Errors
    /// The contract names neither for the file.
    pub fn silver_load(&self) -> anyhow::Result<(i64, usize)> {
        silver_load_of(&self.entry, &self.slug)
    }

    fn format(&self) -> anyhow::Result<&str> {
        text(&self.entry["format"], "format")
    }

    /// Where the encoding, header and bounds are: the zip's member rule, or the entry itself.
    fn spec(&self) -> anyhow::Result<&Value> {
        Ok(if self.format()? == "zip" {
            &self.entry["member"]
        } else {
            &self.entry
        })
    }

    /// The contract's header: the data columns, in file order.
    ///
    /// # Errors
    /// The contract names none, or repeats a name.
    pub fn header(&self) -> anyhow::Result<Vec<String>> {
        let header = texts(&self.spec()?["header"], "header")?;
        let distinct = header.iter().collect::<std::collections::BTreeSet<_>>();
        ensure!(
            distinct.len() == header.len(),
            "{}: the contract header repeats a name",
            self.slug
        );
        Ok(header)
    }

    /// How the rows are linked.
    ///
    /// # Errors
    /// The contract names a link this load does not know.
    pub fn place_link(&self) -> anyhow::Result<PlaceLink> {
        Ok(
            match text(&self.entry["place_link"]["kind"], "place_link.kind")? {
                "address_pnu" => PlaceLink::AddressPnu,
                "place_identity" => PlaceLink::PlaceIdentity,
                "legal_dong_by_names" => PlaceLink::LegalDongByNames,
                "adm_dong_via_linkage" => PlaceLink::AdmDongViaLinkage,
                "is_the_bridge" => PlaceLink::IsTheBridge,
                "none" => PlaceLink::Unlinked,
                other => bail!("{}: unknown place_link kind {other:?}", self.slug),
            },
        )
    }

    /// Whether an edition of the file takes the place of the one before it: it is neither one period of the table's
    /// history nor a list of events.
    #[must_use]
    pub fn replaces_its_rows(&self, contract: &LakehouseTableContract) -> bool {
        self.period_column().is_none() && !keeps_events(contract)
    }

    /// The column an edition is one period of (`row_key.period_column`), when it is.
    #[must_use]
    pub fn period_column(&self) -> Option<&str> {
        self.entry["row_key"]["period_column"].as_str()
    }

    /// The provider key's columns; `None` for a row keyed by its own SHA-256.
    fn key_columns(&self) -> anyhow::Result<Option<Vec<String>>> {
        let rule = &self.entry["row_key"];
        Ok(match text(&rule["kind"], "row_key.kind")? {
            "sha256_of_row" => None,
            "columns" => Some(texts(&rule["columns"], "row_key.columns")?),
            other => bail!("{}: unknown row_key kind {other:?}", self.slug),
        })
    }

    /// What a change is: the row (kept whole, or the columns its SQL made) and its link (a re-link
    /// that moves a PNU is a change).
    ///
    /// # Errors
    /// The contract names a link this load does not know, or `silver_columns` is not a map of SQL.
    pub fn content_columns(
        &self,
        contract: &LakehouseTableContract,
    ) -> anyhow::Result<Vec<String>> {
        let mut columns = self.silver_columns()?.map_or_else(
            || vec!["provider_fields_json".to_owned()],
            |made| made.into_iter().map(|(name, _)| name).collect(),
        );
        columns.extend(
            self.link_columns(contract)?
                .iter()
                .map(|&column| column.to_owned()),
        );
        Ok(columns)
    }

    /// The table's columns the link writes: the link's own, and how many parcels an address matched
    /// when the table keeps that (`pnu_candidate_count`).
    ///
    /// # Errors
    /// The contract names a link this load does not know.
    pub fn link_columns(
        &self,
        contract: &LakehouseTableContract,
    ) -> anyhow::Result<Vec<&'static str>> {
        let link = self.place_link()?;
        let mut columns = link.columns().to_vec();
        if link.parcel()
            && contract
                .columns
                .iter()
                .any(|column| column.name == CANDIDATE_COUNT)
        {
            columns.push(CANDIDATE_COUNT);
        }
        Ok(columns)
    }

    /// The columns the file's SQL makes of its header cells (`silver_columns`: a column's name and
    /// its `DuckDB` expression over the header's names), for a table that keeps the provider's
    /// columns typed; `None` for a table that keeps the row whole.
    ///
    /// # Errors
    /// `silver_columns` is not a map of SQL texts.
    pub fn silver_columns(&self) -> anyhow::Result<Option<Vec<(String, String)>>> {
        self.columns_by_sql("silver_columns")
    }

    /// The columns a row kept whole has beside the header's, each an expression over the header's
    /// names and [`file_values`] (`made_columns`): what the file does not say itself (its year), or
    /// says in parts (an earlier layout's lot number).
    fn made_columns(&self) -> anyhow::Result<Vec<(String, String)>> {
        Ok(self.columns_by_sql("made_columns")?.unwrap_or_default())
    }

    fn columns_by_sql(&self, map: &str) -> anyhow::Result<Option<Vec<(String, String)>>> {
        let Some(made) = self.entry.get(map) else {
            return Ok(None);
        };
        made.as_object()
            .with_context(|| format!("{}: {map} is not a map", self.slug))?
            .iter()
            // A `$comment` documents the map; it is no column.
            .filter(|(name, _)| !name.starts_with('$'))
            .map(|(name, sql)| Ok((name.clone(), text(sql, map)?.to_owned())))
            .collect::<anyhow::Result<Vec<_>>>()
            .map(Some)
    }

    /// The SQL of the value `name` names in a row of the file's table: a column its SQL made, or a
    /// field of the row kept whole.
    fn cell(&self, name: &str) -> anyhow::Result<String> {
        if self.entry.get("silver_columns").is_some() {
            quoted(name)
        } else {
            field(name)
        }
    }

    /// Whether a CSV row shorter than the header reads as empty cells (`short_rows`:
    /// `read_as_empty_cells`, as the registered factories' Spark job read them); otherwise it is
    /// refused. A longer row is always refused.
    /// The delimiter of a part read with no quoting (`quoting: none`); `None` for the CSV reader.
    fn split_by(&self) -> anyhow::Result<Option<String>> {
        let spec = self.spec()?;
        Ok(match spec.get("quoting").map(Value::as_str) {
            None => None,
            Some(Some("none")) => Some(text(&spec["delimiter"], "delimiter")?.to_owned()),
            Some(other) => bail!("{}: unknown quoting {other:?}", self.slug),
        })
    }

    /// Whether a row the part repeats exactly (its cells stripped) is kept once, at its first line,
    /// with `duplicate_count` (`fold_duplicates`).
    fn folds_duplicates(&self) -> anyhow::Result<bool> {
        Ok(self.spec()?["fold_duplicates"].as_bool().unwrap_or(false))
    }

    /// The edition id's `DuckDB` expression (`snapshot_id`), over the file's values
    /// ([`file_values`]).
    #[must_use]
    pub fn snapshot_sql(&self) -> Option<&str> {
        self.entry["snapshot_id"].as_str()
    }

    /// An object of the source this load records with no rows: a file kept beside the data as evidence
    /// (`recorded_without_rows`), such as the provider's table definition, or an earlier edition of a file whose
    /// editions take each other's place, which landed after the newer ones and would put its old rows over theirs.
    ///
    /// # Errors
    /// The pattern is no regular expression.
    pub fn recorded_without_rows(
        &self,
        contract: &LakehouseTableContract,
        planned: &PlannedFile,
    ) -> anyhow::Result<bool> {
        if planned.ledger["earlier_edition"] == true && self.replaces_its_rows(contract) {
            return Ok(true);
        }
        self.entry["recorded_without_rows"]
            .as_str()
            .map_or(Ok(false), |pattern| {
                Ok(regex::Regex::new(pattern)?.is_match(&planned.object_key))
            })
    }

    /// Refuses a planned file whose bytes are not the SHA-256 its content-addressed key names
    /// (`bronze_key.pattern`'s `sha256` group), when the entry names the pattern.
    ///
    /// # Errors
    /// The key is not the pattern's, or the bytes are another file's.
    pub fn check_bronze_key(&self, planned: &PlannedFile) -> anyhow::Result<()> {
        let Some(pattern) = self.entry["bronze_key"]["pattern"].as_str() else {
            return Ok(());
        };
        let named = regex::Regex::new(pattern)?
            .captures(&planned.object_key)
            .and_then(|found| found.name("sha256"))
            .map(|checksum| checksum.as_str().to_owned())
            .with_context(|| {
                format!(
                    "{:?} is not a content-addressed key of {}",
                    planned.object_key, self.slug
                )
            })?;
        let digest = Sha256::digest(std::fs::read(&planned.path)?).iter().fold(
            String::new(),
            |mut hex, byte| {
                use std::fmt::Write as _;
                // Writing to a String cannot fail.
                let _ = write!(hex, "{byte:02x}");
                hex
            },
        );
        ensure!(
            digest == named,
            "{} does not name the bytes the plan fetched",
            planned.object_key
        );
        Ok(())
    }

    fn short_rows_read_as_empty(&self) -> anyhow::Result<bool> {
        Ok(match self.spec()?.get("short_rows").map(Value::as_str) {
            None => false,
            Some(Some("read_as_empty_cells")) => true,
            Some(other) => bail!("{}: unknown short_rows {other:?}", self.slug),
        })
    }

    /// Refuses an edition shrunk past the gate's share of `previous` current rows (none for a table
    /// with no current row).
    ///
    /// # Errors
    /// The edition shrank past its bound, or the list does not name the table for the gate.
    pub fn check_bounds(&self, rows: u64, previous: u64) -> anyhow::Result<()> {
        // The gates list the data.go.kr files only; a Bronze file of another source has none.
        if self.entry.get("bronze_source").is_some() || self.entry.get("bronze_sources").is_some() {
            return Ok(());
        }
        check_edition_size(&self.slug, &self.table, rows, previous)
    }
}

/// The acceptance gate an edition's shrink from the rows the table holds is judged by.
pub const SHRINK_GATE: &str = "data_go_kr_file_shrink";

/// Refuses an edition of the file `slug` (Silver table `table`) shrunk past the gate's share of
/// `previous` rows (no shrink is judged when `previous` is 0). The file data and registered factory
/// loads both judge their editions here and report every verdict, with the edition's rows, as the
/// table's check of the gate (`pipes::gate_verdict`).
///
/// # Errors
/// The edition shrank past its bound, or the list does not name the table for the gate.
#[allow(clippy::cast_precision_loss)] // row counts far below 2^52
pub(crate) fn check_edition_size(
    slug: &str,
    table: &str,
    rows: u64,
    previous: u64,
) -> anyhow::Result<()> {
    let bound = acceptance_gates::threshold(SHRINK_GATE, "shrink_share")?;
    let shrunk = if previous > 0 {
        (previous as f64 - rows as f64) / previous as f64
    } else {
        0.0
    };
    let kept = bound.admits(shrunk);
    pipes::gate_verdict(
        SHRINK_GATE,
        table,
        kept,
        [
            ("file".to_owned(), json!(slug)),
            ("rows".to_owned(), json!(rows)),
            ("previous_rows".to_owned(), json!(previous)),
            ("shrink_share".to_owned(), json!(shrunk)),
            ("bound".to_owned(), json!(bound.to_string())),
        ],
    )?;
    ensure!(
        kept,
        "{slug}: {rows} rows shrank past the {previous} rows before it (the acceptance gate \
         {SHRINK_GATE} admits a shrink {bound})"
    );
    Ok(())
}

/// One Bronze file a plan fetched.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlannedFile {
    /// Its key in the lakehouse bucket: the batch identity the table records.
    pub object_key: String,
    /// The dataset it is an edition of.
    pub slug: String,
    /// Where the plan put it.
    pub path: PathBuf,
    /// Its object in the plan: the ledger's `provider_updated_at` and `collected_at` among them.
    pub ledger: Value,
}

impl PlannedFile {
    /// The edition id: the Bronze leaf without its extension (the dataset and its bytes' SHA-256; the dataset and the portal file id for the editions landed before it).
    #[must_use]
    pub fn snapshot_id(&self) -> &str {
        let leaf = self
            .object_key
            .rsplit_once('/')
            .map_or(self.object_key.as_str(), |(_, leaf)| leaf);
        leaf.rsplit_once('.').map_or(leaf, |(stem, _)| stem)
    }
}

/// Every file the plans in `plan_dirs` fetched, in plan order (each plan's oldest first).
///
/// # Errors
/// Refuses another plan format, and a file of a source this load does not read.
pub fn planned_files(
    plan_dirs: &[PathBuf],
    source: &FileDataSource,
) -> anyhow::Result<Vec<PlannedFile>> {
    let mut files = Vec::new();
    for plan_dir in plan_dirs {
        let plan: Value = serde_json::from_slice(
            &std::fs::read(plan_dir.join("plan.json"))
                .with_context(|| format!("cannot read the plan in {}", plan_dir.display()))?,
        )?;
        ensure!(
            plan["schema_version"] == PLAN_SCHEMA,
            "{}: not a {PLAN_SCHEMA} plan",
            plan_dir.display()
        );
        for item in plan["objects"]
            .as_array()
            .context("the plan lists no objects")?
        {
            let key = item["object_key"]
                .as_str()
                .context("a planned object has no key")?;
            let found = item["source_slug"].as_str().unwrap_or_default();
            let mut reading = None;
            for file in &source.files {
                if file.source_slugs()?.iter().any(|slug| slug == found) {
                    reading = Some(file);
                    break;
                }
            }
            let file = reading
                .with_context(|| format!("{key}: {found} is not a source this load reads"))?;
            let local = item["local_path"]
                .as_str()
                .context("a planned object has no local path")?;
            ensure!(
                !local.starts_with('/') && !local.split('/').any(|part| part == ".."),
                "{key}: the local path {local:?} leaves the plan directory"
            );
            files.push(PlannedFile {
                object_key: key.to_owned(),
                slug: file.slug.clone(),
                path: plan_dir.join(local),
                ledger: item.clone(),
            });
        }
    }
    Ok(files)
}

// --- reading -------------------------------------------------------------------------------------

mod read;
pub use read::{file_values, newest_period_rows, read_file, snapshot_of};

mod lines;
pub use lines::{changed, changed_relation, stage_lines, RelationRows, LINES};
pub(crate) use read::member_name;

/// The id of the edition at `path`.
///
/// For a table of editions read newest first, what the zip's data member is named by (the first
/// group the member pattern captures, the provider's 기준일), since the newest edition is the one
/// whose id orders last; otherwise the Bronze leaf ([`PlannedFile::snapshot_id`]).
///
/// # Errors
/// A table of editions whose file is not a zip whose member pattern captures the id, or whose
/// matching members name different ids.
pub fn edition_id(
    file: &FileEntry,
    contract: &LakehouseTableContract,
    planned: &PlannedFile,
) -> anyhow::Result<String> {
    if !keeps_editions(contract) {
        return Ok(planned.snapshot_id().to_owned());
    }
    let slug = &file.slug;
    ensure!(
        file.format()? == "zip",
        "{slug}: a table of editions names its edition by its zip member"
    );
    let pattern = regex::Regex::new(text(
        &file.entry["member"]["name_pattern"],
        "member.name_pattern",
    )?)?;
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&planned.path)?)?;
    let mut ids = std::collections::BTreeSet::new();
    for index in 0..archive.len() {
        let name = member_name(&archive.by_index(index)?)?;
        if let Some(found) = pattern.captures(&name) {
            ids.insert(
                found
                    .get(1)
                    .with_context(|| format!("{slug}: the member pattern captures no edition id"))?
                    .as_str()
                    .to_owned(),
            );
        }
    }
    ensure!(
        ids.len() == 1,
        "{slug}: expected the members to name one edition, found {ids:?}"
    );
    ids.pop_first().context("one edition id")
}

pub(crate) fn count(stage: &DuckDbParquetStage, query: &str) -> anyhow::Result<u64> {
    let value: i64 =
        stage
            .connection()
            .query_row(&format!("SELECT count(*) FROM {query}"), [], |row| {
                row.get(0)
            })?;
    Ok(u64::try_from(value)?)
}

/// The cells of a row's list `c`, each under its header name.
fn named_cells(header: &[String]) -> anyhow::Result<String> {
    Ok(header
        .iter()
        .enumerate()
        .map(|(index, title)| Ok(format!("c[{}] AS {}", index + 1, quoted(title)?)))
        .collect::<anyhow::Result<Vec<_>>>()?
        .join(", "))
}

/// The rows of `file_rows` with their cells as the list `c`: the header's, then the `made` columns'.
fn rows_with(header: &[String], made: &[(String, String)]) -> anyhow::Result<String> {
    let rows =
        "SELECT _row, source_line_number, from_json(cells, '[\"VARCHAR\"]') AS c FROM file_rows";
    if made.is_empty() {
        return Ok(rows.to_owned());
    }
    let values = made
        .iter()
        .map(|(_, sql)| format!("({sql})::VARCHAR"))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "SELECT _row, source_line_number, c || [{values}] AS c FROM (SELECT *, {} FROM ({rows}))",
        named_cells(header)?
    ))
}

/// `file_keyed(_row, row_key, provider_fields_json, source_line_number)` of `file_rows`, or, for a
/// file that declares `silver_columns`, `file_keyed(_row, source_line_number, <each column>)`.
///
/// # Errors
/// A provider key is empty or repeats, the key names a column the header lacks, a made column has no
/// value, or `DuckDB` fails.
pub fn keyed(stage: &DuckDbParquetStage, file: &FileEntry) -> anyhow::Result<()> {
    let mut header = file.header()?;
    if let Some(made) = file.silver_columns()? {
        let cells = named_cells(&header)?;
        let columns = made
            .iter()
            .map(|(name, sql)| Ok(format!("{sql} AS {}", quoted(name)?)))
            .collect::<anyhow::Result<Vec<_>>>()?
            .join(", ");
        // A row the part repeats exactly (its cells stripped) is kept once, at its first line.
        let (rows, counted) = if file.folds_duplicates()? {
            (
                "(SELECT min(_row) AS _row, min(source_line_number) AS source_line_number, \
                 CAST(count(*) AS INTEGER) AS duplicate_count, arg_min(cells, _row) AS cells FROM \
                 (SELECT *, list_transform(from_json(cells, '[\"VARCHAR\"]'), lambda c: trim(c, py_ws())) AS same \
                 FROM file_rows) GROUP BY same)",
                ", duplicate_count",
            )
        } else {
            ("file_rows", "")
        };
        return stage
            .connection()
            .execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE file_keyed AS SELECT _row, source_line_number, {columns} FROM (\
                 SELECT _row, source_line_number{counted}, {cells} FROM (\
                 SELECT _row, source_line_number{counted}, from_json(cells, '[\"VARCHAR\"]') AS c FROM {rows}))"
            ))
            .with_context(|| format!("DuckDB failed to make the columns of {}", file.slug));
    }
    let made = file.made_columns()?;
    let rows = rows_with(&header, &made)?;
    header.extend(made.iter().map(|(name, _)| name.clone()));
    let cell = |name: &str| -> anyhow::Result<String> {
        let at = header
            .iter()
            .position(|title| title == name)
            .with_context(|| format!("{}: the header has no {name}", file.slug))?;
        Ok(format!("c[{}]", at + 1))
    };
    let key_columns = file.key_columns()?;
    let key = match &key_columns {
        None => format!("sha256(array_to_string(c, chr({})))", u32::from(SEPARATOR)),
        Some(columns) => format!(
            "concat_ws(chr({}), {})",
            u32::from(SEPARATOR),
            columns
                .iter()
                .map(|column| cell(column))
                .collect::<anyhow::Result<Vec<_>>>()?
                .join(", ")
        ),
    };
    // Spark's to_json of a struct of strings: the names in order, each value as Jackson writes a
    // string. DuckDB's to_json writes a string the same way (the short escapes, then \u00XX).
    let fields = header
        .iter()
        .enumerate()
        .map(|(index, title)| {
            Ok(format!(
                "{} || CAST(to_json(c[{}]) AS VARCHAR)",
                literal(&format!("{}:", serde_json::to_string(title)?)),
                index + 1
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?
        .join(", ");
    stage
        .connection()
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE file_keyed AS \
             SELECT _row, {key} AS row_key, '{{' || concat_ws(',', {fields}) || '}}' AS provider_fields_json, source_line_number \
             FROM ({rows})"
        ))
        .with_context(|| format!("DuckDB failed to key the rows of {}", file.slug))?;
    for (name, _) in &made {
        ensure!(
            count(stage, &format!("file_keyed WHERE {} IS NULL", field(name)?))? == 0,
            "{}: a row has no {name}: neither the file nor its ledger row says it",
            file.slug
        );
    }
    if let Some(columns) = key_columns {
        ensure!(
            count(stage, "file_keyed WHERE row_key = ''")? == 0,
            "{}: a row has an empty provider key {columns:?}",
            file.slug
        );
        ensure!(
            count(stage, "(SELECT DISTINCT row_key FROM file_keyed)")?
                == count(stage, "file_keyed")?,
            "{}: the provider key {columns:?} repeats",
            file.slug
        );
    }
    Ok(())
}

/// The field `name` of a row's `provider_fields_json`.
fn field(name: &str) -> anyhow::Result<String> {
    ensure!(
        !name.contains(['"', '\\', '\'']),
        "the column name {name:?} holds a quote"
    );
    Ok(format!(
        "json_extract_string(provider_fields_json, '$.\"{name}\"')"
    ))
}

/// An edition's row is one file line: a load holding a line twice (`registered_factory`, 2026-12-20) counts it once.
const ONE_LINE_ONCE: &str = " QUALIFY row_number() OVER (PARTITION BY source_snapshot_id, source_record_id, source_line_number) = 1";

/// The table's current rows as `file_current` (every column of the contract).
///
/// They come from `compared_with`, the pass's relation: the head and the rows the editions before
/// this one in the pass added (`silver_load_pass::PassRows::current`). For a file that
/// is one period, only the rows of the periods `file_keyed` holds. A table of editions has the rows of
/// its newest edition (the edition is chosen over every row; `filter` only keeps rows of it).
///
/// # Errors
/// The table keeps neither versions per key nor editions read newest first, or `DuckDB` fails the
/// read.
// `{name}` is a placeholder of the SQL text, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
pub fn current(
    stage: &DuckDbParquetStage,
    file: &FileEntry,
    contract: &LakehouseTableContract,
    compared_with: &str,
    filter: &str,
) -> anyhow::Result<u64> {
    let names = column_names(contract);
    let columns = names.join(", ");
    let connection = stage.connection();
    let query = match contract.current_rows_sql_template() {
        Some(template) => template
            .replace("{columns}", &columns)
            .replace("{source}", compared_with)
            .replace("{filter}", "TRUE"),
        // Every row of a table of events is current.
        None if keeps_events(contract) => format!("SELECT {columns} FROM {compared_with}"),
        None => contract
            .newest_edition_sql(compared_with, &names, "TRUE")
            .map(|newest| format!("SELECT * FROM ({newest}) e{ONE_LINE_ONCE}"))
            .with_context(|| {
                format!(
                    "{} keeps neither versions per key, nor editions read newest first, nor events",
                    contract.table_name
                )
            })?,
    };
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE file_current AS SELECT * FROM ({query}) c WHERE {filter}"
        ))
        .with_context(|| format!("DuckDB failed to read the current rows of {}", file.slug))?;
    count(stage, "file_current")
}

/// The filter of [`current`] for an edition: the periods the edition holds, or every row.
///
/// # Errors
/// The period column's name holds a quote.
pub fn edition_filter(file: &FileEntry) -> anyhow::Result<String> {
    Ok(match file.period_column() {
        // One period per edition: earlier periods are history, not keys this edition dropped.
        Some(period) => format!(
            "{0} IN (SELECT DISTINCT {0} FROM file_keyed)",
            file.cell(period)?
        ),
        None => "TRUE".to_owned(),
    })
}

pub(crate) fn column_names(contract: &LakehouseTableContract) -> Vec<&'static str> {
    contract.columns.iter().map(|column| column.name).collect()
}

/// What the parcel links read: the pins of the run and the register titles' contract.
#[derive(Clone, Copy, Debug)]
pub struct PlaceInputs<'a> {
    /// The snapshots the place-identity inputs are read at.
    pub pins: &'a PlacePins,
    /// `silver.building_register_title`.
    pub title_contract: &'a LakehouseTableContract,
}

/// The address link: one offer per row of its address columns, placed on the served parcels.
///
/// Returns the statement that makes `file_link` of the placed rows.
fn address_link(
    stage: &DuckDbParquetStage,
    file: &FileEntry,
    input: &str,
    place: PlaceInputs<'_>,
) -> anyhow::Result<String> {
    let rule = &file.entry["place_link"];
    let columns = match rule["address_columns"].as_array() {
        Some(_) => texts(&rule["address_columns"], "place_link.address_columns")?,
        None => vec![text(&rule["address_column"], "place_link.address_column")?.to_owned()],
    };
    let cells = columns
        .iter()
        .map(|column| file.cell(column))
        .collect::<anyhow::Result<Vec<_>>>()?;
    place_identity_stage::place_addresses(stage, input, &cells, place.pins, place.title_contract)
        .with_context(|| format!("{}: the address link", file.slug))?;
    Ok("CREATE OR REPLACE TEMP TABLE file_link AS \
     SELECT a._row, a.pnu, a.pnu_basis, a.reason AS pnu_unresolved_reason, a.register_pnu, \
            coalesce(f.legal_dong_code, left(a.pnu, 10)) AS legal_dong_code, \
            a.candidate_count AS pnu_candidate_count \
     FROM place_address_result a JOIN place_address_offers f USING (_row)"
        .to_owned())
}

/// `file_link(_row, <the link columns>)` of the rows of `input`, by the file's `place_link`.
///
/// `input` holds `_row` and `provider_fields_json`. The place-identity reference tables are on the
/// stage (`place_identity_stage::load_reference`) for every link a code change can move. `place` is
/// `None` when the run pinned no place inputs, as a job whose files link no place does.
///
/// # Errors
/// The contract's link names no column, a link that places rows has no `place`, or `DuckDB` fails.
pub fn link(
    stage: &DuckDbParquetStage,
    file: &FileEntry,
    input: &str,
    place: Option<PlaceInputs<'_>>,
) -> anyhow::Result<()> {
    let rule = &file.entry["place_link"];
    let placed = || {
        place.with_context(|| {
            format!(
                "{} links a place, but the run pinned no place inputs",
                file.slug
            )
        })
    };
    let connection = stage.connection();
    let sql = match file.place_link()? {
        PlaceLink::Unlinked => {
            // A column the table does not name, so `l.* EXCLUDE (_row)` stays a list.
            format!("CREATE OR REPLACE TEMP TABLE file_link AS SELECT _row, TRUE AS unlinked FROM {input}")
        }
        PlaceLink::AdmDongViaLinkage => format!(
            "CREATE OR REPLACE TEMP TABLE file_link AS SELECT _row, NULL::VARCHAR AS legal_dong_code, \
             {} AS administrative_dong_code, NULL::VARCHAR AS legal_dong_unresolved_reason FROM {input}",
            file.cell(text(&rule["code_column"], "place_link.code_column")?)?
        ),
        PlaceLink::IsTheBridge => format!(
            "CREATE OR REPLACE TEMP TABLE file_link AS SELECT _row, {} AS legal_dong_code, \
             {} AS administrative_dong_code, NULL::VARCHAR AS legal_dong_unresolved_reason FROM {input}",
            file.cell("법정동코드")?,
            file.cell("행정동코드")?
        ),
        PlaceLink::LegalDongByNames => {
            let names = texts(&rule["names"], "place_link.names")?
                .iter()
                .map(|name| file.cell(name))
                .collect::<anyhow::Result<Vec<_>>>()?
                .join(", ");
            // names_code: the words that say something; under two is no address; the first is the
            // 시도 (the longest prefix wins), the rest the 법정동's name.
            format!(
                "CREATE OR REPLACE TEMP TABLE file_link AS \
                 WITH n AS (SELECT _row, list_filter(list_transform([{names}], lambda w: trim(coalesce(w, ''), py_ws())), lambda w: w <> '') AS words FROM {input}), \
                 s AS (SELECT n._row, arg_max(p.sido, length(p.prefix)) AS sido FROM n JOIN place_sido_prefixes p \
                       ON len(n.words) >= 2 AND starts_with(n.words[1], p.prefix) GROUP BY n._row) \
                 SELECT n._row, d.code AS legal_dong_code, NULL::VARCHAR AS administrative_dong_code, \
                        CASE WHEN len(n.words) < 2 THEN 'no_address' WHEN s.sido IS NULL THEN 'unparsed' \
                             WHEN d.code IS NULL THEN 'no_legal_dong' END AS legal_dong_unresolved_reason \
                 FROM n LEFT JOIN s USING (_row) \
                 LEFT JOIN place_dongs d ON d.sido = s.sido AND d.place = place_hanja_first(array_to_string(n.words[2:], ' '))"
            )
        }
        PlaceLink::PlaceIdentity => {
            let code = file.cell(text(
                &rule["provider_pnu_column"],
                "place_link.provider_pnu_column",
            )?)?;
            // The provider's code is offered only when it is a PNU (`is_pnu`); never copied.
            connection.execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE place_rows AS \
                 SELECT _row, CASE WHEN is_pnu(code) THEN code END AS pnu, NULL::VARCHAR AS address \
                 FROM (SELECT _row, {code} AS code FROM {input})"
            ))?;
            place_identity_stage::offers(stage)?;
            let place = placed()?;
            place_identity_stage::read_served(stage, place.pins, place.title_contract)?;
            place_identity_stage::place_offered(stage)?;
            "CREATE OR REPLACE TEMP TABLE file_link AS \
             SELECT _row, pnu, CASE WHEN pnu IS NOT NULL THEN grade END AS pnu_basis, pnu_unresolved_reason, NULL::VARCHAR AS register_pnu, \
                    left(pnu, 10) AS legal_dong_code FROM place_code_result"
                .to_owned()
        }
        PlaceLink::AddressPnu => address_link(stage, file, input, placed()?)?,
    };
    connection
        .execute_batch(&sql)
        .with_context(|| format!("DuckDB failed to link the rows of {}", file.slug))
}

pub(crate) fn epoch(instant: DateTime<Utc>) -> String {
    format!("to_timestamp({})", instant.timestamp())
}

/// `, NULL::VARCHAR AS <removal column>` of a staged row, which is never a removal marker; nothing
/// for a table that keeps no markers.
fn unremoved(contract: &LakehouseTableContract) -> String {
    silver_changes::removal_column(contract)
        .map(|column| format!(", NULL::VARCHAR AS {column}"))
        .unwrap_or_default()
}

/// `file_staged`: the edition's rows (`file_keyed` and their `file_link`) as the table's columns,
/// under the edition id `snapshot_id` ([`edition_id`]).
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn staged_edition(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    planned: &PlannedFile,
    snapshot_id: &str,
    ingested_at: DateTime<Utc>,
) -> anyhow::Result<()> {
    stage
        .connection()
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE file_staged AS SELECT {columns} FROM (\
             SELECT k.* EXCLUDE (_row), l.* EXCLUDE (_row), {object} AS source_record_id, \
                    {snapshot} AS source_snapshot_id, {at} AS ingested_at_utc{unremoved} \
             FROM file_keyed k JOIN file_link l USING (_row))",
            columns = column_names(contract).join(", "),
            object = literal(&planned.object_key),
            snapshot = literal(snapshot_id),
            at = epoch(ingested_at),
            unremoved = unremoved(contract),
        ))
        .with_context(|| format!("DuckDB failed to stage {}", planned.object_key))
}

/// What a comparison appends.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Changes {
    /// Rows to append: every row of a new or changed key, and the removal markers.
    pub appended: u64,
    /// Of them, removal markers.
    pub removed: u64,
}

/// `file_changes`: what `file_staged` appends against `file_current` (`changes.sql`).
///
/// The rows of every key that is new or whose rows differ, and one removal marker per key with
/// current rows and none staged. A marker carries `source_snapshot_id` and this run's instant. A
/// table of editions appends the staged edition whole ([`keeps_editions`]): an edition has no key
/// to compare, and a reader takes the newest one.
///
/// # Errors
/// Returns a `DuckDB` failure.
// `{name}` is a placeholder of the SQL text, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
pub fn changes(
    stage: &DuckDbParquetStage,
    file: &FileEntry,
    contract: &LakehouseTableContract,
    source_snapshot_id: &str,
    ingested_at: DateTime<Utc>,
) -> anyhow::Result<Changes> {
    let columns = column_names(contract);
    if keeps_editions(contract) {
        stage
            .connection()
            .execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE file_changes AS SELECT {} FROM file_staged",
                columns.join(", ")
            ))
            .with_context(|| format!("DuckDB failed to stage the edition of {}", file.slug))?;
        return Ok(Changes {
            appended: count(stage, "file_changes")?,
            removed: 0,
        });
    }
    if keeps_events(contract) {
        let same = file
            .key_columns()?
            .with_context(|| {
                format!(
                    "{}: a table of events names its event's columns (row_key)",
                    file.slug
                )
            })?
            .iter()
            .map(|column| Ok(format!("h.{0} IS NOT DISTINCT FROM s.{0}", quoted(column)?)))
            .collect::<anyhow::Result<Vec<_>>>()?
            .join(" AND ");
        stage
            .connection()
            .execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE file_changes AS SELECT {} FROM file_staged s \
                 WHERE NOT EXISTS (SELECT 1 FROM file_current h WHERE {same})",
                columns.join(", ")
            ))
            .with_context(|| format!("DuckDB failed to compare the events of {}", file.slug))?;
        return Ok(Changes {
            appended: count(stage, "file_changes")?,
            removed: 0,
        });
    }
    let content = file.content_columns(contract)?;
    let removal = silver_changes::removal_column(contract);
    let markers = columns
        .iter()
        .map(|column| match *column {
            name if removal == Some(name) => format!("'{REMOVED}' AS {name}"),
            "source_snapshot_id" => {
                format!("{} AS source_snapshot_id", literal(source_snapshot_id))
            }
            "ingested_at_utc" => format!("{} AS ingested_at_utc", epoch(ingested_at)),
            other => format!("c.{other}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let same = content
        .iter()
        .map(|column| format!("c.{column} IS NOT DISTINCT FROM s.{column}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    stage
        .connection()
        .execute_batch(
            &CHANGES_SQL
                .replace("{content}", &content.join(", "))
                .replace("{same}", &same)
                .replace(
                    "{content_order}",
                    &content
                        .iter()
                        .map(|column| format!("c.{column}"))
                        .collect::<Vec<_>>()
                        .join(", "),
                )
                .replace("{columns}", &columns.join(", "))
                .replace("{marker_columns}", &markers),
        )
        .with_context(|| format!("DuckDB failed to compare the rows of {}", file.slug))?;
    Ok(Changes {
        appended: count(stage, "file_changes")?,
        removed: count(
            stage,
            &format!("file_changes WHERE {}", silver_changes::removed(contract)),
        )?,
    })
}

/// How the rows of `file_staged` were linked to a parcel: rows per step (`pnu_basis`, `unresolved` for
/// none) and, of the unresolved rows, rows per reason. Empty for an area link.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn link_breakdown(
    stage: &DuckDbParquetStage,
    link: PlaceLink,
) -> anyhow::Result<(
    std::collections::BTreeMap<String, u64>,
    std::collections::BTreeMap<String, u64>,
)> {
    let counts =
        |column: &str, filter: &str| -> anyhow::Result<std::collections::BTreeMap<String, u64>> {
            let mut found = stage.connection().prepare(&format!(
                "SELECT {column}, count(*) FROM file_staged WHERE {filter} GROUP BY 1 ORDER BY 1"
            ))?;
            let rows = found
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows.into_iter()
                .map(|(name, rows)| Ok((name, u64::try_from(rows)?)))
                .collect()
        };
    if !link.parcel() {
        return Ok(Default::default());
    }
    Ok((
        counts("coalesce(nullif(pnu_basis, ''), 'unresolved')", "TRUE")?,
        counts(
            "pnu_unresolved_reason",
            "pnu IS NULL AND coalesce(pnu_unresolved_reason, '') <> ''",
        )?,
    ))
}

/// How many rows of `file_staged` are linked (a parcel file's `pnu`, an area file's `legal_dong_code`).
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn linked(stage: &DuckDbParquetStage, link: PlaceLink) -> anyhow::Result<u64> {
    let column = if link.parcel() {
        "pnu"
    } else {
        "legal_dong_code"
    };
    count(stage, &format!("file_staged WHERE {column} IS NOT NULL"))
}

// --- following code changes ----------------------------------------------------------------------

/// The record of one linking against a change-table snapshot by the resolver's present rule; the
/// instant orders the records (snapshot ids are not ordered).
#[must_use]
pub fn follow_record(snapshot: i64, at: DateTime<Utc>) -> String {
    format!(
        "follow:{CODE_CHANGE_TABLE}@{snapshot}@{}@{}",
        at.format("%Y%m%dT%H%M%SZ"),
        place_identity_stage::CODE_VERSION
    )
}

/// The change-table snapshot a table's links were last made against, from its commit records.
///
/// `None` also when another version of the resolver's rule made them: a rule that reads more places the
/// rows already loaded too, so every row is linked again.
#[must_use]
pub fn last_followed<'a>(recorded: impl IntoIterator<Item = &'a str>) -> Option<i64> {
    let prefix = format!("follow:{CODE_CHANGE_TABLE}@");
    recorded
        .into_iter()
        .filter_map(|key| {
            let (snapshot, rest) = key.strip_prefix(&prefix)?.split_once('@')?;
            let (at, rule) = rest.split_once('@').unwrap_or((rest, ""));
            let digits =
                |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
            let stamped = at.len() == 16
                && digits(&at[..8])
                && at.as_bytes()[8] == b'T'
                && digits(&at[9..15])
                && at.as_bytes()[15] == b'Z';
            if !(digits(snapshot) && stamped) {
                return None;
            }
            Some((at, snapshot.parse::<i64>().ok()?, rule))
        })
        .max()
        .filter(|(_, _, rule)| *rule == place_identity_stage::CODE_VERSION)
        .map(|(_, snapshot, _)| snapshot)
}

/// `file_prefixes(prefix)`: the PNU prefixes a change of the code change table can reach.
///
/// The prefix under both codes of every row that differs between the two snapshots (by kind, codes
/// and level). Returns how many, or `None` when the earlier snapshot can no longer be read (then
/// every row is linked again).
///
/// # Errors
/// `DuckDB` fails to read the change table at `after`.
pub fn changed_prefixes(
    stage: &DuckDbParquetStage,
    before: i64,
    after: i64,
) -> anyhow::Result<Option<u64>> {
    let read = |name: &str, snapshot: i64| -> anyhow::Result<()> {
        let pinned = crate::duckdb_parquet_stage::table_at(
            CODE_CHANGE_TABLE.as_str(),
            lakehouse_infrastructure::SnapshotPin::unkept(
                snapshot,
                "a link snapshot that has expired is a full re-link, never a skipped one",
            ),
        )?;
        stage.connection().execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {name} AS \
             SELECT DISTINCT coalesce(CAST(kind AS VARCHAR), '') AS kind, coalesce(old_code, '') AS old_code, \
                    coalesce(new_code, '') AS new_code, coalesce(CAST(level AS VARCHAR), '') AS level \
             FROM {pinned}"
        ))?;
        Ok(())
    };
    read("file_changes_after", after).context("DuckDB failed to read the code change table")?;
    if let Err(error) = read("file_changes_before", before) {
        // An expired snapshot is a full re-link, never a skipped one.
        tracing::warn!(
            before,
            %error,
            "the code change table's earlier snapshot is unreadable; linking every row again"
        );
        return Ok(None);
    }
    let moved = crate::row_fold::changed_keys_sql(
        &["kind", "old_code", "new_code", "level"],
        "file_changes_before",
        "file_changes_after",
    );
    stage.connection().execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE file_prefixes AS
         WITH moved AS ({moved}),
              codes AS (SELECT old_code AS code FROM moved WHERE length(old_code) = 10
                        UNION SELECT new_code FROM moved WHERE length(new_code) = 10)
         SELECT DISTINCT left(code, CASE WHEN substr(code, 3) = '00000000' THEN 2 WHEN substr(code, 6) = '00000' THEN 5
                                         WHEN substr(code, 9) = '00' THEN 8 ELSE 10 END) AS prefix
         FROM codes"
    ))?;
    count(stage, "file_prefixes").map(Some)
}

/// The one rule of which rows a 법정동 code change can move.
///
/// Read by the file loads' [`current`] and the court auction load's search tables: the rows under
/// a changed code (`file_prefixes`) or not linked at all (a parcel link without its PNU, an area
/// link without its code); every row when the prefixes are unknown.
#[must_use]
pub fn affected_filter(link: PlaceLink, prefixes_known: bool) -> String {
    if !prefixes_known {
        return "TRUE".to_owned();
    }
    let under = |column: &str| {
        format!("EXISTS (SELECT 1 FROM file_prefixes p WHERE starts_with(c.{column}, p.prefix))")
    };
    if link.parcel() {
        format!(
            "c.pnu IS NULL OR {} OR {}",
            under("legal_dong_code"),
            under("pnu")
        )
    } else {
        format!("c.legal_dong_code IS NULL OR {}", under("legal_dong_code"))
    }
}

/// What [`current`] reads for a follow.
///
/// A code change can move the rows `affected` keeps ([`affected_filter`]): those rows of a table
/// of versions per key, the whole newest edition of a table of editions (which a moved link appends
/// again whole).
#[must_use]
pub const fn follow_read<'a>(contract: &LakehouseTableContract, affected: &'a str) -> &'a str {
    if keeps_editions(contract) {
        "TRUE"
    } else {
        affected
    }
}

/// `file_staged`: the rows of `file_current` that `affected` keeps, linked again.
///
/// The rows ([`affected_filter`]) go through `file_follow_in`, then [`link`], with this run's
/// instant. For a table of editions it is the edition once more, every row at this run's instant
/// and the moved ones linked again, when any link moved, else nothing.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn relinked(
    stage: &DuckDbParquetStage,
    file: &FileEntry,
    contract: &LakehouseTableContract,
    affected: &str,
    place: Option<PlaceInputs<'_>>,
    ingested_at: DateTime<Utc>,
) -> anyhow::Result<()> {
    let connection = stage.connection();
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE file_follow_in AS SELECT row_number() OVER () AS _row, c.* FROM file_current c WHERE {affected}",
    ))?;
    link(stage, file, "file_follow_in", place)?;
    // The link's columns, the instant and the removal column are this run's.
    let links = file.link_columns(contract)?;
    let mut replaced = links.clone();
    replaced.push("ingested_at_utc");
    replaced.extend(silver_changes::removal_column(contract));
    let columns = column_names(contract).join(", ");
    let at = epoch(ingested_at);
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE file_staged AS SELECT {columns} FROM (\
             SELECT i.* EXCLUDE (_row, {replaced}), l.* EXCLUDE (_row), \
                    {at} AS ingested_at_utc{unremoved} \
             FROM file_follow_in i JOIN file_link l USING (_row))",
            replaced = replaced.join(", "),
            unremoved = unremoved(contract),
        ))
        .with_context(|| format!("DuckDB failed to link the rows of {} again", file.slug))?;
    if !keeps_editions(contract) {
        return Ok(());
    }
    // An edition is read whole: the moved rows, then every other row of it as it was.
    let differs = links
        .iter()
        .map(|column| format!("i.{column} IS DISTINCT FROM s.{column}"))
        .collect::<Vec<_>>()
        .join(" OR ");
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE file_moved AS SELECT s.* FROM file_staged s JOIN file_follow_in i \
               ON s.source_record_id = i.source_record_id AND s.source_line_number = i.source_line_number \
             WHERE {differs};
             CREATE OR REPLACE TEMP TABLE file_staged AS SELECT {columns} FROM file_moved WHERE false;"
        ))
        .with_context(|| format!("DuckDB failed to compare the links of {}", file.slug))?;
    if count(stage, "file_moved")? > 0 {
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE TEMP TABLE file_staged AS \
                 SELECT {columns} FROM (SELECT c.* REPLACE ({at} AS ingested_at_utc) FROM file_current c \
                   WHERE NOT EXISTS (SELECT 1 FROM file_moved m WHERE m.source_record_id = c.source_record_id \
                                     AND m.source_line_number = c.source_line_number)) \
                 UNION ALL SELECT {columns} FROM file_moved"
            ))
            .with_context(|| format!("DuckDB failed to stage the edition of {} again", file.slug))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
