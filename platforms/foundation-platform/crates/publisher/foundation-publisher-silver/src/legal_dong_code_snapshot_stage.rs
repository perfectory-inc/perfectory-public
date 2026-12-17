//! One snapshot of the official 법정동 code list for `silver.legal_dong_code`, on
//! `DuckDB` (root ADR-0143 §2, ADR-0559).
//!
//! It was the Spark job `legal_dong_code_snapshot_to_reference.py` and the full-table reader of
//! `code_go_kr_legal_dong.py`. The daily collector lands the code.go.kr 전체 표 response in Bronze;
//! this reads the one table whose header row is the contract's, a row per code, and refuses any
//! other shape: a reordered or renamed column, a malformed row, a repeated code, a table under the
//! acceptance gate's floor or shrunk past it from the previous code.go.kr snapshot the table holds. Nothing is
//! skipped: a dropped code later reads as an abolished one.
//!
//! The stage's table: `legal_dong_snapshot` (the snapshot as the table's columns).

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, NaiveDate, Utc};
use foundation_publisher_core::{
    acceptance_gates::{self, Bound},
    pipes,
};
use lakehouse_domain::LakehouseTableContract;
use serde_json::{json, Value};

use crate::{
    code_go_kr_legal_dong_contract::CONTRACT_JSON,
    data_go_kr_file_data_stage::{column_names, count, epoch, literal, py_space},
    duckdb_parquet_stage::{with_contract_columns, DuckDbParquetStage},
};

/// The table this load appends to.
pub const TABLE: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.table_name;
/// The `status` of a code in force, as the snapshot table writes it.
///
/// The contract's `full_table.status_words` value for 현존 ([`FullTableContract::compiled`] refuses
/// another). Every stage and SQL that asks whether a code is in force reads this one (SSOT item 30).
pub const EXISTS: &str = "존재";
/// The `status` of an abolished code, the contract's `full_table.status_words` value for 폐지.
pub const ABOLISHED: &str = "폐지";
/// The Bronze source of the collector's full-table objects.
pub const CODE_GO_KR_TABLE_SOURCE: &str = "codegokr__legal_dong_code";
/// The Bronze prefix of the collector's full-table objects. The shrink bound compares a
/// code.go.kr snapshot only with earlier code.go.kr snapshots: another source lists another set.
pub const CODE_GO_KR_TABLE_PREFIX: &str = "bronze/source=codegokr__legal_dong_code/";

/// The prefixes a code.go.kr snapshot's `source_record_id` starts with.
///
/// The source's own, and those of the ids it had before the Bronze epoch renamed it
/// (`codegokr__legal_dong_code_table`, root ADR-0626 §4), which the rows loaded before the epoch
/// keep until the table is rebuilt from Bronze.
#[must_use]
pub fn code_go_kr_table_prefixes() -> Vec<String> {
    std::iter::once(CODE_GO_KR_TABLE_SOURCE)
        .chain(collection_domain::former_source_slugs(
            CODE_GO_KR_TABLE_SOURCE,
        ))
        .map(|slug| format!("bronze/source={slug}/"))
        .collect()
}
/// The fields of a full-table row, one per contract header in the same order.
const FULL_TABLE_FIELDS: usize = 11;

// --- HTML tables ---------------------------------------------------------------------------------

/// One `<table>` of a page: its header texts (the last row of its `<thead>`) and its rows of
/// cell texts.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HtmlTable {
    /// The header row, when the table closed a `<thead>` that held one.
    pub head: Option<Vec<String>>,
    /// The rows outside the `<thead>`.
    pub rows: Vec<Vec<String>>,
    row: Option<Vec<String>>,
    cell: Option<String>,
    in_head: bool,
    head_rows: Vec<Vec<String>>,
}

