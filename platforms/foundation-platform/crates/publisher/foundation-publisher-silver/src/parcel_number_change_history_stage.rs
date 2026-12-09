//! `VWorld` 필지고유번호변동연혁 (MK/30527) for `silver.parcel_number_change_history`, on `DuckDB`
//! (root ADR-0144 §4, ADR-0145, ADR-0559).
//!
//! It was the `load` command of the Spark job `vworld_parcel_number_change_history.py`. The
//! provider's official old PNU → new PNU record: one zip per 시도, each holding one `|`-delimited
//! UTF-8 text file. Its shape is read from `vworld-parcel-number-change-history.contract.json`; a
//! file whose header, member name or row width differs is refused whole and nothing of it is
//! loaded. A row whose date is no date, or whose PNU parts are not the contract's digits, is kept
//! and quarantined; more than the contract's share of such rows refuses the file.
//!
//! A file the provider uploads again repeats nearly every row the table already holds: only the
//! rows whose event the table does not hold yet are appended (compared null-safe), and the object
//! is recorded in the same commit even when none is (root ADR-0318).
//!
//! The stage's tables: `pnch_rows` (one object's rows as the table's columns) and `pnch_fresh`
//! (those the table does not hold).

use std::{collections::HashMap, io::Read as _, path::Path};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use foundation_publisher_core::{
    acceptance_gates::{self, Bound},
    pipes,
};
use lakehouse_domain::LakehouseTableContract;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{
    data_go_kr_file_data_stage::{column_names, count, epoch, literal, py_space},
    duckdb_parquet_stage::DuckDbParquetStage,
};

/// The table this load appends to.
pub const TABLE: &str = "silver.parcel_number_change_history";
/// The source contract, embedded: its `silver_load` is the AWS lane's plan.
pub const CONTRACT: &str = include_str!(
    "../../../../infra/lakehouse/contracts/vworld-parcel-number-change-history.contract.json"
);

/// The Bronze source the contract names (`bronze_source`, without `bronze/source=`).
///
/// # Errors
/// The contract names none.
pub fn bronze_slug() -> anyhow::Result<String> {
    let contract: Value = serde_json::from_str(CONTRACT)?;
    contract["bronze_source"]
        .as_str()
        .and_then(|source| source.strip_prefix("bronze/source="))
        .map(str::to_owned)
        .context("the contract names no bronze_source under bronze/source=")
}
/// What a row says, as opposed to where in which upload it was read: a row the table holds with
/// these values is not appended again (root ADR-0318).
const EVENT_COLUMNS: [&str; 9] = [
    "old_pnu",
    "new_pnu",
    "is_dong_level",
    "reason_code",
    "changed_on",
    "changed_on_raw",
    "quarantine_reason",
    "source_sigungu_code",
    "source_region_code",
];

/// The acceptance gate a province file is judged by (`acceptance-gates.contract.json`, root ADR-0647).
pub const FILE_GATE: &str = "parcel_number_change_history_file";

/// The source contract's parts this load reads.
#[derive(Clone, Debug)]
pub struct HistorySource {
    member: regex::Regex,
    region_group: usize,
    encoding: String,
    delimiter: String,
    header: Vec<String>,
    old_parts: Vec<String>,
    new_parts: Vec<String>,
    widths: Vec<usize>,
    quarantined_rows_floor: u64,
    quarantined_share: Bound,
    rows_per_file: Bound,
    key: regex::Regex,
}

fn strings(value: &Value, what: &str) -> anyhow::Result<Vec<String>> {
    value
        .as_array()
        .with_context(|| format!("the contract has no {what}"))?
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .with_context(|| format!("{what} holds a value that is not text"))
        })
        .collect()
}

