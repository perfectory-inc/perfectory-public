//! The one build of the served boundaries: a layer's own SQL over what its stage loaded.

use anyhow::{ensure, Context as _};
use duckdb::Connection;

/// Builds `built`, of geometries in `srid`, by `sql` from the edition at the snapshot `silver` and returns its rows.
///
/// # Errors
/// Returns an error when `DuckDB` refuses a statement or nothing would be served.
pub fn build_served(
    connection: &Connection,
    sql: &str,
    srid: i32,
    silver: i64,
    published_at_utc: &str,
) -> anyhow::Result<u64> {
    ensure!(
        published_at_utc
            .bytes()
            .all(|byte| byte.is_ascii_digit() || b"-:TZ".contains(&byte)),
        "{published_at_utc:?} is not an instant"
    );
    connection
        .execute_batch(
            &sql.replace("@srid@", &srid.to_string())
                .replace("@silver@", &silver.to_string())
                .replace("@published@", published_at_utc),
        )
        .context("DuckDB failed to build them")?;
    let rows: i64 = connection.query_row("SELECT count(*) FROM built", [], |row| row.get(0))?;
    ensure!(
        rows > 0,
        "the served set is empty; a bake of nothing would erase the layer"
    );
    Ok(u64::try_from(rows)?)
}
