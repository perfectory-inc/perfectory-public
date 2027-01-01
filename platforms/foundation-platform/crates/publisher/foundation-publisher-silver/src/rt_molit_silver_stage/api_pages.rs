//! The data.go.kr RTMS API pages of one (kind, 계약 달) as the export's records (W101c, coordinator
//! 2026-12-02: `silver.real_transaction` reads the API Bronze).
//!
//! The RTMS lane lands one object per (kind, month): JSON lines, one per page asked, each with the
//! page's raw `body`. Here every item of every page becomes one record of the tables the export's
//! reader leaves (`rt_header_<i>`, `rt_cells_<i>`, `rt_records_<i>`, `rt_line_rejects_<i>`), its
//! fields named by the bulk export's headers through the RTMS contract's `silver.fields`, so
//! `names.sql`, `lots.sql` and the placement read both sources alike. The 시군구 cell is the full
//! name the 법정동 code snapshot gives the item's 시군구 code, then its `umdNm`: the placement's
//! `address_codes` resolves it as it resolves the export's. An item whose 시군구 code the snapshot
//! does not hold, or whose full name `address_codes` does not hold, is rejected with that reason.

use std::{collections::BTreeMap, collections::BTreeSet, io::Read as _};

use anyhow::Context;
use serde_json::Value;

use super::{names_sql, plain, PlannedObject, Read, RtMolitSource, COLUMNS_SQL};

/// The RTMS lane's source contract, compiled in.
const RTMS_CONTRACT: &str = include_str!(
    "../../../../../datasets/sources/real-transaction-open-api/data-go-kr-rtms.contract.json"
);
/// The Bronze source prefix of the RTMS lane's objects.
pub const API_SOURCE_PREFIX: &str = "datagokr__";
/// The export's headers this reader writes besides the mapped fields.
const ROW_NUMBER: &str = "NO";
const ADDRESS: &str = "시군구";
const DEAL_MONTH: &str = "계약년월";
const DEAL_DAY: &str = "계약일";
/// The result codes of a page that answered (`000`, or `03` for a month with no deal).
const ANSWERED: [&str; 2] = ["000", "03"];

/// `data-go-kr-rtms.contract.json` `silver`: how an item's fields take the export's headers.
#[derive(Clone, Debug)]
pub struct ApiFieldMap {
    sigungu_field: String,
    dong_field: String,
    year_field: String,
    month_field: String,
    day_field: String,
    rent_header: String,
    rent_field: String,
    rent_zero: String,
    rent_otherwise: String,
    rent_kinds: BTreeSet<String>,
    /// Per kind, (API field, export header) in the contract's order.
    fields: BTreeMap<String, Vec<(String, String)>>,
}