impl HtmlTable {
    fn end_cell(&mut self) -> anyhow::Result<()> {
        let Some(cell) = self.cell.take() else {
            return Ok(());
        };
        // `" ".join("".join(cell).split())`: the references read, the white space folded.
        let text = unescape(&cell)?
            .split(py_space)
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        self.row.get_or_insert_with(Vec::new).push(text);
        Ok(())
    }

    fn end_row(&mut self) -> anyhow::Result<()> {
        self.end_cell()?;
        if let Some(row) = self.row.take().filter(|row| !row.is_empty()) {
            if self.in_head {
                self.head_rows.push(row);
            } else {
                self.rows.push(row);
            }
        }
        Ok(())
    }
}

/// The character references of a cell's text, as `html.unescape` reads the ones the site writes.
///
/// Numeric references and `nbsp`, `amp`, `lt`, `gt`, `quot` (with or without the semicolon, as
/// HTML allows for those) and `apos;`. Another name ending in a semicolon is refused: this reader
/// has no table of every HTML name, and a cell read wrong is a code read wrong.
fn unescape(text: &str) -> anyhow::Result<String> {
    const LEGACY: [(&str, char); 5] = [
        ("nbsp", '\u{a0}'),
        ("amp", '&'),
        ("lt", '<'),
        ("gt", '>'),
        ("quot", '"'),
    ];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        if let Some(number) = after.strip_prefix('#') {
            let (radix, digits_from) = match number.as_bytes().first() {
                Some(b'x' | b'X') => (16, 1),
                _ => (10, 0),
            };
            let digits = number[digits_from..]
                .bytes()
                .take_while(|byte| char::from(*byte).is_digit(radix))
                .count();
            if digits == 0 {
                out.push('&');
                rest = after;
                continue;
            }
            let value = &number[digits_from..digits_from + digits];
            let character = u32::from_str_radix(value, radix)
                .ok()
                .and_then(char::from_u32)
                .with_context(|| format!("&#{value} is no character"))?;
            out.push(character);
            let end = digits_from + digits;
            let after_digits = &number[end..];
            rest = after_digits.strip_prefix(';').unwrap_or(after_digits);
            continue;
        }
        if let Some((name, character)) = LEGACY.iter().find(|(name, _)| after.starts_with(name)) {
            out.push(*character);
            let end = &after[name.len()..];
            rest = end.strip_prefix(';').unwrap_or(end);
            continue;
        }
        if let Some(end) = after.strip_prefix("apos;") {
            out.push('\'');
            rest = end;
            continue;
        }
        let name = after.bytes().take_while(u8::is_ascii_alphanumeric).count();
        ensure!(
            name == 0 || !after[name..].starts_with(';'),
            "a cell holds &{}; and this reader does not know that name",
            &after[..name]
        );
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    Ok(out)
}

/// The end of the tag that opens at `text[0] == '<'`: past its `>`, quotes respected.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (at, byte) in text.bytes().enumerate() {
        match (quote, byte) {
            (None, b'"' | b'\'') => quote = Some(byte),
            (Some(open), _) if open == byte => quote = None,
            (None, b'>') => return Some(at + 1),
            _ => {}
        }
    }
    None
}

