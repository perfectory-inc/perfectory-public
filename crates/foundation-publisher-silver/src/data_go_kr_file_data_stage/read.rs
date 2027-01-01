//! Reading a contract file into `file_rows`, and what an edition is checked and named by: the
//! CSV reader, the reader with no quoting, the 표준데이터 pages, a zip's members, the file's values
//! as macros and its edition id.

use std::{
    io::{BufRead as _, BufReader, Read as _},
    path::Path,
};

use anyhow::{bail, ensure, Context};
use lakehouse_domain::LakehouseTableContract;
use serde_json::Value;

use super::{
    current, edition_id, file_rows::RowSink, literal, text, texts, FileEntry, FileRows, PlannedFile,
};
use crate::{
    duckdb_parquet_stage::{clone_engine, DuckDbParquetStage},
    provider_csv,
};

/// Python's `str.isspace`: Unicode white space and the four information separators.
const fn py_space(character: char) -> bool {
    character.is_whitespace() || matches!(character, '\u{1c}'..='\u{1f}')
}

fn py_strip(text: &str) -> &str {
    text.trim_matches(py_space)
}

/// `bytes` read strictly in `encoding`, as Python's codec of that name reads them.
pub fn decode(bytes: &[u8], encoding: &str) -> anyhow::Result<String> {
    let strict_utf8 = |bytes: &[u8]| {
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .context("a byte is not UTF-8")
    };
    match encoding {
        "cp949" => encoding_rs::EUC_KR
            .decode_without_bom_handling_and_without_replacement(bytes)
            .map(std::borrow::Cow::into_owned)
            .context("a byte is not cp949"),
        "utf-8" => strict_utf8(bytes),
        "utf-8-sig" => strict_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)),
        other => bail!("no reader of the encoding {other:?}"),
    }
}

/// `bytes` read in `encoding`: a codec's name, or a list of them of which the first that reads every byte is taken (a
/// zip whose members differ).
fn decode_in(bytes: &[u8], encoding: &Value) -> anyhow::Result<String> {
    let Some(names) = encoding.as_array() else {
        return decode(bytes, text(encoding, "encoding")?);
    };
    names
        .iter()
        .find_map(|name| decode(bytes, name.as_str()?).ok())
        .with_context(|| format!("the bytes are text in none of {encoding}"))
}

/// How a CSV part of a file is laid out.
struct CsvLayout {
    header: Vec<String>,
    /// The columns an edition may leave out.
    optional: Vec<String>,
    /// A row shorter than the header reads as empty cells.
    short_as_empty: bool,
    /// The column a provider writes a comma in without quoting it (`unquoted_comma_in`): a row one cell too long is
    /// joined again there.
    comma_at: Option<usize>,
}

impl FileEntry {
    fn csv_layout(&self) -> anyhow::Result<CsvLayout> {
        let header = self.header()?;
        let comma_at = match self.spec()?.get("unquoted_comma_in") {
            None => None,
            Some(name) => {
                let name = text(name, "unquoted_comma_in")?;
                Some(
                    header
                        .iter()
                        .position(|title| title == name)
                        .with_context(|| format!("{}: the header has no {name}", self.slug))?,
                )
            }
        };
        Ok(CsvLayout {
            optional: self.optional_header()?,
            short_as_empty: self.short_rows_read_as_empty()?,
            comma_at,
            header,
        })
    }

    /// The header columns an edition may come without (`optional_header`: no table column, screen or calculation
    /// reads them); its rows then hold an empty cell there.
    fn optional_header(&self) -> anyhow::Result<Vec<String>> {
        self.spec()?
            .get("optional_header")
            .map_or_else(|| Ok(Vec::new()), |names| texts(names, "optional_header"))
    }

