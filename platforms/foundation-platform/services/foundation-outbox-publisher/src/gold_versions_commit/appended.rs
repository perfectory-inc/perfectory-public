//! The rows a commit appends.
use super::*;

/// The statement that leaves in `appended` the rows `built` adds over `current_rows`: the row of a new key, or of one
/// whose content ([`LakehouseTableContract::content_columns`]) differs, with this commit's `version_seq`, and for a key
/// `built` no longer holds its last current row, marked `removed` and stamped with this commit's lineage.
pub(crate) fn appended_sql(commit: &Commit<'_>) -> anyhow::Result<String> {
    let keys = commit.key()?;
    let (first, key) = (keys[0], keys.join(", "));
    // A removal marker's stamp, as the column's type holds it.
    let stamped = |column: &str, value: &str| {
        let timestamp = commit
            .versions
            .columns
            .iter()
            .any(|known| known.name == column && known.logical_type == "timestamp");
        if timestamp {
            format!("CAST('{value}' AS TIMESTAMPTZ) AS {column}")
        } else {
            format!("'{value}' AS {column}")
        }
    };
    let stamps = [&commit.source_snapshot_id, &commit.published_at_utc];
    ensure!(
        stamps.iter().all(|stamp| !stamp.contains(['\'', '\\'])),
        "a stamp holds a quote"
    );
    let columns = commit.built_columns();
    let removed_columns = columns
        .iter()
        .map(|column| match *column {
            "source_snapshot_id" => stamped("source_snapshot_id", &commit.source_snapshot_id),
            "published_at_utc" => stamped("published_at_utc", &commit.published_at_utc),
            other => format!("c.{other}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let built_columns = columns
        .iter()
        .map(|column| format!("b.{column}"))
        .collect::<Vec<_>>()
        .join(", ");
    let differs = std::iter::once(format!("c.{first} IS NULL"))
        .chain(
            commit
                .versions
                .content_columns()
                .iter()
                .map(|column| format!("c.{column} IS DISTINCT FROM b.{column}")),
        )
        .collect::<Vec<_>>()
        .join(" OR ");
    let sequence = commit.version_seq;
    Ok(format!(
        "CREATE OR REPLACE TABLE appended AS \
         SELECT {built_columns}, CAST({sequence} AS BIGINT) AS version_seq, CAST(NULL AS VARCHAR) AS row_state, \
                CASE WHEN c.{first} IS NULL THEN 'added' ELSE 'changed' END AS change \
         FROM built b LEFT JOIN current_rows c USING ({key}) \
         WHERE {differs} \
         UNION ALL \
         SELECT {removed_columns}, CAST({sequence} AS BIGINT) AS version_seq, 'removed' AS row_state, 'removed' AS change \
         FROM current_rows c ANTI JOIN built b USING ({key});"
    ))
}