impl HistorySource {
    /// The contract compiled into the publisher.
    ///
    /// # Errors
    /// The contract is not version 1, or its PNU parts do not add up to 19 digits.
    pub fn compiled() -> anyhow::Result<Self> {
        let contract: Value = serde_json::from_str(CONTRACT)?;
        ensure!(
            contract["version"] == 1,
            "the parcel number change contract's version must be 1"
        );
        let text = |value: &Value, what: &str| -> anyhow::Result<String> {
            value
                .as_str()
                .map(str::to_owned)
                .with_context(|| format!("the contract has no {what}"))
        };
        let files = &contract["files"];
        let parts = &contract["pnu_parts"];
        let widths = parts["widths"]
            .as_array()
            .context("the contract has no pnu_parts.widths")?
            .iter()
            .map(|width| {
                width
                    .as_u64()
                    .and_then(|width| usize::try_from(width).ok())
                    .context("a PNU part width is no number")
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let old_parts = strings(&parts["old"], "pnu_parts.old")?;
        let new_parts = strings(&parts["new"], "pnu_parts.new")?;
        ensure!(
            widths.iter().sum::<usize>() == 19
                && widths.len() == old_parts.len()
                && widths.len() == new_parts.len(),
            "pnu_parts must name fields adding up to 19 digits"
        );
        Ok(Self {
            member: regex::Regex::new(&text(
                &files["member_name_pattern"],
                "member name pattern",
            )?)?,
            region_group: files["member_region_code_group"]
                .as_u64()
                .and_then(|group| usize::try_from(group).ok())
                .context("the contract has no files.member_region_code_group")?,
            encoding: text(&files["encoding"], "files.encoding")?,
            delimiter: text(&files["delimiter"], "files.delimiter")?,
            header: strings(&contract["header"], "header")?,
            old_parts,
            new_parts,
            widths,
            quarantined_rows_floor: acceptance_gates::count(FILE_GATE, "quarantined_rows_floor")?,
            quarantined_share: acceptance_gates::threshold(FILE_GATE, "quarantined_share")?,
            rows_per_file: acceptance_gates::threshold(FILE_GATE, "rows_per_file")?,
            key: regex::Regex::new(&text(
                &contract["bronze_objects"]["key_pattern"],
                "bronze_objects.key_pattern",
            )?)?,
        })
    }

    /// The file a content-addressed Bronze key names (`<ds_id>-<file_no>`, root ADR-0152).
    ///
    /// # Errors
    /// The key is not a content-addressed key of this source.
    pub fn content_key_file<'a>(&self, object_key: &'a str) -> anyhow::Result<&'a str> {
        self.key
            .captures(object_key)
            .and_then(|found| found.name("file_key"))
            .map(|key| key.as_str())
            .with_context(|| {
                format!("{object_key:?} is not a content-addressed key of this source")
            })
    }