    /// The entry as the edition at `path` is laid out: an earlier edition may have another encoding,
    /// header, made columns and key (`earlier_layouts`), known by its first line.
    ///
    /// # Errors
    /// The file's header is no layout's: the error says it whole.
    pub fn as_laid_out(&self, path: &Path) -> anyhow::Result<Self> {
        let Some(earlier) = self.entry.get("earlier_layouts") else {
            return Ok(self.clone());
        };
        let mut first = Vec::new();
        BufReader::new(std::fs::File::open(path)?).read_until(b'\n', &mut first)?;
        let layouts = earlier.as_array().context("earlier_layouts is no list")?;
        let mut read_as = Vec::new();
        for layout in std::iter::once(&self.entry).chain(layouts) {
            let encoding = text(&layout["encoding"], "encoding")?;
            let Ok(line) = decode(&first, encoding) else {
                continue;
            };
            let found = line
                .split(',')
                .map(|title| py_strip(title).trim_matches('"').to_owned())
                .collect::<Vec<_>>();
            if found == texts(&layout["header"], "header")? {
                let mut file = self.clone();
                if let (Some(entry), Some(layout)) =
                    (file.entry.as_object_mut(), layout.as_object())
                {
                    entry.extend(layout.clone());
                }
                return Ok(file);
            }
            read_as.push(format!("{encoding}: {}", found.join(",")));
        }
        bail!(
            "{}: the header is no known layout's; it reads {read_as:?}",
            self.slug
        )
    }
}

/// How many rows the newest period of the table has, for a file that is one period each: what a new period's shrink
/// is judged from, since none of its own rows is there yet. 0 for any other file.
///
/// It makes `file_current` anew: read it before the edition's own [`current`].
///
/// # Errors
/// As [`current`].
pub fn newest_period_rows(
    stage: &DuckDbParquetStage,
    file: &FileEntry,
    contract: &LakehouseTableContract,
    compared_with: &str,
) -> anyhow::Result<u64> {
    let Some(period) = file.period_column() else {
        return Ok(0);
    };
    let period = file.cell(period)?;
    let newest = format!("{period} = (SELECT max({period}) FROM {compared_with})");
    current(stage, file, contract, compared_with, &newest)
}

/// One data part, `text` decoded, read by `DuckDB`'s CSV reader (`provider_csv`): refused unless its
/// header is the layout's exactly, but for `optional` columns it may leave out and one column without a
/// title at its end, and every row has its width (or less, when `short_as_empty`: the missing cells are
/// then empty). A row's cell of a column left out is empty; a cell under no title is refused unless
/// blank. A row's line number is its record's place in the part (the
/// header is record 1); a row of blank cells is left out and still counted.
fn push_csv(
    stage: &DuckDbParquetStage,
    sink: &mut RowSink<'_>,
    text: &str,
    layout: &CsvLayout,
    name: &str,
) -> anyhow::Result<()> {
    let CsvLayout {
        header, optional, ..
    } = layout;
    let part = provider_csv::stage_text(stage.directory(), text)?;
    // The appender holds the stage's connection; the records stream on a second one.
    let reader = clone_engine(stage.connection())?;
    let mut header_read = false;
    let mut left_out = Vec::new();
    let mut untitled = false;
    // Two cells more than the header: a column without a title, and a longer row then shows as one.
    provider_csv::for_each_record(&reader, &part, b',', header.len() + 2, |record, mut row| {
        if record == 1 {
            let mut found = row.iter().map(|cell| py_strip(cell)).collect::<Vec<_>>();
            untitled = found.len() > 1 && found.last() == Some(&"");
            if untitled {
                found.pop();
            }
            left_out = (0..header.len())
                .filter(|&at| {
                    optional.contains(&header[at]) && !found.contains(&header[at].as_str())
                })
                .collect();
            ensure!(
                found.iter().copied().eq(header
                    .iter()
                    .enumerate()
                    .filter(|(at, _)| !left_out.contains(at))
                    .map(|(_, title)| title.as_str())),
                "{name}: the header is not the contract's: missing {:?}, new {:?}",
                header
                    .iter()
                    .filter(|title| !found.contains(&title.as_str()))
                    .collect::<Vec<_>>(),
                found
                    .iter()
                    .filter(|title| !header.iter().any(|known| known == *title))
                    .collect::<Vec<_>>()
            );
            header_read = true;
            return Ok(());
        }
        if row.iter().all(|cell| py_strip(cell).is_empty()) {
            sink.blank += 1;
            return Ok(());
        }
        let width = header.len() - left_out.len();
        if row.len() == width + 1 {
            if untitled && row.last().is_some_and(|cell| py_strip(cell).is_empty()) {
                row.pop();
            } else if let Some(at) = layout.comma_at {
                let rest = row.remove(at + 1);
                row[at] = format!("{},{rest}", row[at]);
            }
        }
        ensure!(
            row.len() == width || (layout.short_as_empty && row.len() < width),
            "{name}: row {record} does not have the header's {width} cells"
        );
        row.resize(width, String::new());
        for &at in &left_out {
            row.insert(at, String::new());
        }
        sink.push(usize::try_from(record)?, &row)
    })?;
    ensure!(header_read, "{name}: the header is not the contract's");
    Ok(())
}

