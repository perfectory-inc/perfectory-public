//! The current rows of a regionally spooled row set ([`KindVersionsStage::current_rows_per_region`]),
//! chosen when a 시도 loads, one 시군구 at a time.

use std::path::Path;

use anyhow::{ensure, Context};
use duckdb::Connection;

use super::{fill, regional_rule, sql_dir, RowSet, PART_DIGITS, REGIONAL_LOAD_SOURCE};

/// One 시도 of a regionally spooled row set: its current rows by the contract's rule, on served
/// PNUs only, as `pnu` and the set's columns. A source that forbids ties is refused when a key of
/// the 시도 ties.
pub(super) fn regional_rows(
    connection: &Connection,
    set: &RowSet,
    part: &str,
    served: &str,
    distinct: &str,
) -> anyhow::Result<String> {
    let (latest, rule) = regional_rule(set)?;
    let kept = set
        .columns
        .iter()
        .enumerate()
        .map(|(index, (_, column))| format!("{column} AS foundation_kept_{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let renamed = rule
        .iter()
        .enumerate()
        .map(|(index, column)| format!("rule_{index} AS {column}"))
        .collect::<Vec<_>>()
        .join(", ");
    let relation = fill(
        REGIONAL_LOAD_SOURCE,
        &[("kept", &kept), ("rule", &renamed), ("part", part)],
    );
    if !latest.keep_ties {
        let keys = latest.key.join(", ");
        let (rows, keyed): (i64, i64) = connection.query_row(
            &format!(
                "SELECT count(*), count(DISTINCT ({keys})) FROM ({})",
                latest.current_rows_sql(&relation, latest.key, "TRUE")
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        ensure!(
            rows == keyed,
            "{} holds {} current rows tied on their version order",
            set.source,
            rows - keyed
        );
    }
    let mut projected = vec!["foundation_served_pnu".to_owned()];
    projected.extend((0..set.columns.len()).map(|index| format!("foundation_kept_{index}")));
    let projected = projected.iter().map(String::as_str).collect::<Vec<_>>();
    let columns = set
        .columns
        .iter()
        .enumerate()
        .map(|(index, (_, column))| format!("foundation_kept_{index} AS {column}"))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "SELECT {distinct}foundation_served_pnu AS pnu, {columns} FROM ({}) \
         WHERE foundation_served_pnu IN (SELECT pnu FROM {served})",
        latest.current_rows_sql(&relation, &projected, "TRUE")
    ))
}

/// The directory beside a regional spool `<name>` that one 시도 of it is split into by 시군구 while
/// [`load_current_by_part`] chooses its current rows; removed when that ends.
pub(super) const BY_PART: &str = "__by_part";

/// Leaves `<set><suffix>`, the current rows of the regionally spooled row set `set` in `sido`, on
/// the served PNUs of `served<suffix>`; `false` when the 시도 holds none of its rows (nothing is
/// created).
///
/// The contract's rule ranks every version of a key, and its key names the PNU
/// ([`regional_rule`]), so a key's versions lie in one 시군구: the rule runs one 시군구 at a time
/// ([`PART_DIGITS`], as [`build_in_parts`] builds), never over a 시도. A rule over a whole 시도 held
/// every version of every key at once: on 2026-12-16 the 용도지역 build spilled past its
/// 15.3 GiB temp ceiling on 경기 (`silver.land_use_plan` keeps every edition, 957,261,996 rows) and
/// never committed it. The 시도 is first split by 시군구 in one streaming `COPY`, so each 시군구's
/// rule reads only its own files.
///
/// # Errors
/// Returns an error when `DuckDB` refuses a statement, a key of a source that forbids ties ties,
/// or the split directory cannot be listed or removed.
pub(super) fn load_current_by_part(
    connection: &Connection,
    set: &RowSet,
    dir: &Path,
    suffix: &str,
    sido: &str,
) -> anyhow::Result<bool> {
    load_current_by_prefix(connection, set, dir, suffix, sido, PART_DIGITS)
}

/// [`load_current_by_part`] with parts of `digits` leading digits (a test's PNUs share their first
/// five).
pub(super) fn load_current_by_prefix(
    connection: &Connection,
    set: &RowSet,
    dir: &Path,
    suffix: &str,
    sido: &str,
    digits: usize,
) -> anyhow::Result<bool> {
    let name = format!("{}{suffix}", set.name);
    let dir_text = sql_dir(dir)?;
    let split_dir = dir.join(format!("{name}{BY_PART}"));
    if split_dir.exists() {
        std::fs::remove_dir_all(&split_dir)?;
    }
    let split_text = sql_dir(&split_dir)?;
    crate::duckdb_parquet_stage::in_any_order(connection, || {
        connection
            .execute_batch(&format!(
                "COPY (SELECT *, substr(pnu, 1, {digits}) AS part \
                 FROM read_parquet('{dir_text}/{name}/sido={sido}/*.parquet', hive_partitioning = false)) \
                 TO '{split_text}' (FORMAT parquet, COMPRESSION zstd, PARTITION_BY (part))"
            ))
            .with_context(|| format!("splitting {name} of 시도 {sido} by 시군구"))
    })?;
    let loaded = load_split(connection, set, &split_dir, suffix);
    if split_dir.exists() {
        std::fs::remove_dir_all(&split_dir)?;
    }
    loaded
}

/// [`load_current_by_part`]'s rule over each 시군구 directory (`part=<code>`) of `split_dir`, in
/// order, into `<set><suffix>`: the first creates it, the others insert.
fn load_split(
    connection: &Connection,
    set: &RowSet,
    split_dir: &Path,
    suffix: &str,
) -> anyhow::Result<bool> {
    let name = format!("{}{suffix}", set.name);
    let served = format!("served{suffix}");
    let distinct = if set.distinct { "DISTINCT " } else { "" };
    let split_text = sql_dir(split_dir)?;
    let mut parts = Vec::new();
    if split_dir.is_dir() {
        for entry in std::fs::read_dir(split_dir)? {
            let file_name = entry?.file_name();
            let part = file_name
                .to_str()
                .with_context(|| format!("a 시군구 directory of {name} is not UTF-8"))?;
            if part.starts_with("part=") {
                ensure!(
                    !part.contains('\''),
                    "the 시군구 directory {part:?} holds a quote"
                );
                parts.push(part.to_owned());
            }
        }
    }
    parts.sort();
    for (index, part) in parts.iter().enumerate() {
        let read =
            format!("read_parquet('{split_text}/{part}/*.parquet', hive_partitioning = false)");
        let rows = regional_rows(connection, set, &read, &served, distinct)?;
        let into = if index == 0 {
            format!("CREATE OR REPLACE TABLE {name} AS")
        } else {
            format!("INSERT INTO {name}")
        };
        connection.execute_batch(&format!("{into} {rows};"))?;
    }
    Ok(!parts.is_empty())
}