/// Every `<table>` of a page.
///
/// The site leaves `<tr>` unclosed and nests layout tables, so a row ends at the next `<tr>` or at
/// the end of its own table, and a cell belongs to the innermost open table only. Comments,
/// declarations and the text of `<script>` and `<style>` are not read.
///
/// # Errors
/// A cell holds a character reference this reader does not know.
pub fn html_tables(text: &str) -> anyhow::Result<Vec<HtmlTable>> {
    let mut open: Vec<HtmlTable> = Vec::new();
    let mut done = Vec::new();
    let mut rest = text;
    let data = |open: &mut Vec<HtmlTable>, data: &str| {
        if let Some(cell) = open.last_mut().and_then(|table| table.cell.as_mut()) {
            cell.push_str(data);
        }
    };
    while let Some(at) = rest.find('<') {
        data(&mut open, &rest[..at]);
        rest = &rest[at..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let closing = rest[1..].starts_with('/');
        let name_from = if closing { 2 } else { 1 };
        let name_len = rest[name_from..]
            .bytes()
            .take_while(u8::is_ascii_alphanumeric)
            .count();
        let starts_a_name = rest[name_from..]
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic());
        if !starts_a_name {
            if rest[1..].starts_with(['!', '?']) || closing {
                // A declaration, a processing instruction or a bogus end tag: not text.
                rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
            } else {
                // A lone `<` is text.
                data(&mut open, "<");
                rest = &rest[1..];
            }
            continue;
        }
        let name = rest[name_from..name_from + name_len].to_ascii_lowercase();
        let Some(end) = tag_end(rest) else {
            // An unfinished tag at the end of the page.
            break;
        };
        rest = &rest[end..];
        if closing {
            end_tag(&mut open, &mut done, &name)?;
            continue;
        }
        if name == "script" || name == "style" {
            // Raw text up to its own end tag.
            let close = format!("</{name}");
            let lower = rest.to_ascii_lowercase();
            rest = lower.find(&close).map_or("", |found| &rest[found..]);
            continue;
        }
        start_tag(&mut open, &name)?;
    }
    data(&mut open, rest);
    while let Some(mut table) = open.pop() {
        table.end_row()?;
        done.push(table);
    }
    Ok(done)
}

fn start_tag(open: &mut Vec<HtmlTable>, name: &str) -> anyhow::Result<()> {
    if name == "table" {
        open.push(HtmlTable::default());
        return Ok(());
    }
    let Some(table) = open.last_mut() else {
        return Ok(());
    };
    match name {
        "thead" => {
            table.end_row()?;
            table.in_head = true;
        }
        "tr" => {
            table.end_row()?;
            table.row = Some(Vec::new());
        }
        "td" | "th" => {
            table.end_cell()?;
            table.row.get_or_insert_with(Vec::new);
            table.cell = Some(String::new());
        }
        _ => {}
    }
    Ok(())
}

fn end_tag(open: &mut Vec<HtmlTable>, done: &mut Vec<HtmlTable>, name: &str) -> anyhow::Result<()> {
    let Some(table) = open.last_mut() else {
        return Ok(());
    };
    match name {
        "td" | "th" => table.end_cell()?,
        "tr" => table.end_row()?,
        "thead" => {
            table.end_row()?;
            table.in_head = false;
            if let Some(last) = table.head_rows.last() {
                table.head = Some(last.clone());
            }
        }
        "table" => {
            table.end_row()?;
            done.extend(open.pop());
        }
        _ => {}
    }
    Ok(())
}

// --- the full table ------------------------------------------------------------------------------

/// One code of the 법정동 전체 표.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodeRow {
    /// The 10-digit 법정동코드.
    pub region_cd: String,
    /// The full name.
    pub full_name: String,
    /// 존재 or 폐지, the words the snapshot table uses.
    pub status: String,
    /// The parent's code; empty on most long-abolished codes.
    pub parent_cd: String,
    /// 서열, as the site writes it. The snapshot table has no column for it; the rows' digest reads it.
    pub rank: String,
    /// 생성일, `YYYYMMDD` or empty.
    pub created_date: String,
    /// 폐지일, `YYYYMMDD` or empty.
    pub abolished_date: String,
    /// 최종작업일, `YYYYMMDD` or empty. The snapshot table has no column for it; the rows' digest reads it.
    pub last_work_date: String,
    /// The lowest name.
    pub lowest_name: String,
    /// The 주민 code.
    pub jumin_cd: String,
    /// The 지적 code.
    pub jijuk_cd: String,
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|character| character.is_ascii_digit())
}

/// `YYYYMMDD` naming a real day.
fn real_day(text: &str) -> bool {
    text.len() == 8 && digits(text) && NaiveDate::parse_from_str(text, "%Y%m%d").is_ok()
}