/// One data part split at `delimiter` with no quoting (`member.quoting: none`).
///
/// Its lines are as Python's `str.splitlines` gives them: refused unless the first line (without a
/// byte order mark) is `header` exactly and every other line has the header's width. A line of
/// white space is left out and still counted; a row's line number is its line's (the header is
/// line 1).
fn push_split(
    sink: &mut RowSink<'_>,
    text: &str,
    header: &[String],
    delimiter: &str,
    name: &str,
) -> anyhow::Result<()> {
    let mut lines = py_splitlines(text).into_iter();
    let found = lines.next().map(|line| {
        line.trim_start_matches('\u{feff}')
            .split(delimiter)
            .collect::<Vec<_>>()
    });
    ensure!(
        found.as_deref().is_some_and(|found| found == header),
        "{name}: the header is not {}",
        header.join(delimiter)
    );
    for (offset, line) in lines.enumerate() {
        let number = offset + 2;
        if py_strip(line).is_empty() {
            continue;
        }
        let cells = line.split(delimiter).collect::<Vec<_>>();
        ensure!(
            cells.len() == header.len(),
            "{name}: line {number} has {} fields, the header {}",
            cells.len(),
            header.len()
        );
        sink.push(number, &cells)?;
    }
    Ok(())
}

/// The lines of `text` as Python's `str.splitlines` gives them: split at `\n`, `\r\n`, `\r` and
/// the other line boundaries Python knows, without the boundary and without a last empty line.
fn py_splitlines(text: &str) -> Vec<&str> {
    const BOUNDARIES: [char; 10] = [
        '\n', '\r', '\u{0b}', '\u{0c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}',
        '\u{2029}',
    ];
    let mut lines = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let Some(at) = rest.find(BOUNDARIES) else {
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

/// A zip member's name as written: zips from Windows tools store UTF-8 names without the flag.
pub fn member_name(member: &zip::read::ZipFile<'_, std::fs::File>) -> anyhow::Result<String> {
    match std::str::from_utf8(member.name_raw()) {
        Ok(name) => Ok(name.to_owned()),
        Err(_) => Ok(member.name()?.into_owned()),
    }
}

/// What Python's `str()` makes of a 표준데이터 field.
fn page_cell(value: Option<&Value>) -> anyhow::Result<String> {
    Ok(match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) if number.is_i64() || number.is_u64() => number.to_string(),
        Some(other) => bail!("a field is neither text nor a whole number: {other}"),
    })
}

