//! The views of `silver.legal_dong_code_change` a `DuckDB` stage reads (root ADR-0145, ADR-0329).
//!
//! The SQL twins of `legal_dong_code_change_views.py`: every stage that reads the code change
//! table runs these texts, so the rule of which pairs are in force and which codes a renumbering
//! translates is written once on this side.

/// The version of the rows this module shapes for the lanes that use it (root ADR-0653): raise it in the change
/// that changes a row here. Every lane whose code reaches this module counts it in its code version, so Dagster
/// re-runs them; CI fails a change that moves a lane's fixture output without raising it.
pub const CODE_VERSION: &str = "1";

/// `pair_rows`: the pairs in force of `code_changes` (`legal_dong_code_change_views.pair_rows`).
pub const PAIR_ROWS_SQL: &str = include_str!("legal_dong_code_change_stage/pair_rows.sql");

/// `renumbering(src, dst)` from `pair_rows` and `served_codes(code)`
/// (`legal_dong_code_change_views.renumbered_into`).
pub const RENUMBERED_INTO_SQL: &str =
    include_str!("legal_dong_code_change_stage/renumbered_into.sql");

/// One pair in force of the code change table: a row of `pair_rows`.
#[derive(Clone, Debug, Default, Eq, PartialEq, PartialOrd, Ord)]
pub struct PairInForce {
    /// The code before.
    pub old_code: String,
    /// The code after.
    pub new_code: String,
    /// Its evidence (`official:*`, `derived:*`, `steward:*`).
    pub source: String,
    /// The earliest day a row of it names, `""` when none does.
    pub effective_date: String,
    /// `sido`, `sigungu`, `eupmyeondong`, `ri`.
    pub level: String,
}

/// [`PAIR_ROWS_SQL`] reading the relation `input` and leaving the table `output`.
///
/// For a stage whose connection holds another `code_changes` or `pair_rows` (the versions build keeps
/// its own; the resolver reads its own pin). The text is the one file, so the rule of which pairs are
/// in force stays written once (root ADR-0329 §1; W146: three stages had copied it).
#[must_use]
pub fn pair_rows_sql(input: &str, output: &str) -> String {
    PAIR_ROWS_SQL
        .replace("FROM code_changes", &format!("FROM {input}"))
        .replace(
            "TEMP TABLE pair_rows AS",
            &format!("TEMP TABLE {output} AS"),
        )
}