/// The acceptance gate the full table's size is judged by (`acceptance-gates.contract.json`, root ADR-0647).
pub const SIZE_GATE: &str = "legal_dong_full_table_size";

/// The source contract's full-table part: its headers, status words and empty-result text, and the
/// acceptance gate's bounds on its size.
#[derive(Clone, Debug)]
pub struct FullTableContract {
    headers: Vec<String>,
    status_words: serde_json::Map<String, Value>,
    empty_text: String,
    rows: Bound,
    shrink: Bound,
}

impl FullTableContract {
    /// The contract compiled into the publisher.
    ///
    /// # Errors
    /// The contract is not the JSON this reads.
    pub fn compiled() -> anyhow::Result<Self> {
        let contract: Value = serde_json::from_str(CONTRACT_JSON)?;
        let spec = &contract["full_table"];
        let headers = spec["headers"]
            .as_array()
            .context("the contract has no full_table.headers")?
            .iter()
            .map(|header| header.as_str().map(str::to_owned).context("a header"))
            .collect::<anyhow::Result<Vec<_>>>()?;
        ensure!(
            headers.len() == FULL_TABLE_FIELDS,
            "the contract's full_table.headers must name {FULL_TABLE_FIELDS} columns"
        );
        let status_words = spec["status_words"]
            .as_object()
            .context("the contract has no full_table.status_words")?
            .clone();
        let mut written: Vec<_> = status_words.values().filter_map(Value::as_str).collect();
        written.sort_unstable();
        ensure!(
            written == [EXISTS, ABOLISHED],
            "the contract's full_table.status_words must write {EXISTS} and {ABOLISHED}, the words the stages read"
        );
        Ok(Self {
            headers,
            status_words,
            empty_text: spec["empty_result"]["text"]
                .as_str()
                .context("the contract has no full_table.empty_result.text")?
                .to_owned(),
            rows: acceptance_gates::threshold(SIZE_GATE, "rows")?,
            shrink: acceptance_gates::threshold(SIZE_GATE, "shrink_share")?,
        })
    }