    /// The SHA-256 a Bronze key of file `file_key` names (root ADR-0152).
    ///
    /// The provider reuses file numbers, so only the checksum tells which upload a key holds: a
    /// key that names no checksum, or another file, is refused.
    ///
    /// # Errors
    /// The key is not a content-addressed key of `file_key`.
    pub fn content_key_checksum<'a>(
        &self,
        object_key: &'a str,
        file_key: &str,
    ) -> anyhow::Result<&'a str> {
        let found = self
            .key
            .captures(object_key)
            .filter(|found| found.name("file_key").map(|key| key.as_str()) == Some(file_key))
            .and_then(|found| found.name("sha256"));
        found
            .map(|checksum| checksum.as_str())
            .with_context(|| format!("{object_key:?} is not a content-addressed key of {file_key}"))
    }

    /// The 시도 code a province file's member name carries: the edition group (root ADR-0286).
    ///
    /// # Errors
    /// The name is not the contract's member name.
    pub fn region_code<'a>(&self, member: &'a str) -> anyhow::Result<&'a str> {
        self.member
            .captures(member)
            .and_then(|found| found.get(self.region_group))
            .map(|code| code.as_str())
            .with_context(|| format!("{member} does not match {}", self.member))
    }

    /// (member name, text) of the one text file the zip must hold.
    ///
    /// # Errors
    /// The bytes are not a zip, it holds no member or more than the one the contract names, or the
    /// member is not the contract's encoding.
    pub fn read_member(&self, raw: &[u8]) -> anyhow::Result<(String, String)> {
        ensure!(
            self.encoding == "utf-8",
            "this reader reads UTF-8 members, not {}",
            self.encoding
        );
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(raw))
            .map_err(|_| anyhow::anyhow!("the file is not a zip"))?;
        let mut files = Vec::new();
        for index in 0..archive.len() {
            let entry = archive.by_index(index)?;
            let name = entry.name()?.into_owned();
            if !name.ends_with('/') {
                files.push((index, name));
            }
        }
        ensure!(
            files.len() == 1 && self.member.is_match(&files[0].1),
            "expected one member matching {}, found {:?}",
            self.member,
            files
                .iter()
                .take(3)
                .map(|(_, name)| name)
                .collect::<Vec<_>>()
        );
        let (index, name) = files.remove(0);
        let mut bytes = Vec::new();
        archive.by_index(index)?.read_to_end(&mut bytes)?;
        let text = String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("{name} is not utf-8"))?;
        Ok((name, text))
    }

    /// Every distinct data row as a record, in file order (`parse_rows`).
    ///
    /// A row repeated exactly within the file is kept once, at its first line, and
    /// `duplicate_count` says how many times the file held it; rows that differ only in date or
    /// reason are different rows. A date later than the day after `collected_on` is not a change
    /// the provider can have recorded: quarantined.
    ///
    /// # Errors
    /// The header is not the contract's, or a line has another number of fields.
    pub fn parse_rows(
        &self,
        text: &str,
        collected_on: NaiveDate,
    ) -> anyhow::Result<Vec<HistoryRow>> {
        let delimiter = self.delimiter.as_str();
        let mut lines = py_splitlines(text).into_iter();
        let header = lines.next().map(|line| {
            line.trim_start_matches('\u{feff}')
                .split(delimiter)
                .collect::<Vec<_>>()
        });
        ensure!(
            header.as_deref().is_some_and(|found| found == self.header),
            "the header is not {}",
            self.header.join(delimiter)
        );
        let index = |name: &str| self.header.iter().position(|header| header == name);
        let position =
            |name: &str| index(name).with_context(|| format!("the header has no {name}"));
        let side = |names: &[String]| {
            names
                .iter()
                .map(|name| position(name))
                .collect::<anyhow::Result<Vec<_>>>()
        };
        let (old, new) = (side(&self.old_parts)?, side(&self.new_parts)?);
        let (reason_at, date_at, sigungu_at) = (
            position("LAND_MOV_RSN_CD")?,
            position("LAND_MOV_YMD")?,
            position("COL_ADM_SECT_CD")?,
        );
        let strip = |cell: &str| cell.trim_matches(py_space).to_owned();
        let filled = |cell: String| Some(cell).filter(|cell| !cell.is_empty());
        let mut rows: Vec<HistoryRow> = Vec::new();
        let mut seen: HashMap<Vec<String>, usize> = HashMap::new();
        for (offset, line) in lines.enumerate() {
            let line_no = offset + 2;
            if line.trim_matches(py_space).is_empty() {
                continue;
            }
            let cells = line.split(delimiter).collect::<Vec<_>>();
            ensure!(
                cells.len() == self.header.len(),
                "line {line_no} has {} fields, the header {}",
                cells.len(),
                self.header.len()
            );
            let key = cells.iter().map(|cell| strip(cell)).collect::<Vec<_>>();
            if let Some(first) = seen.get(&key) {
                rows[*first].duplicate_count += 1;
                continue;
            }
            let mut malformed = false;
            let mut pnu = |parts: &[usize]| {
                let mut joined = String::with_capacity(19);
                for (at, width) in parts.iter().zip(&self.widths) {
                    let value = &key[*at];
                    malformed |= value.chars().count() != *width
                        || !value.chars().all(|digit| digit.is_ascii_digit());
                    joined.push_str(value);
                }
                joined
            };
            let (old_pnu, new_pnu) = (pnu(&old), pnu(&new));
            let raw_date = key[date_at].clone();
            let changed_on = date_or_none(&raw_date);
            let implausible = changed_on.is_some_and(|day| day > collected_on + Duration::days(1));
            let quarantine_reason = if implausible {
                Some("implausible_land_mov_ymd")
            } else if malformed {
                Some("malformed_pnu")
            } else if changed_on.is_none() {
                Some("unparseable_land_mov_ymd")
            } else {
                None
            };
            seen.insert(key.clone(), rows.len());
            rows.push(HistoryRow {
                is_dong_level: !malformed && is_dong_level(&old_pnu) && is_dong_level(&new_pnu),
                old_pnu,
                new_pnu,
                reason_code: filled(key[reason_at].clone()),
                changed_on,
                changed_on_raw: filled(raw_date),
                quarantine_reason,
                source_sigungu_code: filled(key[sigungu_at].clone()),
                source_line_number: i32::try_from(line_no)?,
                duplicate_count: 1,
            });
        }
        Ok(rows)
    }

    /// Refuses a file below the floor or with more quarantined rows than the acceptance gate
    /// [`FILE_GATE`] admits: then the layout moved, not a few rows. The verdict is reported as
    /// [`TABLE`]'s check of the gate (`pipes::gate_verdict`, root ADR-0647 addendum on stage 5).
    ///
    /// # Errors
    /// The file is out of its bounds.
    #[allow(clippy::cast_precision_loss)] // row counts far below 2^52
    pub fn check_rows(&self, rows: &[HistoryRow], member: &str) -> anyhow::Result<()> {
        let total = u64::try_from(rows.len())?;
        let floored = self.rows_per_file.admits(total as f64);
        let quarantined = u64::try_from(
            rows.iter()
                .filter(|row| row.quarantine_reason.is_some())
                .count(),
        )?;
        let share = if total == 0 {
            0.0
        } else {
            quarantined as f64 / total as f64
        };
        let layout_held =
            !(quarantined > self.quarantined_rows_floor && !self.quarantined_share.admits(share));
        pipes::gate_verdict(
            FILE_GATE,
            TABLE,
            floored && layout_held,
            [
                ("file".to_owned(), json!(member)),
                ("rows".to_owned(), json!(total)),
                ("quarantined_rows".to_owned(), json!(quarantined)),
                ("quarantined_share".to_owned(), json!(share)),
                (
                    "bound".to_owned(),
                    json!(format!(
                        "rows_per_file {}, quarantined_share {} past {} rows",
                        self.rows_per_file, self.quarantined_share, self.quarantined_rows_floor
                    )),
                ),
            ],
        )?;
        ensure!(
            floored,
            "{member}: {total} rows, below the floor (the acceptance gate {FILE_GATE} admits {})",
            self.rows_per_file
        );
        ensure!(
            layout_held,
            "{member}: {quarantined} of {total} rows are quarantined (no date or a malformed PNU); the acceptance gate {FILE_GATE} admits {}: the layout moved",
            self.quarantined_share
        );
        Ok(())
    }
}

