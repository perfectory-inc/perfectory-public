//! The build of one 시도, one part at a time: the memory chunk of every Gold versions lane, here
//! once.
//!
//! The driver loads a 시도's tables; [`build_in_parts`] shows the stage's build one part of them at
//! a time under the same names, so no lane splits its own input and no statement holds a 시도. A
//! part is a 시군구, cut further by its 법정동 codes when it holds more than [`PART_ROWS`] rows.
//!
//! `DuckDB` spills a join, a sort, a window and a plain aggregate, so a read needs no part. A
//! document is `list(… ORDER BY …)`, which does not spill (v2.0 "How to Tune Workloads",
//! §Limitations): that is what the parts are for, and all they are for.

use anyhow::{ensure, Context};
use duckdb::Connection;

use crate::kind_versions_stage::{is_plain, laid_by, KindVersionsStage, PLACE_IDS};

/// The leading digits of a PNU, or of a place's unit, one part of a 시도's build shares: its 시군구.
pub const PART_DIGITS: usize = 5;

/// The leading digits a 시군구 past [`PART_ROWS`] is cut by: its 법정동 code (읍면동 and 리).
const CUT_DIGITS: usize = 10;

/// About how many rows, over every table a build reads, one part holds.
///
/// The largest 시군구 measured (1,299,963 owner rows and their parcels, 2026-11-24) builds inside a
/// gibibyte (`the_largest_sigungu_builds_inside_a_gibibyte`). 시도 differ 28 times in size and 시군구
/// as much, so a part is held by its rows, not by its code alone. A part passes this by at most the
/// rows of one 법정동, which is not cut.
const PART_ROWS: u64 = 1_500_000;

/// `build_part(part)`: the one part a build is shown, for a stage that must keep its documents to
/// the part ([`KindVersionsStage::part_tables`]); it is there only while [`build_in_parts`] builds.
pub const BUILD_PART: &str = "build_part";

/// How a build is cut: the digits of a part, and the rows past which a part is cut further.
pub(crate) struct Cut {
    /// The leading digits the rows of a part share (a test's PNUs share their first five).
    pub digits: usize,
    /// The rows of [`PART_ROWS`].
    pub rows: u64,
}

/// The suffix a 시도's table carries while a view of one part has its name.
const WHOLE_REGION: &str = "__region";

/// [`KindVersionsStage::build`] over the loaded 시도, one part at a time; returns the parts built.
///
/// A statement over a whole 시도 holds what does not spill (an ordered aggregate, a list) in
/// memory at once: on 2026-11-23 the ownership shadow passed its 4.3 GiB four times out of four
/// (15,345,613 owner rows in one 시도; its largest 시군구 has 1,299,963) and never had a first
/// commit. So every kind is built in parts, here, and no stage carries its own split.
///
/// # Errors
/// Returns the stage's refusal, or an error when `DuckDB` refuses a statement.
pub fn build_in_parts(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    all: bool,
    source_snapshot_id: &str,
    published_at_utc: &str,
) -> anyhow::Result<u64> {
    build_cut(
        stage,
        connection,
        all,
        source_snapshot_id,
        published_at_utc,
        &Cut {
            digits: PART_DIGITS,
            rows: PART_ROWS,
        },
    )
}