impl ApiFieldMap {
    /// The map compiled into the binary.
    ///
    /// # Errors
    /// The contract is not JSON or misses a field this reader reads.
    pub fn compiled() -> anyhow::Result<Self> {
        let contract: Value = serde_json::from_str(RTMS_CONTRACT)
            .context("data-go-kr-rtms.contract.json is not JSON")?;
        let silver = &contract["silver"];
        let text = |value: &Value, name: &str| -> anyhow::Result<String> {
            Ok(value[name]
                .as_str()
                .with_context(|| format!("the RTMS contract's silver has no {name}"))?
                .to_owned())
        };
        let rent = &silver["rent_kind"];
        let mut fields = BTreeMap::new();
        for (kind, map) in silver["fields"]
            .as_object()
            .context("the RTMS contract's silver has no fields")?
        {
            let pairs = map
                .as_object()
                .with_context(|| format!("silver.fields.{kind} is not an object"))?
                .iter()
                .map(|(field, header)| {
                    Ok((
                        field.clone(),
                        header
                            .as_str()
                            .with_context(|| {
                                format!("silver.fields.{kind}.{field} is not a header")
                            })?
                            .to_owned(),
                    ))
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            fields.insert(kind.clone(), pairs);
        }
        Ok(Self {
            sigungu_field: text(silver, "sigungu_field")?,
            dong_field: text(silver, "dong_field")?,
            year_field: text(silver, "year_field")?,
            month_field: text(silver, "month_field")?,
            day_field: text(silver, "day_field")?,
            rent_header: text(rent, "header")?,
            rent_field: text(rent, "field")?,
            rent_zero: text(rent, "zero")?,
            rent_otherwise: text(rent, "otherwise")?,
            rent_kinds: rent["kinds"]
                .as_array()
                .context("silver.rent_kind has no kinds")?
                .iter()
                .filter_map(|kind| kind.as_str().map(str::to_owned))
                .collect(),
            fields,
        })
    }

    /// The kinds the map names.
    #[must_use]
    pub fn kinds(&self) -> BTreeSet<&str> {
        self.fields.keys().map(String::as_str).collect()
    }

    /// The headers an item of `kind` fills, in order: the row number, the address, the mapped
    /// fields, the rent kind where it is derived, then the month and the day.
    fn headers(&self, kind: &str) -> anyhow::Result<Vec<String>> {
        let mapped = self
            .fields
            .get(kind)
            .with_context(|| format!("the RTMS contract maps no fields of {kind}"))?;
        let mut headers = vec![ROW_NUMBER.to_owned(), ADDRESS.to_owned()];
        for (_, header) in mapped {
            if !headers.contains(header) {
                headers.push(header.clone());
            }
        }
        if self.rent_kinds.contains(kind) && !headers.contains(&self.rent_header) {
            headers.push(self.rent_header.clone());
        }
        headers.extend([DEAL_MONTH.to_owned(), DEAL_DAY.to_owned()]);
        Ok(headers)
    }

    /// The fields an item carries that the map reads for something: mapped or one of the five.
    fn read_fields(&self, kind: &str) -> BTreeSet<&str> {
        self.fields
            .get(kind)
            .map(|pairs| {
                pairs
                    .iter()
                    .map(|(field, _)| field.as_str())
                    .collect::<BTreeSet<_>>()
            })
            .unwrap_or_default()
            .into_iter()
            .chain([
                self.sigungu_field.as_str(),
                self.dong_field.as_str(),
                self.year_field.as_str(),
                self.month_field.as_str(),
                self.day_field.as_str(),
            ])
            .collect()
    }
}

/// An item's field as text: a string as written, a number in its JSON form, nothing as ''.
fn cell(item: &Value, field: &str) -> String {
    match item.get(field) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

/// The items of one page's `body`, or why the page is not an answered page.
fn page_items(body: &str) -> Result<Vec<Value>, String> {
    let body: Value =
        serde_json::from_str(body).map_err(|error| format!("a page body is not JSON: {error}"))?;
    let response = &body["response"];
    let code = response["header"]["resultCode"]
        .as_str()
        .unwrap_or_default();
    if !ANSWERED.contains(&code) {
        return Err(format!("a page answered {code:?}"));
    }
    Ok(match &response["body"]["items"] {
        Value::Object(items) => match items.get("item") {
            Some(Value::Array(list)) => list.clone(),
            Some(single @ Value::Object(_)) => vec![single.clone()],
            _ => Vec::new(),
        },
        // An empty month writes `items` as "" or leaves it out.
        _ => Vec::new(),
    })
}

/// The reasons a deal is rejected for an address the code list does not hold: its 시군구 code, or its
/// 법정동 name under that 시군구 (the source's own slips, such as a dong under the wrong 시군구). A 리
/// written with its hanja is no slip: the list names a 리 two places share that way, `가리(加)`, and
/// the address key reads MOLIT's `가리 (加)` as the same name (`placement::ADDRESS_KEY_MACRO`; until
/// 2026-12-10 it did not, and 3,736 deals were rejected). Each is that deal's reject, never its export's: an API object has no
/// lines of its own to be broken, so they do not count toward `max_rejected_share`
/// (one such deal quarantined whole months of 공장·창고 trades, W121g 2026-12-09).
pub(super) const UNPLACED_REASONS: [&str; 2] =
    ["sigungu_code_not_found", "legal_dong_name_not_found"];

/// One item as the export's record: its cells, or why it is rejected.
struct Item {
    raw: String,
    cells: Result<Vec<String>, String>,
}

/// One item's cells under `headers`: the address from its 시군구's full `name` and its dong, its mapped
/// fields, the derived rent kind of a rent kind, the month and the day.
fn item_cells(
    item: &Value,
    kind: &str,
    map: &ApiFieldMap,
    mapped: &[(String, String)],
    name: &str,
    headers: &[String],
) -> Vec<String> {
    let mut values = BTreeMap::new();
    values.insert(
        ADDRESS.to_owned(),
        format!("{name} {}", cell(item, &map.dong_field).trim()),
    );
    for (field, header) in mapped {
        values.insert(header.clone(), cell(item, field));
    }
    if map.rent_kinds.contains(kind) {
        // A rent left blank, or no number, says neither 전세 nor 월세.
        let rent = cell(item, &map.rent_field).replace(',', "");
        if let Ok(rent) = rent.trim().parse::<i64>() {
            let word = if rent == 0 {
                &map.rent_zero
            } else {
                &map.rent_otherwise
            };
            values.insert(map.rent_header.clone(), word.clone());
        }
    }
    let year = cell(item, &map.year_field);
    let month = cell(item, &map.month_field);
    let deal_month = match (year.trim().parse::<u32>(), month.trim().parse::<u32>()) {
        (Ok(year), Ok(month)) => format!("{year:04}{month:02}"),
        _ => format!("{}{}", year.trim(), month.trim()),
    };
    values.insert(DEAL_MONTH.to_owned(), deal_month);
    values.insert(DEAL_DAY.to_owned(), cell(item, &map.day_field));
    headers
        .iter()
        .map(|header| values.get(header).cloned().unwrap_or_default())
        .collect()
}

/// The items of the object's pages, in page and item order, or why the object is refused whole.
fn items_of(
    text: &str,
    kind: &str,
    map: &ApiFieldMap,
    sigungu_names: &BTreeMap<String, String>,
    headers: &[String],
    unread: &mut BTreeSet<String>,
) -> Result<Vec<Item>, String> {
    let read = map.read_fields(kind);
    let mapped = map.fields.get(kind).cloned().unwrap_or_default();
    let mut items = Vec::new();
    for (number, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let page: Value = serde_json::from_str(line)
            .map_err(|error| format!("line {} is not a page: {error}", number + 1))?;
        if page["http_status"].as_u64() != Some(200) {
            return Err(format!(
                "line {} is a page that answered HTTP {}",
                number + 1,
                page["http_status"]
            ));
        }
        let body = page["body"]
            .as_str()
            .ok_or_else(|| format!("line {} holds no body", number + 1))?;
        for item in page_items(body)? {
            if let Value::Object(fields) = &item {
                unread.extend(
                    fields
                        .keys()
                        .filter(|field| !read.contains(field.as_str()))
                        .cloned(),
                );
            }
            let raw = item.to_string();
            let sigungu = cell(&item, &map.sigungu_field).trim().to_owned();
            let cells = sigungu_names.get(&sigungu).map_or_else(
                || Err(format!("sigungu_code_not_found: {sigungu}")),
                |name| Ok(item_cells(&item, kind, map, &mapped, name, headers)),
            );
            items.push(Item { raw, cells });
        }
    }
    Ok(items)
}

/// The full names the newest 법정동 snapshot (`code_names`) gives each 시군구 code (its first five
/// digits), as address keys (`placement::ADDRESS_KEY_MACRO`, which `load_reference` put on the stage).
fn sigungu_names(connection: &duckdb::Connection) -> anyhow::Result<BTreeMap<String, String>> {
    let rows = connection
        .prepare(
            "SELECT substr(region_cd, 1, 5), rt_address_key(full_name) FROM code_names \
             WHERE length(region_cd) = 10 AND substr(region_cd, 6) = '00000' AND substr(region_cd, 3, 3) <> '000'",
        )?
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().collect())
}

/// Reads one API object into the export reader's tables and names its rows (`names.sql`).
///
/// Or says why the object is refused whole. Runs after the 법정동 tables are on the stage
/// (`load_reference`): it reads `code_names` and `address_codes`.
///
/// # Errors
/// Returns a `DuckDB` failure, or an object that cannot be read from disk.
// `{i}` and the other names in braces are placeholders of the SQL text, not format arguments.
#[allow(clippy::literal_string_with_formatting_args)]
pub(super) fn read_api_pages(
    connection: &duckdb::Connection,
    object: &PlannedObject,
    source: &RtMolitSource,
    map: &ApiFieldMap,
    index: usize,
) -> anyhow::Result<Result<Read, String>> {
    plain(&object.object_key, "the object key")?;
    plain(&object.dataset, "the dataset")?;
    plain(&object.month, "the month")?;
    let bytes = std::fs::read(&object.path)
        .with_context(|| format!("cannot read {}", object.path.display()))?;
    let mut text = String::new();
    if flate2::read::GzDecoder::new(bytes.as_slice())
        .read_to_string(&mut text)
        .is_err()
    {
        return Ok(Err(
            "the object is not gzip-compressed UTF-8 JSON lines".to_owned()
        ));
    }
    drop(bytes);
    let kind = object.dataset.as_str();
    let headers = map.headers(kind)?;
    let names = sigungu_names(connection)?;
    let mut unread = BTreeSet::new();
    let items = match items_of(&text, kind, map, &names, &headers, &mut unread) {
        Ok(items) => items,
        Err(reason) => return Ok(Err(reason)),
    };
    drop(text);
    let suffix = index.to_string();
    connection.execute_batch(COLUMNS_SQL)?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE rt_cells_{suffix} (record BIGINT NOT NULL, idx INTEGER NOT NULL, value VARCHAR);
         CREATE OR REPLACE TEMP TABLE rt_records_{suffix} (record BIGINT NOT NULL, cells BIGINT NOT NULL,
           first_cell VARCHAR, blank BOOLEAN NOT NULL, raw_line VARCHAR, source_line_number INTEGER NOT NULL);
         CREATE OR REPLACE TEMP TABLE rt_line_rejects_{suffix} (record BIGINT NOT NULL, reason VARCHAR NOT NULL);"
    ))?;
    {
        let mut cells = connection.appender(&format!("rt_cells_{suffix}"))?;
        let mut records = connection.appender(&format!("rt_records_{suffix}"))?;
        let mut rejects = connection.appender(&format!("rt_line_rejects_{suffix}"))?;
        for (idx, header) in headers.iter().enumerate() {
            cells.append_row(duckdb::params![1_i64, i32::try_from(idx)?, header])?;
        }
        let width = i64::try_from(headers.len())?;
        for (position, item) in items.iter().enumerate() {
            let record = i64::try_from(position)? + 2;
            let number = (record - 1).to_string();
            // An item's line is its place in the object, pages in their order: the rejected table's
            // key with the object (one page holds up to 1,000 items, so the page's line is not one).
            let line = i32::try_from(record - 1)?;
            records.append_row(duckdb::params![
                record, width, number, false, item.raw, line
            ])?;
            match &item.cells {
                Ok(values) => {
                    for (idx, value) in values.iter().enumerate() {
                        let value = if idx == 0 {
                            number.as_str()
                        } else {
                            value.as_str()
                        };
                        cells.append_row(duckdb::params![record, i32::try_from(idx)?, value])?;
                    }
                }
                Err(reason) => {
                    cells.append_row(duckdb::params![record, 0_i32, number])?;
                    rejects.append_row(duckdb::params![record, reason])?;
                }
            }
        }
        cells.flush()?;
        records.flush()?;
        rejects.flush()?;
    }
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE rt_header_{suffix} AS SELECT idx, value AS name FROM rt_cells_{suffix} WHERE record = 1;
             INSERT INTO rt_line_rejects_{suffix}
               SELECT c.record, 'legal_dong_name_not_found: ' || rt_address_key(c.value)
               FROM rt_cells_{suffix} c JOIN rt_header_{suffix} h ON h.idx = c.idx AND h.name = '{ADDRESS}'
               WHERE c.record > 1
                 AND c.record NOT IN (SELECT record FROM rt_line_rejects_{suffix})
                 AND rt_address_key(c.value) NOT IN (SELECT _address FROM address_codes WHERE _address IS NOT NULL);"
        ))
        .with_context(|| format!("DuckDB failed to read the pages of {}", object.object_key))?;
    connection
        .execute_batch(&names_sql(object, source, &suffix)?)
        .with_context(|| format!("DuckDB failed to name the rows of {}", object.object_key))?;
    Ok(Ok(counted(connection, &suffix, unread)?))
}

/// The export's rows, its rejected lines and, of those, the deals whose address is not held.
fn counted(
    connection: &duckdb::Connection,
    suffix: &str,
    unread: BTreeSet<String>,
) -> anyhow::Result<Read> {
    let count = |table: &str, filter: &str| -> anyhow::Result<u64> {
        let rows: i64 = connection.query_row(
            &format!("SELECT count(*) FROM {table}_{suffix} WHERE {filter}"),
            [],
            |row| row.get(0),
        )?;
        Ok(u64::try_from(rows)?)
    };
    let unplaced = UNPLACED_REASONS
        .iter()
        .map(|reason| format!("starts_with(reason, '{reason}')"))
        .collect::<Vec<_>>()
        .join(" OR ");
    Ok(Read {
        rows: count("rt_parsed", "true")?,
        rejected: count("rt_rejected_lines", "true")?,
        unplaced: count("rt_rejected_lines", &unplaced)?,
        unrepresented: unread.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests;