    /// The 법정동 전체 표 as one row per code, in the order the site lists them.
    ///
    /// # Errors
    /// The page holds no table (or several) headed as the contract says, its columns changed, a
    /// row lacks a column, a code is not 10 digits, a parent or a 주민/지적 code is not digits, a
    /// status is no word of the contract, a date is no real day, or a code appears twice.
    pub fn parse(&self, text: &str) -> anyhow::Result<Vec<CodeRow>> {
        let first = &self.headers[0];
        let mut found = html_tables(text)?
            .into_iter()
            .filter(|table| table.head.as_ref().and_then(|head| head.first()) == Some(first))
            .collect::<Vec<_>>();
        ensure!(
            !found.is_empty(),
            "the full table page holds no table headed {first:?}"
        );
        ensure!(
            found.len() == 1,
            "the full table page holds {} tables headed {first:?}",
            found.len()
        );
        let table = found.remove(0);
        ensure!(
            table.head.as_ref() == Some(&self.headers),
            "the full table columns changed: expected {:?}, got {:?}",
            self.headers,
            table.head
        );
        // A query that matches no code lists the site's one-cell notice.
        if table.rows.len() == 1 && table.rows[0] == [self.empty_text.clone()] {
            return Ok(Vec::new());
        }
        let mut rows = Vec::with_capacity(table.rows.len());
        let mut seen = std::collections::HashSet::with_capacity(table.rows.len());
        for (index, cells) in table.rows.into_iter().enumerate() {
            let line = index + 1;
            let cells: [String; FULL_TABLE_FIELDS] =
                cells.try_into().map_err(|cells: Vec<_>| {
                    anyhow::anyhow!(
                        "row {line}: {} cells, expected {FULL_TABLE_FIELDS}",
                        cells.len()
                    )
                })?;
            // The contract's header order: code, name, status, parent, rank, created, abolished,
            // last work, lowest name, 주민 code, 지적 code.
            let [region_cd, full_name, status, parent_cd, rank, created_date, abolished_date, last_work_date, lowest_name, jumin_cd, jijuk_cd] =
                cells;
            ensure!(
                region_cd.len() == 10 && digits(&region_cd),
                "row {line}: {region_cd:?} is not a 10-digit 법정동코드"
            );
            ensure!(
                parent_cd.is_empty() || digits(&parent_cd),
                "row {line}: parent {parent_cd:?} is not a code"
            );
            let Some(status) = self.status_words.get(&status).and_then(Value::as_str) else {
                bail!("row {line}: status {status:?} is none of the contract's words");
            };
            for (name, value) in [
                ("created_date", &created_date),
                ("abolished_date", &abolished_date),
                ("last_work_date", &last_work_date),
            ] {
                ensure!(
                    value.is_empty() || real_day(value),
                    "row {line}: {name} {value:?} is not a YYYYMMDD date"
                );
            }
            for (name, value) in [("jumin_cd", &jumin_cd), ("jijuk_cd", &jijuk_cd)] {
                ensure!(
                    value.is_empty() || digits(value),
                    "row {line}: {name} {value:?} is not a code"
                );
            }
            ensure!(
                seen.insert(region_cd.clone()),
                "row {line}: {region_cd} appears twice"
            );
            rows.push(CodeRow {
                region_cd,
                full_name,
                status: status.to_owned(),
                parent_cd,
                rank,
                created_date,
                abolished_date,
                last_work_date,
                lowest_name,
                jumin_cd,
                jijuk_cd,
            });
        }
        Ok(rows)
    }

    /// Refuses a full table below the gate's floor, or shrunk from the previous one past it, and
    /// reports the verdict as [`TABLE`]'s check of the gate (`pipes::gate_verdict`, root ADR-0647
    /// addendum on stage 5).
    ///
    /// The table lists abolished codes too, so it only grows: a smaller one is a broken response.
    ///
    /// # Errors
    /// The table is out of its bounds.
    #[allow(clippy::cast_precision_loss)] // row counts far below 2^52
    pub fn check_table_size(&self, rows: u64, previous: Option<u64>) -> anyhow::Result<()> {
        let floored = self.rows.admits(rows as f64);
        let previous = previous.filter(|previous| *previous > 0);
        let shrunk = previous.map(|previous| (previous as f64 - rows as f64) / previous as f64);
        let kept = shrunk.is_none_or(|shrunk| self.shrink.admits(shrunk));
        pipes::gate_verdict(
            SIZE_GATE,
            TABLE.as_str(),
            floored && kept,
            [
                ("rows".to_owned(), json!(rows)),
                ("previous_rows".to_owned(), json!(previous)),
                ("shrink_share".to_owned(), json!(shrunk)),
                (
                    "bound".to_owned(),
                    json!(format!("rows {}, shrink_share {}", self.rows, self.shrink)),
                ),
            ],
        )?;
        ensure!(
            floored,
            "the full table has {rows} rows, below the floor (the acceptance gate {SIZE_GATE} admits {})",
            self.rows
        );
        if let Some(previous) = previous {
            ensure!(
                kept,
                "the full table has {rows} rows, {} fewer than the previous {previous} (the acceptance gate \
                 {SIZE_GATE} admits a shrink {})",
                previous.saturating_sub(rows),
                self.shrink
            );
        }
        Ok(())
    }
}