/// 대장구분 0 and 본번·부번 0000: the row moves a whole 법정동, not one parcel.
fn is_dong_level(pnu: &str) -> bool {
    pnu.len() == 19 && pnu.ends_with("000000000")
}

/// A `YYYYMMDD` that names a day.
fn date_or_none(value: &str) -> Option<NaiveDate> {
    (value.len() == 8 && value.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| NaiveDate::parse_from_str(value, "%Y%m%d").ok())
        .flatten()
}

/// The lines of `text` as Python's `str.splitlines` gives them: split at `\n`, `\r\n`, `\r` and
/// the other line boundaries Python knows, without the boundary and without a last empty line.
fn py_splitlines(text: &str) -> Vec<&str> {
    const BOUNDARIES: [char; 9] = [
        '\n', '\r', '\u{0b}', '\u{0c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}',
    ];
    let boundary = |character: char| BOUNDARIES.contains(&character) || character == '\u{2029}';
    let mut lines = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let Some(at) = rest.find(boundary) else {
            lines.push(rest);
            break;
        };
        lines.push(&rest[..at]);
        let after = &rest[at..];
        let width = if after.starts_with("\r\n") {
            2
        } else {
            after.chars().next().map_or(0, char::len_utf8)
        };
        rest = &after[width..];
    }
    lines
}

