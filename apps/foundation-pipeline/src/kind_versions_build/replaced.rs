//! What a shadow reads of the replaced table's build: the edition it served.

use super::*;

/// The served edition the replaced table's build `build` served, when that build records none:
/// what the stage's rule reads of its rows ([`KindVersionsStage::replaced_edition_sql`], the one
/// edition the served boundaries' source rows carry).
///
/// # Errors
/// Returns an error when the table cannot be read at `build`, or its rows carry no one plain
/// edition.
pub(super) fn replaced_edition(
    work: &Path,
    replaced: &str,
    build: i64,
    sql: &str,
) -> anyhow::Result<String> {
    let editions = replaced_value(work, replaced, build, sql)?
        .with_context(|| format!("{replaced} build {build} holds no row of an edition"))?;
    ensure!(
        !editions.contains(',')
            && !editions.is_empty()
            && editions
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte)),
        "{replaced} build {build} holds the editions {editions:?}, not one"
    );
    Ok(editions)
}

/// One text value of the replaced table's build `build`: `select` over `@rows@`, its rows then.
fn replaced_value(
    work: &Path,
    replaced: &str,
    build: i64,
    select: &str,
) -> anyhow::Result<Option<String>> {
    ensure!(
        replaced
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || matches!(byte, b'_' | b'.')),
        "{replaced} is not a plain table name"
    );
    let duck = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    let rows = foundation_publisher_silver::duckdb_parquet_stage::table_at(
        replaced,
        lakehouse_infrastructure::SnapshotPin::tagged(
            build,
            lakehouse_infrastructure::reader_tag!("foundation-gold-build"),
        ),
    )?;
    Ok(duck
        .connection()
        .query_row(&select.replace("@rows@", &rows), [], |row| row.get(0))?)
}