/// The digest a collection compares tables by (`code_go_kr_legal_dong._rows_digest`).
///
/// sha256 of the rows as the host's Python wrote them: `json.dumps(rows, ensure_ascii=False,
/// sort_keys=True)` over one object per code with every column (root ADR-0322 §2).
///
/// Two copies of the table never share their bytes (each response carries the time it was made), so
/// a collection compares its rows. The host's `accepted.json` holds this digest of the table it last
/// accepted and of its changed-since probe, and the AWS lane starts from that file: the same rows
/// must give the same digest on either side, or the lane would land a table nothing changed in.
#[must_use]
pub fn rows_digest(rows: &[CodeRow]) -> String {
    use sha2::{Digest as _, Sha256};
    // `json.dumps`'s separators (", " and ": "), and its keys in sorted order.
    let quoted = |text: &str| serde_json::Value::from(text).to_string();
    let objects = rows
        .iter()
        .map(|row| {
            let fields = [
                ("abolished_date", &row.abolished_date),
                ("created_date", &row.created_date),
                ("full_name", &row.full_name),
                ("jijuk_cd", &row.jijuk_cd),
                ("jumin_cd", &row.jumin_cd),
                ("last_work_date", &row.last_work_date),
                ("lowest_name", &row.lowest_name),
                ("parent_cd", &row.parent_cd),
                ("rank", &row.rank),
                ("region_cd", &row.region_cd),
                ("status", &row.status),
            ];
            let body = fields
                .iter()
                .map(|(name, value)| format!("{}: {}", quoted(name), quoted(value)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{{{body}}}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{:x}", Sha256::digest(format!("[{objects}]").as_bytes()))
}

// --- staging -------------------------------------------------------------------------------------

/// `legal_dong_snapshot`: `rows` as the table's columns, sorted by code; an empty optional field
/// is null. Returns the rows per status.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn stage_snapshot(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    rows: &[CodeRow],
    snapshot_date: NaiveDate,
    source_record_id: &str,
    ingested_at: DateTime<Utc>,
) -> anyhow::Result<std::collections::BTreeMap<String, u64>> {
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE legal_dong_read (region_cd VARCHAR NOT NULL, full_name VARCHAR NOT NULL, \
         status VARCHAR NOT NULL, parent_cd VARCHAR, created_date VARCHAR, abolished_date VARCHAR, \
         lowest_name VARCHAR, jumin_cd VARCHAR, jijuk_cd VARCHAR)",
    )?;
    let mut by_status = std::collections::BTreeMap::new();
    {
        let mut appender = connection.appender("legal_dong_read")?;
        let optional = |value: &str| (!value.is_empty()).then(|| value.to_owned());
        for row in rows {
            *by_status.entry(row.status.clone()).or_insert(0_u64) += 1;
            appender.append_row(duckdb::params![
                row.region_cd,
                row.full_name,
                row.status,
                optional(&row.parent_cd),
                optional(&row.created_date),
                optional(&row.abolished_date),
                optional(&row.lowest_name),
                optional(&row.jumin_cd),
                optional(&row.jijuk_cd)
            ])?;
        }
        appender.flush()?;
    }
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE legal_dong_snapshot AS SELECT {columns} FROM (\
             SELECT *, DATE '{date}' AS snapshot_date, {record} AS source_record_id, {at} AS ingested_at_utc \
             FROM legal_dong_read) ORDER BY region_cd",
            columns = column_names(contract).join(", "),
            date = snapshot_date.format("%Y-%m-%d"),
            record = literal(source_record_id),
            at = epoch(ingested_at),
        ))
        .context("DuckDB failed to stage the snapshot")?;
    ensure!(
        count(stage, "legal_dong_snapshot")? == u64::try_from(rows.len())?,
        "the staged snapshot lost rows"
    );
    Ok(by_status)
}