/// [`build_in_parts`] with its parts cut by `cut`.
///
/// The stage reads the same names: each table of the 시도 that has a `pnu` column (the served
/// parcels, the row sets, what `load_more` left, the place ids), or the unit of a kind kept per place
/// ([`laid_by`]), is renamed aside and a view of one
/// part's rows takes its name, then the tables take their names back, also when a part fails.
/// A partial run builds only the parts `targets` names.
pub(crate) fn build_cut(
    stage: &dyn KindVersionsStage,
    connection: &Connection,
    all: bool,
    source_snapshot_id: &str,
    published_at_utc: &str,
    cut: &Cut,
) -> anyhow::Result<u64> {
    let tables = tables(stage, connection)?;
    let (parts, digits) = parts(connection, &tables, laid_by(stage).0, all, cut)?;
    for table in &tables {
        connection.execute_batch(&format!(
            "ALTER TABLE {name} RENAME TO {name}{WHOLE_REGION};",
            name = table.name
        ))?;
    }
    let built = parts.iter().enumerate().try_for_each(|(index, part)| {
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {BUILD_PART} AS SELECT {} AS part;",
            part.sigungu.as_deref().map_or_else(|| "NULL::VARCHAR".to_owned(), text)
        ))?;
        for table in &tables {
            connection.execute_batch(&format!(
                "CREATE OR REPLACE VIEW {name} AS SELECT * FROM {name}{WHOLE_REGION} WHERE {} BETWEEN {} AND {};",
                table.code(digits),
                text(&part.first),
                text(&part.last),
                name = table.name
            ))?;
        }
        stage
            .build(connection, all, source_snapshot_id, published_at_utc)
            .with_context(|| format!("part {} of {} of the 시도", index + 1, parts.len()))
    });
    for table in &tables {
        connection.execute_batch(&format!(
            "DROP VIEW IF EXISTS {name}; ALTER TABLE {name}{WHOLE_REGION} RENAME TO {name};",
            name = table.name
        ))?;
    }
    connection.execute_batch(&format!("DROP TABLE IF EXISTS {BUILD_PART};"))?;
    built?;
    // The resolver gives each built row its place's unit once the stage built them (PR 6): no
    // stage sets it.
    if stage.carries_place_id() && !stage.by_place() {
        crate::place_id_join::fill_place_units(connection, PLACE_IDS)?;
    }
    Ok(u64::try_from(parts.len())?)
}

/// A table of the 시도 the build is shown a part of, and the code a row of it lies under.
struct Table {
    name: String,
    /// The column of its rows' code: `part` where they carry their part ([`KindVersionsStage::part_tables`]), else
    /// the one the kind is laid by.
    code: &'static str,
}

impl Table {
    /// The code of a row, by `digits` of its PNU or unit; empty for a row with none.
    fn code(&self, digits: usize) -> String {
        if self.by_part() {
            "coalesce(part, '')".to_owned()
        } else {
            format!("coalesce(substr({}, 1, {digits}), '')", self.code)
        }
    }

    fn by_part(&self) -> bool {
        self.code == "part"
    }
}

/// The tables of the loaded 시도 that carry a part or the code the kind is laid by.
fn tables(stage: &dyn KindVersionsStage, connection: &Connection) -> anyhow::Result<Vec<Table>> {
    let mut names = vec!["served".to_owned()];
    names.extend(stage.row_sets().iter().map(|set| set.name.to_owned()));
    names.extend(stage.pnu_spools().iter().map(|name| (*name).to_owned()));
    names.extend(stage.part_tables().iter().map(|name| (*name).to_owned()));
    names.extend(stage.ranged_reads().iter().map(|read| read.name.to_owned()));
    names.push(PLACE_IDS.to_owned());
    names.sort();
    names.dedup();
    let mut tables = Vec::new();
    for name in names {
        ensure!(is_plain(&name), "{name:?} is not a plain table name");
        let columns = |column: &str| -> anyhow::Result<bool> {
            let held: i64 = connection.query_row(
                "SELECT count(*) FROM information_schema.columns c \
                 JOIN information_schema.tables t USING (table_schema, table_name) \
                 WHERE t.table_schema = 'main' AND t.table_type = 'BASE TABLE' \
                   AND c.table_name = ? AND c.column_name = ?",
                [name.as_str(), column],
                |row| row.get(0),
            )?;
            Ok(held == 1)
        };
        for code in ["part", laid_by(stage).0] {
            if columns(code)? {
                tables.push(Table { name, code });
                break;
            }
        }
    }
    Ok(tables)
}

/// One part of a 시도: its 시군구 (`None`: the rows with no code) and the codes it holds.
struct Part {
    sigungu: Option<String>,
    first: String,
    last: String,
}