/// One 표준데이터 pass: the collector's raw lines, one `columns` answer (`totalCount`), then each
/// `rows` answer (a JSON array of rows keyed by column code). A row's fields go in header order
/// (an absent or null field is empty); row n is numbered n + 1, as a CSV line would be.
fn push_pages(sink: &mut RowSink<'_>, path: &Path, header: &[String]) -> anyhow::Result<()> {
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path)?)
        .read_to_string(&mut text)
        .context("the pass is not gzip UTF-8 text")?;
    let mut total = None;
    let mut rows = 0_usize;
    for line in text.lines() {
        if py_strip(line).is_empty() {
            continue;
        }
        let answer: Value = serde_json::from_str(line)?;
        let body: Value = serde_json::from_str(
            answer["body"]
                .as_str()
                .context("an answer has no body text")?,
        )?;
        if answer["kind"] == "columns" {
            total = Some(match &body["totalCount"] {
                Value::String(count) => count.trim().parse::<usize>()?,
                count => usize::try_from(count.as_u64().context("totalCount is no count")?)?,
            });
            continue;
        }
        let Some(items) = body.as_array().filter(|_| answer["kind"] == "rows") else {
            bail!("a line is neither the column list nor a page of rows");
        };
        for item in items {
            let item = item.as_object().context("a row is not an object")?;
            let extra = item
                .keys()
                .filter(|name| !header.contains(name))
                .collect::<std::collections::BTreeSet<_>>();
            ensure!(
                extra.is_empty(),
                "the answer has fields the contract header does not name: {extra:?}"
            );
            rows += 1;
            let cells = header
                .iter()
                .map(|name| page_cell(item.get(name)))
                .collect::<anyhow::Result<Vec<_>>>()?;
            sink.push(rows + 1, &cells)?;
        }
    }
    ensure!(
        Some(rows) == total,
        "{rows} rows, but the column list reports {total:?}"
    );
    Ok(())
}

/// Reads the file at `path` as `file_rows`; returns how many data rows it holds, and how many records of blank
/// cells it left out.
///
/// # Errors
/// The file does not decode strictly in the contract's encoding, a header is not the contract's,
/// a row has another width, a zip holds no member (or more than the one) the contract names, or a
/// pass's rows are not the total it reports.
pub fn read_file(
    stage: &DuckDbParquetStage,
    file: &FileEntry,
    path: &Path,
) -> anyhow::Result<FileRows> {
    let layout = file.csv_layout()?;
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE file_rows (_row BIGINT NOT NULL, source_line_number INTEGER NOT NULL, cells VARCHAR NOT NULL)",
    )?;
    let mut sink = RowSink {
        appender: connection.appender("file_rows")?,
        rows: 0,
        blank: 0,
        before: 0,
        last: 0,
    };
    let slug = &file.slug;
    match file.format()? {
        "standard_pages" => {
            push_pages(&mut sink, path, &layout.header).with_context(|| slug.clone())?;
        }
        "csv" => {
            let encoding = text(&file.entry["encoding"], "encoding")?;
            let text = decode(&std::fs::read(path)?, encoding).with_context(|| slug.clone())?;
            push_csv(stage, &mut sink, &text, &layout, slug)?;
        }
        "zip" => {
            let member = &file.entry["member"];
            let pattern = text(&member["name_pattern"], "member.name_pattern")?;
            let every = member["every_match"].as_bool().unwrap_or(false);
            let only = member["only_member"].as_bool().unwrap_or(false);
            let pattern = regex::Regex::new(pattern)?;
            let mut archive = zip::ZipArchive::new(std::fs::File::open(path)?)?;
            let mut found = 0_usize;
            let mut names = Vec::new();
            for index in 0..archive.len() {
                let mut entry = archive.by_index(index)?;
                let name = member_name(&entry)?;
                if !name.ends_with('/') {
                    names.push(name.clone());
                }
                if !pattern.is_match(&name) {
                    continue;
                }
                found += 1;
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes)?;
                let text = decode_in(&bytes, &member["encoding"])
                    .with_context(|| format!("{slug} {name}"))?;
                drop(bytes);
                let part = format!("{slug} {name}");
                sink.before = sink.last;
                match file.split_by()? {
                    Some(delimiter) => {
                        push_split(&mut sink, &text, &layout.header, &delimiter, &part)?;
                    }
                    None => push_csv(stage, &mut sink, &text, &layout, &part)?,
                }
                connection.execute_batch(&format!(
                    "CREATE OR REPLACE TEMP MACRO member_name() AS {}; \
                     CREATE OR REPLACE TEMP MACRO member_capture() AS {}",
                    literal(&name),
                    pattern
                        .captures(&name)
                        .and_then(|found| found.get(1))
                        .map_or_else(
                            || "NULL::VARCHAR".to_owned(),
                            |group| literal(group.as_str())
                        )
                ))?;
            }
            ensure!(
                !only || names.len() == 1,
                "{slug}: expected the zip to hold only its member, found {:?}",
                names.iter().take(3).collect::<Vec<_>>()
            );
            ensure!(
                found > 0 && (found == 1 || every),
                "{slug}: expected {} matching {pattern}, found {found}",
                if every { "members" } else { "one member" }
            );
        }
        other => bail!("{slug}: no reader of the format {other:?}"),
    }
    sink.appender.flush()?;
    Ok(FileRows {
        rows: u64::try_from(sink.rows)?,
        blank: sink.blank,
    })
}