/// Rows of the latest code.go.kr snapshot the table holds at `head` that is earlier than
/// `snapshot_date`, or none.
///
/// One load is one table: two tables taken the same day are two snapshots, and counting every row
/// of that day would double the baseline. The latest is the newest date, then the newest load on
/// it, then the greatest record id (the collector's keys carry the second they were taken).
///
/// # Errors
/// `DuckDB` fails the read.
pub fn previous_code_go_kr_row_count(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    head: Option<i64>,
    snapshot_date: NaiveDate,
) -> anyhow::Result<Option<u64>> {
    let Some(head) = head else {
        return Ok(None);
    };
    let pinned = crate::duckdb_parquet_stage::table_at(
        contract.table_name.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    let source = with_contract_columns(stage.connection(), contract, &pinned)?;
    previous_row_count_in(stage, &source, snapshot_date)
}

/// [`previous_code_go_kr_row_count`] over `source`, a relation of the table's columns.
fn previous_row_count_in(
    stage: &DuckDbParquetStage,
    source: &str,
    snapshot_date: NaiveDate,
) -> anyhow::Result<Option<u64>> {
    let of_the_source = code_go_kr_table_prefixes()
        .iter()
        .map(|prefix| format!("starts_with(source_record_id, {})", literal(prefix)))
        .collect::<Vec<_>>()
        .join(" OR ");
    let mut found = stage.connection().prepare(&format!(
        "SELECT count(*) FROM {source} WHERE ({of_the_source}) AND snapshot_date < DATE '{date}' \
         GROUP BY snapshot_date, source_record_id \
         ORDER BY snapshot_date DESC, max(ingested_at_utc) DESC, source_record_id DESC LIMIT 1",
        date = snapshot_date.format("%Y-%m-%d"),
    ))?;
    let rows = found
        .query_map([], |row| row.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()
        .context("DuckDB failed to read the earlier snapshots")?;
    rows.first()
        .map(|rows| u64::try_from(*rows).context("a row count"))
        .transpose()
}

/// Whether the table at `head` holds a table of `snapshot_date` with the staged `legal_dong_snapshot`'s rows.
///
/// That is the same code list collected twice on one day (two copies of the page differ only in
/// the time it was made). Its object is recorded with no rows: appended, every
/// reader of the newest day would read the list twice (incident: the 2026-12-03 rebuild from Bronze
/// held two equal tables on 2026-10-28, and the legal-dong pairing refused them).
///
/// # Errors
/// `DuckDB` cannot read the table at `head`.
pub fn same_day_table_held(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    head: Option<i64>,
    snapshot_date: NaiveDate,
) -> anyhow::Result<bool> {
    let Some(head) = head else {
        return Ok(false);
    };
    let pinned = crate::duckdb_parquet_stage::table_at(
        contract.table_name.as_str(),
        lakehouse_infrastructure::SnapshotPin::head(head),
    )?;
    let source = with_contract_columns(stage.connection(), contract, &pinned)?;
    same_day_table_in(stage, contract, &source, snapshot_date)
}

/// [`same_day_table_held`] over `source`, a relation of the table's columns: a held table of the
/// day with as many rows and the same digest of their content (every column but the load's own).
fn same_day_table_in(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    source: &str,
    snapshot_date: NaiveDate,
) -> anyhow::Result<bool> {
    let content = column_names(contract)
        .into_iter()
        .filter(|name| !["snapshot_date", "source_record_id", "ingested_at_utc"].contains(name))
        .collect::<Vec<_>>()
        .join(", ");
    let digest = format!("count(*) AS n, sum(hash({content})) AS digest");
    let found: i64 = stage
        .connection()
        .query_row(
            &format!(
                "WITH held AS (SELECT {digest} FROM {source} WHERE snapshot_date = DATE '{date}' \
                 GROUP BY source_record_id), staged AS (SELECT {digest} FROM legal_dong_snapshot) \
                 SELECT count(*) FROM held JOIN staged USING (n, digest)",
                date = snapshot_date.format("%Y-%m-%d"),
            ),
            [],
            |row| row.get(0),
        )
        .context("DuckDB failed to compare the staged table with the day's held tables")?;
    Ok(found > 0)
}

#[cfg(test)]
mod tests;
