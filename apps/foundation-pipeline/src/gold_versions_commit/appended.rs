//! The rows a commit appends.
use super::*;

/// The statement that leaves in `appended` the rows `built` adds over `current_rows`: a new or
/// changed key's row with this commit's `version_seq` ([`AppendedColumns`] are worked out here, and
/// a key under another rule of theirs is a changed one), and for a key `built` no longer holds its
/// last current row, marked `removed` and stamped with this commit's lineage.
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
    let removed_columns = commit
        .content_columns
        .iter()
        .map(|column| match *column {
            "source_snapshot_id" => stamped("source_snapshot_id", &commit.source_snapshot_id),
            "published_at_utc" => stamped("published_at_utc", &commit.published_at_utc),
            other => format!("c.{other}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let built_columns = commit
        .content_columns
        .iter()
        .map(|column| {
            commit
                .appended_columns
                .and_then(|appended| appended.values.iter().find(|(name, _)| name == column))
                .map_or_else(
                    || format!("b.{column}"),
                    |(name, sql)| format!("{sql} AS {name}"),
                )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let moved_rule = commit
        .appended_columns
        .map_or_else(String::new, |appended| {
            format!(" OR c.{0} IS DISTINCT FROM b.{0}", appended.rule)
        });
    let sequence = commit.version_seq;
    Ok(format!(
        "CREATE OR REPLACE TABLE appended AS \
         SELECT {built_columns}, CAST({sequence} AS BIGINT) AS version_seq, CAST(NULL AS VARCHAR) AS row_state, \
                CASE WHEN c.{first} IS NULL THEN 'added' ELSE 'changed' END AS change \
         FROM built b LEFT JOIN current_rows c USING ({key}) \
         WHERE c.{first} IS NULL OR c.row_digest IS DISTINCT FROM b.row_digest{moved_rule} \
         UNION ALL \
         SELECT {removed_columns}, CAST({sequence} AS BIGINT) AS version_seq, 'removed' AS row_state, 'removed' AS change \
         FROM current_rows c ANTI JOIN built b USING ({key});"
    ))
}