/// One distinct data row of a file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistoryRow {
    /// The earlier 19-digit PNU, its parts joined as written.
    pub old_pnu: String,
    /// The later PNU.
    pub new_pnu: String,
    /// Whether the row moves a whole 법정동.
    pub is_dong_level: bool,
    /// 토지이동사유코드, when written.
    pub reason_code: Option<String>,
    /// 토지이동일자 as a day; none when it is no date.
    pub changed_on: Option<NaiveDate>,
    /// 토지이동일자 as written.
    pub changed_on_raw: Option<String>,
    /// Why the row is never evidence, when it is not.
    pub quarantine_reason: Option<&'static str>,
    /// The collecting 시군구 code, when written.
    pub source_sigungu_code: Option<String>,
    /// The row's first line in the file (the header is line 1).
    pub source_line_number: i32,
    /// How many times the file held the row exactly.
    pub duplicate_count: i32,
}

/// One object of a handoff, read and checked.
#[derive(Clone, Debug)]
pub struct HandoffObject {
    /// Its Bronze key: the load unit the table records.
    pub object_key: String,
    /// The member's name.
    pub member: String,
    /// `<file key>@<provider's updated date>`: the edition id.
    pub source_snapshot_id: String,
    /// The day the provider says it updated the file.
    pub provider_updated_on: NaiveDate,
    /// Its rows.
    pub rows: Vec<HistoryRow>,
}

/// The Bronze key's extension of the table definition, the file the contract's
/// `reference_file_name_pattern` names (a test holds the two together).
pub const REFERENCE_EXTENSION: &str = ".xlsx";

/// Every object of one handoff, each checked again against its checksum (`handoff_rows`).
///
/// # Errors
/// The handoff is not the JSON the collection wrote, a file is not the bytes the handoff checked,
/// a key does not name those bytes, or a file is refused by its shape or its bounds.
pub fn read_handoff(
    source: &HistorySource,
    handoff_dir: &Path,
) -> anyhow::Result<Vec<HandoffObject>> {
    let handoff: Value = serde_json::from_slice(
        &std::fs::read(handoff_dir.join("handoff.json"))
            .with_context(|| format!("cannot read the handoff in {}", handoff_dir.display()))?,
    )?;
    let text = |value: &Value, what: &str| -> anyhow::Result<String> {
        value
            .as_str()
            .map(str::to_owned)
            .with_context(|| format!("the handoff has no {what}"))
    };
    let staged_at = text(&handoff["staged_at_utc"], "staged_at_utc")?;
    // `datetime.fromisoformat(...).date()`: the day as written, whatever its offset.
    let collected_on = NaiveDate::parse_from_str(staged_at.get(..10).unwrap_or(""), "%Y-%m-%d")
        .with_context(|| format!("staged_at_utc {staged_at:?} names no day"))?;
    let mut objects = Vec::new();
    for item in handoff["objects"]
        .as_array()
        .context("the handoff lists no objects")?
    {
        let local = text(&item["local_path"], "local_path")?;
        ensure!(
            !local.starts_with('/') && !local.split('/').any(|part| part == ".."),
            "the local path {local:?} leaves the handoff directory"
        );
        let object_key = text(&item["object_key"], "object_key")?;
        let file_key = text(&item["file_key"], "file_key")?;
        let checksum = text(&item["checksum_sha256"], "checksum_sha256")?;
        let raw = std::fs::read(handoff_dir.join(&local))
            .with_context(|| format!("cannot read {local}"))?;
        let updated_at = text(&item["updated_at"], "updated_at")?;
        objects.push(checked_object(
            source,
            &raw,
            Checked {
                local: &local,
                record: "the handoff",
                object_key,
                file_key: &file_key,
                checksum: &checksum,
                updated_at: &updated_at,
                collected_on,
            },
        )?);
    }
    Ok(objects)
}