/// The pairs in force of `input` that `filter` (over `pair_rows`' columns) keeps, ordered.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn read_pairs_in_force(
    connection: &duckdb::Connection,
    input: &str,
    filter: &str,
) -> anyhow::Result<Vec<PairInForce>> {
    connection.execute_batch(&pair_rows_sql(input, "pairs_in_force_read"))?;
    let mut statement = connection.prepare(&format!(
        "SELECT old_code, new_code, source, effective_date, level FROM pairs_in_force_read \
         WHERE {filter} ORDER BY old_code, new_code, source"
    ))?;
    let rows = statement.query_map([], |row| {
        Ok(PairInForce {
            old_code: row.get(0)?,
            new_code: row.get(1)?,
            source: row.get(2)?,
            effective_date: row.get(3)?,
            level: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Python view's cases: a 1:1 pair translates either way into the served side; a split, a
    /// merge and a code the served edition holds are not translated.
    #[test]
    fn a_one_to_one_pair_translates_into_the_served_code_and_nothing_else_does(
    ) -> anyhow::Result<()> {
        let connection = duckdb::Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE code_changes AS SELECT * FROM (VALUES \
               ('pair', '9999910100', '9999920100', 'eupmyeondong', '2099-01-01', 'official:x'), \
               ('pair', '9999910200', '9999920200', 'eupmyeondong', '2099-01-01', 'official:x'), \
               ('pair', '9999910300', '9999920300', 'ri', '2099-01-01', 'official:x'), \
               ('pair', '9999910300', '9999920301', 'ri', '2099-01-01', 'official:x'), \
               ('pair', '9999910400', '9999920400', 'eupmyeondong', '2099-01-01', 'official:x'), \
               ('pair', '9999910401', '9999920400', 'eupmyeondong', '2099-01-01', 'official:x'), \
               ('pair', '9999910500', '9999920500', 'eupmyeondong', '2099-01-01', 'derived:children'), \
               ('supersession', '9999910500', '9999920500', 'eupmyeondong', '', 'official:x'), \
               ('pair', '9999910600', '9999920600', 'sigungu', '2099-01-01', 'official:x') \
             ) t(kind, old_code, new_code, level, effective_date, source); \
             CREATE TABLE served_codes AS SELECT * FROM (VALUES ('9999920100'), ('9999910200'), \
               ('9999920200'), ('9999920300'), ('9999920301'), ('9999920400'), ('9999920500'), \
               ('9999920600')) t(code);",
        )?;
        connection.execute_batch(PAIR_ROWS_SQL)?;
        connection.execute_batch(RENUMBERED_INTO_SQL)?;
        let pairs = connection
            .prepare("SELECT src, dst FROM renumbering ORDER BY src")?
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        // 10100 -> 20100 only: 10200 and 20200 are both served (never translated), 10300 split,
        // 10400/10401 merged, 10500's pair withdrawn, 10600 not a leaf level.
        assert_eq!(pairs, [("9999910100".to_owned(), "9999920100".to_owned())]);
        Ok(())
    }

    /// Incident class (W146, 2026-12-15): the rule of which pairs are in force (a `supersession`
    /// withdraws a pair unless a steward recorded it) was copied into the resolver's SQL, the
    /// boundary ids and the land lanes' 시도 calendar, so a change of the rule reached one stage and
    /// not the others. Only `pair_rows.sql` may spell it; every stage reads it through this module.
    #[test]
    fn only_pair_rows_sql_spells_which_pairs_are_in_force() -> anyhow::Result<()> {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let roots = [
            manifest.join("src"),
            manifest.join("../../../services/foundation-outbox-publisher/src"),
        ];
        let mut spelled = Vec::new();
        let mut pending: Vec<std::path::PathBuf> = roots.to_vec();
        while let Some(path) = pending.pop() {
            if path.is_dir() {
                for entry in std::fs::read_dir(&path)? {
                    pending.push(entry?.path());
                }
                continue;
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            let source = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("rs") || e.eq_ignore_ascii_case("sql"));
            let a_test = name == "tests.rs"
                || name.ends_with("_tests.rs")
                || name.starts_with("test_")
                || path.components().any(|c| c.as_os_str() == "tests");
            if !source
                || a_test
                || name == "pair_rows.sql"
                || name == "legal_dong_code_change_stage.rs"
            {
                continue;
            }
            let text = std::fs::read_to_string(&path)?;
            let code: String = text
                .lines()
                .filter(|line| {
                    !line.trim_start().starts_with("//") && !line.trim_start().starts_with("--")
                })
                .collect::<Vec<_>>()
                .join("\n");
            if (code.contains("'supersession'") || code.contains("\"supersession\""))
                && code.contains("steward:")
            {
                spelled.push(path.display().to_string());
            }
        }
        assert!(
            spelled.is_empty(),
            "read the pairs in force through legal_dong_code_change_stage, not a rule of your own: {spelled:?}"
        );
        Ok(())
    }

    /// The rule read under other names: a withdrawn derived pair is out, a steward's pair under the
    /// same supersession stays, and the dated row of a pair wins over its undated one.
    #[test]
    fn pairs_in_force_read_under_any_name_keep_a_stewards_pair_and_the_dated_row(
    ) -> anyhow::Result<()> {
        let connection = duckdb::Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE code_changes (kind VARCHAR); \
             CREATE TABLE my_changes AS SELECT * FROM (VALUES \
               ('pair', '9999910100', '9999920100', 'eupmyeondong', '', 'derived:children'), \
               ('supersession', '9999910100', '9999920100', 'eupmyeondong', '', 'official:x'), \
               ('pair', '9999910200', '9999920200', 'eupmyeondong', '', 'steward:someone'), \
               ('supersession', '9999910200', '9999920200', 'eupmyeondong', '', 'official:x'), \
               ('pair', '9999910300', '9999920300', 'ri', '', 'official:x'), \
               ('pair', '9999910300', '9999920300', 'ri', '20990101', 'official:x'), \
               ('pair', '9999900000', '9999800000', 'sido', '20990101', 'official:x') \
             ) t(kind, old_code, new_code, level, effective_date, source);",
        )?;
        let pairs = read_pairs_in_force(&connection, "my_changes", "level <> 'sido'")?;
        let found = pairs
            .iter()
            .map(|pair| {
                (
                    pair.old_code.as_str(),
                    pair.source.as_str(),
                    pair.effective_date.as_str(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            [
                ("9999910200", "steward:someone", ""),
                ("9999910300", "official:x", "20990101"),
            ]
        );
        // The caller's own `code_changes` is not touched.
        let held: i64 =
            connection.query_row("SELECT count(*) FROM code_changes", [], |row| row.get(0))?;
        assert_eq!(held, 0);
        Ok(())
    }
}