/// The parts `tables` are built in, in code order, and the digits their codes have; `unit` is the column of
/// `targets` that says which part a changed key lies in.
///
/// Each 시군구 is one, or, past `cut.rows` rows, one for each time the running rows of its 법정동
/// codes pass that. A 시군구 is not cut when a table carries its part
/// ([`KindVersionsStage::part_tables`]): those rows were spooled for the whole 시군구 that reads them.
fn parts(
    connection: &Connection,
    tables: &[Table],
    unit: &str,
    all: bool,
    cut: &Cut,
) -> anyhow::Result<(Vec<Part>, usize)> {
    let digits = cut.digits;
    let code_digits = if tables.iter().any(Table::by_part) {
        digits
    } else {
        CUT_DIGITS.max(digits)
    };
    let codes = tables
        .iter()
        .map(|table| {
            format!(
                "SELECT {} AS code FROM {}",
                table.code(code_digits),
                table.name
            )
        })
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    // A partial run builds the parts that hold a changed key.
    let wanted = if all {
        "true".to_owned()
    } else {
        format!("code IN (SELECT substr({unit}, 1, {code_digits}) FROM targets)")
    };
    let found = connection
        .prepare(&format!(
            "WITH codes AS (SELECT code, substr(code, 1, {digits}) AS part, count(*) AS n, \
               {wanted} AS wanted FROM ({codes}) GROUP BY code), \
             runs AS (SELECT *, (sum(n) OVER (PARTITION BY part ORDER BY code) - 1) // {rows} AS run \
               FROM codes) \
             SELECT nullif(part, ''), min(code), max(code) FROM runs GROUP BY part, run \
             HAVING bool_or(wanted) ORDER BY min(code)",
            rows = cut.rows
        ))?
        .query_map([], |row| {
            Ok(Part {
                sigungu: row.get(0)?,
                first: row.get(1)?,
                last: row.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok((found, code_digits))
}

/// `value` as a SQL text literal.
fn text(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

#[cfg(test)]
mod part_table_tests {
    use super::*;
    use crate::kind_versions_stage::{RowSet, PLACES_SOURCE};

    /// A kind whose documents read rows that carry no PNU of their own part: a deal is spooled once
    /// for every part that reads it.
    struct Deals;

    impl KindVersionsStage for Deals {
        fn section_column(&self) -> &'static str {
            "deals_json"
        }

        fn inputs(&self) -> Vec<&'static str> {
            vec![PLACES_SOURCE.as_str()]
        }

        fn row_sets(&self) -> Vec<RowSet> {
            Vec::new()
        }

        fn part_tables(&self) -> Vec<&'static str> {
            vec!["deals"]
        }

        fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
            connection.execute_batch(
                "CREATE OR REPLACE TABLE built (pnu VARCHAR, deals_json VARCHAR);",
            )?;
            Ok(())
        }

        fn build(
            &self,
            connection: &Connection,
            _all: bool,
            _source_snapshot_id: &str,
            _published_at_utc: &str,
        ) -> anyhow::Result<()> {
            // Only the documents of the part: the deals it is shown may be placed anywhere.
            connection.execute_batch(&format!(
                "INSERT INTO built SELECT placed_pnu, CAST(count(*) AS VARCHAR) FROM deals \
                 WHERE substr(placed_pnu, 1, 8) = (SELECT part FROM {BUILD_PART}) GROUP BY placed_pnu;"
            ))?;
            Ok(())
        }
    }

    #[test]
    fn a_part_is_shown_the_rows_spooled_for_it_whatever_part_they_came_from() -> anyhow::Result<()>
    {
        let connection = Connection::open_in_memory()?;
        let (here, there) = ("9999910100100010000", "9999910300100010000");
        // Part 99999101 reads its own deal and one written under the other part's code; the other
        // part reads its own.
        connection.execute_batch(&format!(
            "CREATE TABLE deals (part VARCHAR, written_under VARCHAR, placed_pnu VARCHAR); \
             INSERT INTO deals VALUES ('99999101', '99999101', '{here}'), \
               ('99999101', '99999103', '{here}'), ('99999103', '99999103', '{there}');"
        ))?;
        Deals.create_built(&connection)?;
        // One row a part at most, and still a part's rows are never cut.
        let parts = build_cut(
            &Deals,
            &connection,
            true,
            "999990000000000001",
            "2099-03-01T00:00:00Z",
            &Cut { digits: 8, rows: 1 },
        )?;
        assert_eq!(parts, 2);
        let built = connection
            .prepare("SELECT pnu, deals_json FROM built ORDER BY pnu")?
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            built,
            [
                (here.to_owned(), "2".to_owned()),
                (there.to_owned(), "1".to_owned())
            ]
        );
        let left: i64 = connection.query_row(
            &format!("SELECT count(*) FROM duckdb_tables() WHERE table_name = '{BUILD_PART}'"),
            [],
            |row| row.get(0),
        )?;
        assert_eq!(left, 0);
        Ok(())
    }
}