/// The planned file's values as `DuckDB` macros a contract's SQL may read.
///
/// For `silver_columns` and `snapshot_id`: `object_key()`, `bronze_file_key()` (the content-addressed key's `file_key`
/// group, when the entry names `bronze_key`), and the ledger's `provider_updated_at()`,
/// `collected_at()` and `edition_year()` as written (NULL when the ledger names none). [`read_file`] makes
/// `member_name()` and `member_capture()` of a zip's member.
///
/// # Errors
/// `DuckDB` fails, or the key is not the entry's pattern.
pub fn file_values(
    stage: &DuckDbParquetStage,
    file: &FileEntry,
    planned: &PlannedFile,
) -> anyhow::Result<()> {
    let ledger = |name: &str| {
        planned.ledger[name]
            .as_str()
            .map_or_else(|| "NULL::VARCHAR".to_owned(), literal)
    };
    let file_key = file.entry["bronze_key"]["pattern"]
        .as_str()
        .map(|pattern| -> anyhow::Result<String> {
            Ok(literal(
                regex::Regex::new(pattern)?
                    .captures(&planned.object_key)
                    .and_then(|found| found.name("file_key"))
                    .with_context(|| format!("{:?} names no file key", planned.object_key))?
                    .as_str(),
            ))
        })
        .transpose()?
        .unwrap_or_else(|| "NULL::VARCHAR".to_owned());
    stage
        .connection()
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP MACRO object_key() AS {}; \
             CREATE OR REPLACE TEMP MACRO bronze_file_key() AS {file_key}; \
             CREATE OR REPLACE TEMP MACRO provider_updated_at() AS {}; \
             CREATE OR REPLACE TEMP MACRO collected_at() AS {}; \
             CREATE OR REPLACE TEMP MACRO edition_year() AS {};",
            literal(&planned.object_key),
            ledger("provider_updated_at"),
            ledger("collected_at"),
            ledger("edition_year"),
        ))
        .with_context(|| format!("DuckDB failed to name the values of {}", planned.object_key))
}

/// The edition id of the planned file: the entry's `snapshot_id` over [`file_values`], else
/// [`edition_id`].
///
/// # Errors
/// As [`edition_id`], or the expression is NULL or fails.
pub fn snapshot_of(
    stage: &DuckDbParquetStage,
    file: &FileEntry,
    contract: &LakehouseTableContract,
    planned: &PlannedFile,
) -> anyhow::Result<String> {
    match file.snapshot_sql() {
        Some(sql) => stage
            .connection()
            .query_row(&format!("SELECT ({sql})::VARCHAR"), [], |row| {
                row.get::<_, Option<String>>(0)
            })?
            .with_context(|| format!("{}: the snapshot id is NULL", planned.object_key)),
        None => edition_id(file, contract, planned),
    }
}