/// Every object of one plan of `plan-silver-load-objects`: the lane's input, as a handoff is the host's.
///
/// The plan is `plan.json` and its fetched files; each is checked against the checksum its
/// content-addressed key names.
///
/// The file key is the key's own (`<ds_id>-<file_no>`), the provider's update day is the ledger
/// row's (`provider_updated_at`, the inventory date the handoff carried), and the collection day is
/// the row's `collected_at` as written.
///
/// The table definition the collector keeps beside the 시도 zips as evidence of the layout
/// (contract `files.reference_file_name_pattern`, an xlsx) is not loaded: its key comes back apart,
/// for the load to record with no rows, so the plan owes it no more. The host's handoff never held
/// it; the plan lists every Bronze object of the source (incident: the AWS lane's first full pass,
/// 2026-12-03, refused the xlsx as a zip without the 시도 member).
///
/// # Errors
/// The plan is not the planner's JSON, an object's ledger row names no update day, a key is not a
/// content-addressed key of this source, a file is not the bytes its key names, or a file is
/// refused by its shape or its bounds.
pub fn read_plan(
    source: &HistorySource,
    plan_dir: &Path,
) -> anyhow::Result<(Vec<HandoffObject>, Vec<String>)> {
    let plan: Value = serde_json::from_slice(
        &std::fs::read(plan_dir.join("plan.json"))
            .with_context(|| format!("cannot read the plan in {}", plan_dir.display()))?,
    )?;
    let text = |value: &Value, what: &str| -> anyhow::Result<String> {
        value
            .as_str()
            .map(str::to_owned)
            .with_context(|| format!("a planned object names no {what}"))
    };
    let (mut objects, mut references) = (Vec::new(), Vec::new());
    for item in plan["objects"]
        .as_array()
        .context("the plan lists no objects")?
    {
        let local = text(&item["local_path"], "local_path")?;
        ensure!(
            !local.starts_with('/') && !local.split('/').any(|part| part == ".."),
            "the local path {local:?} leaves the plan directory"
        );
        let object_key = text(&item["object_key"], "object_key")?;
        let file_key = source.content_key_file(&object_key)?.to_owned();
        if object_key.ends_with(REFERENCE_EXTENSION) {
            references.push(object_key);
            continue;
        }
        let checksum = source
            .content_key_checksum(&object_key, &file_key)?
            .to_owned();
        let updated_at = text(&item["provider_updated_at"], "provider_updated_at")
            .with_context(|| format!("the ledger row of {object_key} names no update day"))?;
        let collected_at = text(&item["collected_at"], "collected_at")?;
        // The day as written, whatever its offset, as the handoff's `staged_at_utc`.
        let collected_on =
            NaiveDate::parse_from_str(collected_at.get(..10).unwrap_or(""), "%Y-%m-%d")
                .with_context(|| format!("collected_at {collected_at:?} names no day"))?;
        let raw =
            std::fs::read(plan_dir.join(&local)).with_context(|| format!("cannot read {local}"))?;
        objects.push(checked_object(
            source,
            &raw,
            Checked {
                local: &local,
                record: "the plan",
                object_key,
                file_key: &file_key,
                checksum: &checksum,
                updated_at: &updated_at,
                collected_on,
            },
        )?);
    }
    Ok((objects, references))
}

/// What one file is checked against, and how its errors name it.
///
/// `local` is the file and `record` what recorded it (the handoff or the plan); the runbook quotes
/// the handoff's wording.
struct Checked<'a> {
    local: &'a str,
    record: &'a str,
    object_key: String,
    file_key: &'a str,
    checksum: &'a str,
    updated_at: &'a str,
    collected_on: NaiveDate,
}

/// `raw` read and checked as the object `checked` names.
///
/// Its bytes are the checksum, the key names them, and its member and rows are the contract's.
fn checked_object(
    source: &HistorySource,
    raw: &[u8],
    checked: Checked<'_>,
) -> anyhow::Result<HandoffObject> {
    let Checked {
        local,
        record,
        object_key,
        file_key,
        checksum,
        updated_at,
        collected_on,
    } = checked;
    let digest = Sha256::digest(raw)
        .iter()
        .fold(String::new(), |mut hex, byte| {
            use std::fmt::Write as _;
            // Writing to a String cannot fail.
            let _ = write!(hex, "{byte:02x}");
            hex
        });
    ensure!(
        digest == checksum,
        "{local} is not the file {record} checked"
    );
    if source.content_key_checksum(&object_key, file_key)? != checksum {
        bail!("{object_key} does not name the bytes {record} holds");
    }
    let (member, text_body) = source.read_member(raw)?;
    let rows = source.parse_rows(&text_body, collected_on)?;
    source.check_rows(&rows, &member)?;
    Ok(HandoffObject {
        provider_updated_on: NaiveDate::parse_from_str(updated_at, "%Y-%m-%d")
            .with_context(|| format!("updated_at {updated_at:?} is no day"))?,
        source_snapshot_id: format!("{file_key}@{updated_at}"),
        object_key,
        member,
        rows,
    })
}

/// `pnch_rows`: the object's rows as the table's columns.
///
/// # Errors
/// The member's name carries no region code, or `DuckDB` fails.
pub fn stage_object(
    stage: &DuckDbParquetStage,
    source: &HistorySource,
    contract: &LakehouseTableContract,
    object: &HandoffObject,
    ingested_at: DateTime<Utc>,
) -> anyhow::Result<()> {
    let region = source.region_code(&object.member)?;
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE pnch_read (old_pnu VARCHAR NOT NULL, new_pnu VARCHAR NOT NULL, \
         is_dong_level BOOLEAN NOT NULL, reason_code VARCHAR, changed_on VARCHAR, changed_on_raw VARCHAR, \
         quarantine_reason VARCHAR, source_sigungu_code VARCHAR, source_line_number INTEGER NOT NULL, \
         duplicate_count INTEGER NOT NULL)",
    )?;
    {
        let mut appender = connection.appender("pnch_read")?;
        for row in &object.rows {
            appender.append_row(duckdb::params![
                row.old_pnu,
                row.new_pnu,
                row.is_dong_level,
                row.reason_code,
                row.changed_on.map(|day| day.format("%Y-%m-%d").to_string()),
                row.changed_on_raw,
                row.quarantine_reason,
                row.source_sigungu_code,
                row.source_line_number,
                row.duplicate_count
            ])?;
        }
        appender.flush()?;
    }
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE pnch_rows AS SELECT {columns} FROM (\
             SELECT * REPLACE (CAST(changed_on AS DATE) AS changed_on), {member} AS source_file_name, \
                    {region} AS source_region_code, {record} AS source_record_id, {snapshot} AS source_snapshot_id, \
                    DATE '{updated}' AS provider_updated_on, {at} AS ingested_at_utc FROM pnch_read)",
            columns = column_names(contract).join(", "),
            member = literal(&object.member),
            region = literal(region),
            record = literal(&object.object_key),
            snapshot = literal(&object.source_snapshot_id),
            updated = object.provider_updated_on.format("%Y-%m-%d"),
            at = epoch(ingested_at),
        ))
        .context("DuckDB failed to stage the object's rows")?;
    ensure!(
        count(stage, "pnch_rows")? == u64::try_from(object.rows.len())?,
        "the staged object lost rows"
    );
    Ok(())
}

/// `pnch_fresh`: the rows of `pnch_rows` whose event `compared_with` does not hold; how many.
///
/// `compared_with` is the table's rows the pass shows this file
/// (`silver_load_pass::PassRows::current`). The events are compared null-safe: a quarantined row has
/// no date and an ordinary one no reason.
///
/// # Errors
/// `DuckDB` fails the read.
pub fn unheld(stage: &DuckDbParquetStage, compared_with: &str) -> anyhow::Result<u64> {
    let events = EVENT_COLUMNS.join(", ");
    let same = EVENT_COLUMNS
        .iter()
        .map(|column| format!("h.{column} IS NOT DISTINCT FROM r.{column}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    stage
        .connection()
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE pnch_held AS SELECT DISTINCT {events} FROM {compared_with};
             CREATE OR REPLACE TEMP TABLE pnch_fresh AS SELECT r.* FROM pnch_rows r \
             WHERE NOT EXISTS (SELECT 1 FROM pnch_held h WHERE {same});"
        ))
        .context("DuckDB failed to compare the rows with the table's")?;
    count(stage, "pnch_fresh")
}

#[cfg(test)]
mod tests;
