//! The compare appends what `silver_release_compare.compared_changes` appended.
//! Reserved 99999 codes and 2099 dates only.

use std::collections::BTreeSet;

use anyhow::Context as _;
use chrono::DateTime;
use lakehouse_domain::{
    industrial_complex_lakehouse_contract_by_table_name, LakehouseTableContract,
};

use super::{
    buckets, check_pnu_null_share, check_release, compare_bucket, copy_release, edition_text, fold,
    past, release_relation, tolerate,
    twice::{left, note_left},
    Bucket, BucketChanges, CompareRule, GeometryTolerance, HistoryChange, Stamp,
};
use crate::{
    duckdb_parquet_stage::DuckDbParquetStage,
    row_account_count::{release_account, Replaces},
};

const TABLE: lakehouse_domain::TableName = lakehouse_domain::SILVER_LAND_USE_PLAN.table_name;

fn contract() -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contract_by_table_name(TABLE.as_str())
        .context("the land use plan table")
}

/// `name` holding `rows` (the key, a zone code, a remark, the edition, epoch seconds, the row
/// state), every other column of the table one fixed text.
fn table(stage: &DuckDbParquetStage, name: &str, rows: &str) -> anyhow::Result<()> {
    table_of(stage, name, &format!("(VALUES {rows})"))
}

/// [`table`] of the rows of the relation `rows`.
fn table_of(stage: &DuckDbParquetStage, name: &str, rows: &str) -> anyhow::Result<()> {
    let columns = contract()?
        .columns
        .iter()
        .map(|column| match column.name {
            "pnu" | "zone_code" | "remark" | "source_snapshot_id" | "row_state" => {
                format!("v.{}", column.name)
            }
            "ingested_at_utc" => "to_timestamp(v.secs) AS ingested_at_utc".to_owned(),
            other => format!("'x' AS {other}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    stage.connection().execute_batch(&format!(
        "CREATE OR REPLACE TABLE {name} AS SELECT {columns} FROM {rows} \
         v(pnu, zone_code, remark, source_snapshot_id, secs, row_state)"
    ))?;
    Ok(())
}

/// Two rows of one key, exported a second apart, are both current once one commit stamps them: the
/// account of the release drops neither (2026-12-26: 172 rows the table still held were counted as
/// dropped, and the table's row check refused a load that changed nothing).
#[test]
fn a_release_s_account_keeps_every_row_of_a_key_its_commit_keeps() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract = contract()?;
    let rule = CompareRule::of(contract)?;
    table(
        &stage,
        "release",
        "('9999900000000000001', 'A', 'r', '209901', 1, NULL), \
         ('9999900000000000001', 'B', 'r', '209901', 2, NULL), \
         ('9999900000000000002', 'A', 'r', '209901', 1, NULL)",
    )?;
    let account = release_account(
        stage.connection(),
        contract,
        &rule.as_committed("release"),
        Replaces::All,
    )?;
    assert_eq!(
        account.to_json()["groups"],
        serde_json::json!({"99": {"read": 3, "dropped": {}, "replaced": 0}})
    );
    Ok(())
}

// One synthetic table on each side and what the compare makes of every case.
#[allow(clippy::too_many_lines)]
#[test]
fn a_bucket_appends_the_changed_keys_rows_and_one_marker_per_vanished_key() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract = contract()?;
    let rule = CompareRule::of(contract)?;
    assert_eq!(rule.key, ["pnu"]);
    assert_eq!(rule.edition_column, Some("source_snapshot_id"));
    // main: edition e0 then e1.
    table(
        &stage,
        "main_rows",
        "('9999910100100010000', 'a1', 'r', 'e1', 4070908800, NULL),
         ('9999910100100010000', 'a2', 'r', 'e1', 4070908800, NULL),
         ('9999910100100020000', 'b1', 'r', 'e1', 4070908800, NULL),
         ('9999910100100030000', 'c1', NULL, 'e1', 4070908800, NULL),
         ('9999910100100040000', 'd1', 'r', 'e1', 4070908800, NULL),
         ('9999910100100040000', 'd0', 'r', 'e1', 4070908800, NULL),
         ('9999910100100060000', 'f1', 'r', 'e0', 4070900000, NULL),
         ('9999910100100060000', 'f1', 'r', 'e1', 4070908800, 'removed'),
         ('9999910100100070000', 'g0', 'r', 'e0', 4070900000, NULL),
         ('9999910100100070000', 'g1', 'r', 'e1', 4070908800, NULL),
         ('9999920100100010000', 'z1', 'r', 'e1', 4070908800, NULL)",
    )?;
    // The release, edition e2: A as it is, B's row twice, C's null now empty, D gone, E new, F
    // back after its removal, G as its newest version.
    table(
        &stage,
        "release_rows",
        "('9999910100100010000', 'a2', 'r', 'load', 1, NULL),
         ('9999910100100010000', 'a1', 'r', 'load', 1, NULL),
         ('9999910100100020000', 'b1', 'r', 'load', 1, NULL),
         ('9999910100100020000', 'b1', 'r', 'load', 1, NULL),
         ('9999910100100030000', 'c1', '', 'load', 1, NULL),
         ('9999910100100050000', 'e1', 'r', 'load', 1, NULL),
         ('9999910100100060000', 'f1', 'r', 'load', 1, NULL),
         ('9999910100100070000', 'g1', 'r', 'load', 1, NULL)",
    )?;
    let run_at = DateTime::from_timestamp(4_071_000_000, 0).context("an instant")?;
    let stamp = Stamp {
        source_snapshot_id: "e2",
        edition: Some("e2"),
        run_at,
    };
    let bucket = Bucket::Prefix("99999101".to_owned());
    let in_bucket = bucket.predicate("pnu", 8);
    let found = compare_bucket(
        &stage,
        contract,
        &rule,
        &format!("(SELECT * FROM release_rows WHERE {in_bucket})"),
        // As the run names main: a table with a clause after it (`AT (VERSION => n)` there), which
        // takes no alias. 2026-11-21: the first production runs failed on `... g`.
        "main_rows TABLESAMPLE (100 PERCENT)",
        &in_bucket,
        stamp,
    )?;
    assert_eq!(
        found,
        BucketChanges {
            // B, C, E and F; D vanished.
            changed_keys: 4,
            removed_keys: 1,
            missed_rows: 0,
            fewer_row_keys: 0,
        }
    );
    let rows: Vec<(String, String, Option<String>, String, i64)> = stage
        .connection()
        .prepare(
            "SELECT pnu, zone_code, row_state, source_snapshot_id, epoch_us(ingested_at_utc) // 1000000 \
             FROM rc_changes ORDER BY pnu, zone_code",
        )?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    let live = |pnu: &str, zone: &str| {
        (
            pnu.to_owned(),
            zone.to_owned(),
            None,
            "e2".to_owned(),
            4_071_000_000,
        )
    };
    assert_eq!(
        rows,
        [
            live("9999910100100020000", "b1"),
            live("9999910100100020000", "b1"),
            live("9999910100100030000", "c1"),
            // One marker for the vanished key, made of its first current row by content.
            (
                "9999910100100040000".to_owned(),
                "d0".to_owned(),
                Some("removed".to_owned()),
                "e2".to_owned(),
                4_071_000_000
            ),
            live("9999910100100050000", "e1"),
            live("9999910100100060000", "f1"),
        ]
    );
    // The other bucket's key is not in this bucket's release and is not removed by it.
    let untouched: i64 = stage.connection().query_row(
        "SELECT count(*) FROM rc_changes WHERE starts_with(pnu, '99999201')",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(untouched, 0);
    Ok(())
}

/// Of a table two releases in a row close a key of, the first without one keeps all of its rows, marked missed, and the
/// account of the release still counts them in the table; the next removes it. One that holds it again says so, one read
/// again counts once, and one row that says its source is done with it needs no second.
#[test]
fn a_key_is_closed_by_the_second_release_in_a_row_without_it() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract = contract()?;
    let rule = CompareRule::of(contract)?.closing_twice("remark = 'over'")?;
    let pair = "('9999900000000000001', 'A', 'r', '{e}', 1, NULL::VARCHAR), ('9999900000000000001', 'B', 'r', '{e}', 1, NULL::VARCHAR)";
    let over = "('9999900000000000002', 'A', 'over', '{e}', 1, NULL::VARCHAR)";
    let kept = "('9999900000000000003', 'A', 'r', '{e}', 1, NULL::VARCHAR)";
    let at = |edition: &str, rows: &[&str]| rows.join(", ").replace("{e}", edition);
    table(&stage, "main_rows", &at("e1", &[pair, over, kept]))?;
    let loaded = |edition: &str,
                  rows: &[&str]|
     -> anyhow::Result<(Vec<String>, [u64; 2], serde_json::Value)> {
        table(&stage, "release", &at(edition, rows))?;
        let run_at = DateTime::from_timestamp(4_071_000_000, 0).context("an instant")?;
        let stamp = Stamp {
            source_snapshot_id: edition,
            edition: Some(edition),
            run_at,
        };
        let found = compare_bucket(
            &stage,
            contract,
            &rule,
            "release",
            "main_rows",
            "TRUE",
            stamp,
        )?;
        note_left(&stage, &rule)?;
        let account = release_account(
            stage.connection(),
            contract,
            &rule.as_committed("release"),
            Replaces::CurrentOf {
                table: "main_rows",
                covered: &left(&rule),
            },
        )?;
        let said = stage
            .connection()
            .prepare("SELECT concat_ws(' ', right(pnu, 1), zone_code, row_state) FROM rc_changes ORDER BY 1")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        stage.connection().execute_batch(
            "INSERT INTO main_rows BY NAME SELECT * FROM rc_changes; DROP TABLE rc_left;",
        )?;
        Ok((
            said,
            [found.removed_keys, found.missed_rows],
            account.to_json()["groups"]["99"].clone(),
        ))
    };
    let counted = |read: u64, replaced: u64| serde_json::json!({"read": read, "dropped": {}, "replaced": replaced});
    let (said, counts, account) = loaded("e2", &[kept])?;
    assert_eq!(said, ["1 A missed", "1 B missed", "2 A removed"]);
    assert_eq!((counts, account), ([1, 2], counted(1, 2)));
    let (said, counts, account) = loaded("e2", &[kept])?;
    assert_eq!(said, Vec::<String>::new());
    assert_eq!((counts, account), ([0, 0], counted(1, 1)));
    let (said, ..) = loaded("e3", &[pair, kept])?;
    assert_eq!(said, ["1 A", "1 B"]);
    let (said, ..) = loaded("e4", &[kept])?;
    assert_eq!(said, ["1 A missed", "1 B missed"]);
    let (said, counts, account) = loaded("e5", &[kept])?;
    assert_eq!(said, ["1 A removed"]);
    assert_eq!((counts, account), ([1, 0], counted(1, 3)));
    Ok(())
}

/// Editions loaded in any order leave what the source said in each: a lot that came and went, came back, had two rows, or
/// stood in one edition alone. The current rows are the newest edition's after every load, and no load but one of the
/// newest edition moves them.
#[allow(clippy::too_many_lines)]
#[test]
fn an_edition_set_between_held_ones_leaves_each_edition_as_loaded_in_order() -> anyhow::Result<()> {
    const EDITIONS: [&str; 4] = ["e1", "e2", "e3", "e4"];
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract = contract()?;
    let rule = CompareRule::of(contract)?;
    let latest = contract.current_row_latest().context("versions per key")?;
    let run = |sql: &str| stage.connection().execute_batch(sql);
    let count = |sql: &str| -> anyhow::Result<i64> {
        Ok(stage.connection().query_row(sql, [], |row| row.get(0))?)
    };
    // Every way a lot can stand in four editions: absent, or with one of three row sets in each (4^4 lots).
    let one = |edition: usize, zones: &str, held: &str| {
        format!(
            "SELECT '99999' || lpad(CAST(lot AS VARCHAR), 14, '0'), unnest([{zones}]), 'r', '{}', 1, CAST(NULL AS VARCHAR) \
             FROM range(256) t(lot) WHERE (lot >> {}) & 3 = {held}",
            EDITIONS[edition],
            edition * 2
        )
    };
    for (index, edition) in EDITIONS.iter().enumerate() {
        let sides = [
            one(index, "'a'", "1"),
            one(index, "'b'", "2"),
            one(index, "'a', 'b'", "3"),
        ];
        table_of(&stage, edition, &format!("({})", sides.join(" UNION ALL ")))?;
    }
    let says = ["pnu", "zone_code", "remark"];
    let at = |edition: &str| {
        latest.current_rows_sql(
            &format!("(SELECT * FROM history WHERE source_snapshot_id <= '{edition}')"),
            &says,
            "TRUE",
        )
    };
    let differ = |left: &str, right: &str| -> anyhow::Result<i64> {
        count(&format!(
            "SELECT count(*) FROM ({})",
            crate::row_fold::changed_keys_sql(&["pnu"], left, right)
        ))
    };
    let mut orders: Vec<Vec<usize>> = vec![vec![]];
    for _ in EDITIONS {
        orders = orders
            .iter()
            .flat_map(|order| {
                (0..EDITIONS.len())
                    .filter(|next| !order.contains(next))
                    .map(|next| [order.as_slice(), &[next]].concat())
                    .collect::<Vec<_>>()
            })
            .collect();
    }
    assert_eq!(orders.len(), 24);
    for order in orders {
        run("CREATE OR REPLACE TABLE history AS SELECT * FROM e1 WITH NO DATA")?;
        for ((step, index), second) in order.iter().enumerate().zip(4_071_000_000..) {
            let edition = EDITIONS[*index];
            let stamp = |edition| Stamp {
                source_snapshot_id: edition,
                edition: Some(edition),
                run_at: DateTime::from_timestamp(second, 0).unwrap_or_default(),
            };
            let next = past::next(
                &stage,
                contract,
                &rule,
                "history",
                edition,
                &BTreeSet::new(),
            )?;
            assert_eq!(
                next.as_deref(),
                order[..step]
                    .iter()
                    .filter(|held| *held > index)
                    .min()
                    .map(|held| EDITIONS[*held]),
            );
            run(&format!("CREATE OR REPLACE TABLE was AS {}", at("e9")))?;
            let main = past::before(contract, &rule, "history", stamp(edition))?;
            compare_bucket(
                &stage,
                contract,
                &rule,
                edition,
                &main,
                "TRUE",
                stamp(edition),
            )?;
            if let Some(next) = &next {
                past::close(
                    &stage,
                    contract,
                    &rule,
                    (edition, &main, "history"),
                    "TRUE",
                    stamp(next),
                )?;
                run("CREATE OR REPLACE TABLE seam AS SELECT * FROM rc_seam_rows; \
                     INSERT INTO history SELECT * FROM rc_changes; INSERT INTO history SELECT * FROM seam")?;
                assert_eq!(
                    differ("was", &format!("({})", at("e9")))?,
                    0,
                    "{order:?} {edition}"
                );
            } else {
                run("INSERT INTO history SELECT * FROM rc_changes")?;
            }
            for held in &order[..=step] {
                let held = EDITIONS[*held];
                let released = format!("(SELECT {} FROM {held})", says.join(", "));
                assert_eq!(
                    differ(&format!("({})", at(held)), &released)?,
                    0,
                    "{order:?} after {edition}: {held}"
                );
            }
        }
    }
    Ok(())
}

/// What is about to be appended is asked of the table's own rule: rows that would outrank a held one stop the load.
#[test]
fn an_older_edition_that_would_move_a_current_row_is_refused() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract = contract()?;
    let rule = CompareRule::of(contract)?;
    let row = |edition: &str, zone: &str| {
        format!("('9999910100100010000', '{zone}', 'r', '{edition}', 1, NULL)")
    };
    table(&stage, "held", &row("e3", "a"))?;
    table(&stage, "release", &row("e2", "b"))?;
    let stamp = |edition| Stamp {
        source_snapshot_id: edition,
        edition: Some(edition),
        run_at: DateTime::from_timestamp(4_071_000_000, 0).unwrap_or_default(),
    };
    let main = past::before(contract, &rule, "held", stamp("e2"))?;
    let close = |next| {
        past::close(
            &stage,
            contract,
            &rule,
            ("release", &main, "held"),
            "TRUE",
            stamp(next),
        )
    };
    compare_bucket(
        &stage,
        contract,
        &rule,
        "release",
        &main,
        "TRUE",
        stamp("e2"),
    )?;
    assert_eq!(
        close("e3")?,
        (0, 0),
        "the edition after it names the lot itself"
    );
    // Planted: an edition the table does not hold, newer than its newest.
    let refused = close("e4").err().context("the lot would end")?.to_string();
    assert!(
        refused.contains("change the current rows of 1 keys"),
        "{refused}"
    );
    Ok(())
}

#[test]
fn a_release_without_an_edition_is_refused_where_the_table_is_ordered_by_one() -> anyhow::Result<()>
{
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract = contract()?;
    let rule = CompareRule::of(contract)?;
    table(
        &stage,
        "main_rows",
        "('9999910100100010000', 'a1', 'r', 'e1', 4070908800, NULL)",
    )?;
    let stamp = Stamp {
        source_snapshot_id: "e2",
        edition: None,
        run_at: DateTime::from_timestamp(4_071_000_000, 0).context("an instant")?,
    };
    assert!(compare_bucket(
        &stage,
        contract,
        &rule,
        "main_rows",
        "main_rows",
        "TRUE",
        stamp
    )
    .is_err());
    Ok(())
}

/// A table of events keeps no newest row per key: there is nothing to compare with.
#[test]
fn a_table_of_events_has_no_rule() -> anyhow::Result<()> {
    let events =
        industrial_complex_lakehouse_contract_by_table_name("silver.parcel_number_change_history")
            .context("the history table")?;
    assert!(CompareRule::of(events).is_err());
    Ok(())
}

#[test]
fn buckets_are_the_key_prefixes_either_side_holds_and_no_value_is_in_two() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let rule = CompareRule::of(contract()?)?;
    stage.connection().execute_batch(
        "CREATE TABLE left_side AS SELECT * FROM (VALUES ('9912'), ('9911'), (NULL), ('9')) t(pnu);
         CREATE TABLE right_side AS SELECT * FROM (VALUES ('9813'), ('9911')) t(pnu);",
    )?;
    let prefix = |text: &str| Bucket::Prefix(text.to_owned());
    assert_eq!(
        buckets(&stage, &rule, &["left_side", "right_side"], 2)?,
        [Bucket::Null, prefix("9"), prefix("98"), prefix("99")]
    );
    assert_eq!(buckets(&stage, &rule, &["left_side"], 0)?, [Bucket::All]);
    assert_eq!(prefix("99").predicate("pnu", 2), "starts_with(pnu, '99')");
    // A value shorter than the bucket length is its own bucket, matched whole.
    assert_eq!(prefix("9").predicate("pnu", 2), "pnu = '9'");
    assert_eq!(Bucket::Null.predicate("pnu", 2), "pnu IS NULL");
    assert_eq!(Bucket::All.predicate("pnu", 0), "TRUE");
    assert_eq!(
        (
            Bucket::Null.label(),
            prefix("").label(),
            Bucket::All.label()
        ),
        ("null".to_owned(), "\"\"".to_owned(), "\"*\"".to_owned())
    );
    Ok(())
}

/// One handoff line of the land use plan table: every text column `x` but the ones given.
fn handoff_line(pnu: Option<&str>, zone: &str, release: &str) -> anyhow::Result<String> {
    let mut row = serde_json::Map::new();
    for column in contract()?.columns {
        let value = match column.name {
            "pnu" => pnu.map_or(serde_json::Value::Null, Into::into),
            "zone_code" => zone.into(),
            "source_snapshot_id" => release.into(),
            // The form the HUB exports wrote until 2026-11-21, on one row: the same instant.
            "ingested_at_utc" if zone == "b1" => "2099-01-01T00:00:00.829434156+00:00".into(),
            "ingested_at_utc" => "2099-01-01T00:00:00Z".into(),
            "row_state" => serde_json::Value::Null,
            _ => "x".into(),
        };
        row.insert(column.name.to_owned(), value);
    }
    Ok(serde_json::Value::Object(row).to_string())
}

fn gzip(lines: &[String], path: &std::path::Path) -> anyhow::Result<()> {
    use std::io::Write as _;

    let mut file =
        flate2::write::GzEncoder::new(std::fs::File::create(path)?, flate2::Compression::fast());
    for line in lines {
        writeln!(file, "{line}")?;
    }
    file.finish()?;
    Ok(())
}

/// The handoffs become one typed local copy, and the copy is checked before
/// any row of it can be committed.
#[test]
fn a_release_is_copied_from_its_handoffs_and_checked_before_it_is_compared() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract = contract()?;
    // Inside the stage's own directory: the only place this stage may read and write.
    let work = directory.path().join(
        std::fs::read_dir(directory.path())?
            .next()
            .context("the stage directory")??
            .file_name(),
    );
    let (first, second) = (work.join("a.jsonl.gz"), work.join("b.jsonl.gz"));
    gzip(
        &[
            handoff_line(Some("9999910100100010000"), "a1", "e2")?,
            handoff_line(Some("9999910100100020000"), "b1", "e2")?,
        ],
        &first,
    )?;
    gzip(
        &[handoff_line(Some("9999920100100010000"), "z1", "e2")?],
        &second,
    )?;
    let urls = [&first, &second].map(|path| path.to_string_lossy().replace('\\', "/"));
    let copy = work.join("release.parquet");
    assert_eq!(copy_release(&stage, contract, &urls, &copy)?, 3);
    assert!(!copy.with_extension("partial").exists());
    let release = release_relation(&copy)?;
    let instant: (i64, i64) = stage.connection().query_row(
        &format!(
            "SELECT epoch_us(max(ingested_at_utc)) // 1000000, count(DISTINCT ingested_at_utc)              FROM {release}"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(instant, (4_070_908_800, 1), "the instant is read as UTC");
    // Planted: an instant in another zone is not read as if it were UTC.
    let mut line: serde_json::Value =
        serde_json::from_str(&handoff_line(Some("9999910100100010000"), "a1", "e2")?)?;
    line["ingested_at_utc"] = "2099-01-01T00:00:00+09:00".into();
    let other = work.join("c.jsonl.gz");
    gzip(&[line.to_string()], &other)?;
    let other = other.to_string_lossy().replace('\\', "/");
    assert!(copy_release(&stage, contract, &[other], &work.join("other.parquet")).is_err());
    assert_eq!(check_release(&stage, contract, &release, "e2", Some(3))?, 3);
    // Planted: another count than the export said, another release's rows, no row at all.
    assert!(check_release(&stage, contract, &release, "e2", Some(4)).is_err());
    assert!(check_release(&stage, contract, &release, "e3", None).is_err());
    let none = format!("(SELECT * FROM {release} WHERE false)");
    assert!(check_release(&stage, contract, &none, "e2", None).is_err());
    // Planted: a required column without a value.
    gzip(&[handoff_line(None, "a1", "e2")?], &first)?;
    assert_eq!(copy_release(&stage, contract, &urls[..1], &copy)?, 1);
    let Err(error) = check_release(&stage, contract, &release, "e2", None) else {
        anyhow::bail!("a null key passed the checks");
    };
    assert!(
        format!("{error:#}").contains("pnu must not be null"),
        "{error:#}"
    );
    Ok(())
}

// ---- the register tables: an instant edition, a Parquet handoff, the PNU null-share gate --------

const TITLES: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_BUILDING_REGISTER_TITLES.table_name;

/// Rows of the titles table: `(key, dong name, edition seconds, load seconds, row state)`, every
/// other column one fixed value of its type.
fn titles(rows: &str) -> anyhow::Result<String> {
    let contract =
        industrial_complex_lakehouse_contract_by_table_name(TITLES.as_str()).context("titles")?;
    let columns = contract
        .columns
        .iter()
        .map(|column| match (column.name, column.logical_type) {
            ("mgm_bldrgst_pk", _) => "v.k AS mgm_bldrgst_pk".to_owned(),
            ("dong_name_raw", _) => "v.dong AS dong_name_raw".to_owned(),
            ("row_state", _) => "v.state AS row_state".to_owned(),
            ("valid_from_utc", _) => "to_timestamp(v.edition) AS valid_from_utc".to_owned(),
            ("ingested_at_utc", _) => "to_timestamp(v.loaded) AS ingested_at_utc".to_owned(),
            ("source_snapshot_id", _) => "'old' AS source_snapshot_id".to_owned(),
            (name, "double") => format!("CAST(1 AS DOUBLE) AS {name}"),
            (name, "int") => format!("CAST(1 AS INTEGER) AS {name}"),
            (name, "long") => format!("CAST(1 AS BIGINT) AS {name}"),
            (name, _) => format!("'x' AS {name}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "(SELECT {columns} FROM (VALUES {rows}) v(k, dong, edition, loaded, state))"
    ))
}

#[test]
fn a_table_ordered_by_an_instant_edition_gets_the_releases_instant_on_every_row(
) -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract =
        industrial_complex_lakehouse_contract_by_table_name(TITLES.as_str()).context("titles")?;
    let rule = CompareRule::of(contract)?;
    assert_eq!(rule.edition_column, Some("valid_from_utc"));
    // 2099-01-01 holds A and B; the 2099-02-01 release changes A and has no B.
    let main = titles(
        "('A', 'one', 4070908800, 4070908800, NULL), ('B', 'two', 4070908800, 4070908800, NULL)",
    )?;
    let release = titles("('A', 'uno', 4073587200, 4073587200, NULL)")?;
    let text: String = stage.connection().query_row(
        &format!(
            "SELECT DISTINCT {} FROM {release}",
            edition_text(contract, "valid_from_utc")?
        ),
        [],
        |row| row.get(0),
    )?;
    assert_eq!(text, "2099-02-01 00:00:00");
    let stamp = Stamp {
        source_snapshot_id: "new",
        edition: Some(&text),
        run_at: DateTime::from_timestamp(4_073_600_000, 0).context("an instant")?,
    };
    let found = compare_bucket(&stage, contract, &rule, &release, &main, "TRUE", stamp)?;
    assert_eq!(
        found,
        BucketChanges {
            changed_keys: 1,
            removed_keys: 1,
            missed_rows: 0,
            fewer_row_keys: 0,
        }
    );
    let rows: Vec<(String, Option<String>, i64, i64)> = stage
        .connection()
        .prepare(
            "SELECT mgm_bldrgst_pk, row_state, epoch_us(valid_from_utc) // 1000000, \
             epoch_us(ingested_at_utc) // 1000000 FROM rc_changes ORDER BY mgm_bldrgst_pk",
        )?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        rows,
        [
            ("A".to_owned(), None, 4_073_587_200, 4_073_600_000),
            // The marker carries the release's edition, so it outranks the row it removes.
            (
                "B".to_owned(),
                Some("removed".to_owned()),
                4_073_587_200,
                4_073_600_000
            ),
        ]
    );
    Ok(())
}

#[test]
fn a_parquet_handoff_is_copied_with_the_tables_types() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract =
        industrial_complex_lakehouse_contract_by_table_name(TITLES.as_str()).context("titles")?;
    let work = directory.path().join(
        std::fs::read_dir(directory.path())?
            .next()
            .context("the stage directory")??
            .file_name(),
    );
    let url = work
        .join("part-0000.parquet")
        .to_string_lossy()
        .replace('\\', "/");
    stage.connection().execute_batch(&format!(
        "COPY (SELECT * FROM {}) TO '{url}' (FORMAT parquet)",
        titles(
            "('A', 'one', 4070908800, 4070908800, NULL), ('B', 'two', 4070908800, 4070908800, NULL)"
        )?
    ))?;
    let copy = work.join("release.parquet");
    assert_eq!(copy_release(&stage, contract, &[url], &copy)?, 2);
    let (kind, edition): (String, i64) = stage.connection().query_row(
        &format!(
            "SELECT typeof(valid_from_utc), epoch_us(max(valid_from_utc)) // 1000000 FROM {} GROUP BY 1",
            release_relation(&copy)?
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(
        (kind.as_str(), edition),
        ("TIMESTAMP WITH TIME ZONE", 4_070_908_800)
    );
    Ok(())
}

/// An export writes the columns it derives: the units' Parquet has no `row_state` (2026-11-21, the
/// lane's first run on this path failed on it). A column the table lets be null is read as null;
/// a required one that is missing is refused.
#[test]
fn a_parquet_handoff_without_a_nullable_column_reads_it_as_null() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract =
        industrial_complex_lakehouse_contract_by_table_name(TITLES.as_str()).context("titles")?;
    let work = directory.path().join(
        std::fs::read_dir(directory.path())?
            .next()
            .context("the stage directory")??
            .file_name(),
    );
    let rows = titles("('A', 'one', 4070908800, 4070908800, NULL)")?;
    let write = |name: &str, without: &str| -> anyhow::Result<String> {
        let url = work.join(name).to_string_lossy().replace('\\', "/");
        stage.connection().execute_batch(&format!(
            "COPY (SELECT * EXCLUDE ({without}) FROM {rows}) TO '{url}' (FORMAT parquet)"
        ))?;
        Ok(url)
    };
    let copy = work.join("release.parquet");
    let url = write("no-row-state.parquet", "row_state")?;
    assert_eq!(copy_release(&stage, contract, &[url], &copy)?, 1);
    let (kind, marker): (String, Option<String>) = stage.connection().query_row(
        &format!(
            "SELECT typeof(row_state), row_state FROM {}",
            release_relation(&copy)?
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((kind.as_str(), marker), ("VARCHAR", None));
    // Planted: the key itself is missing.
    let url = write("no-key.parquet", "mgm_bldrgst_pk")?;
    let Err(error) = copy_release(&stage, contract, &[url], &copy) else {
        anyhow::bail!("a handoff without its key was copied");
    };
    assert!(
        format!("{error:#}").contains("lacks its required column mgm_bldrgst_pk"),
        "{error:#}"
    );
    Ok(())
}

#[test]
fn a_release_that_lost_ordinary_land_parcels_is_refused_before_it_is_staged() -> anyhow::Result<()>
{
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract =
        industrial_complex_lakehouse_contract_by_table_name(TITLES.as_str()).context("titles")?;
    // 10,000 rows; `kind` is the 11th character of the register parcel key (0 = ordinary land),
    // `nulls` of them without a PNU.
    let rows = |kind: char, nulls: u32| {
        format!(
            "(SELECT 'k' || i AS mgm_bldrgst_pk, to_timestamp(4070908800) AS valid_from_utc, \
             to_timestamp(4070908800) AS ingested_at_utc, CAST(NULL AS VARCHAR) AS row_state, \
             '9999999999{kind}' || lpad(CAST(i AS VARCHAR), 8, '0') AS register_parcel_key, \
             CASE WHEN i < {nulls} THEN NULL ELSE '99999' || lpad(CAST(i AS VARCHAR), 14, '0') END AS pnu \
             FROM range(10000) t(i))"
        )
    };
    let outcome = |release: &str, main: Option<&str>| {
        check_pnu_null_share(&stage, contract, release, main).map(Option::unwrap_or_default)
    };
    assert!(outcome(&rows('0', 0), None)?.contains("no_baseline"));
    // 4 of 10,000 is under the ceiling (0.0005) and rises by less than the tolerance (0.001).
    assert!(outcome(&rows('0', 4), Some(&rows('0', 0)))?.contains("within_bounds"));
    // Planted: one row in a hundred lost its parcel.
    let Err(error) = outcome(&rows('0', 100), Some(&rows('0', 0))) else {
        anyhow::bail!("a release that lost parcels passed");
    };
    assert!(
        format!("{error:#}").contains("above the contract ceiling"),
        "{error:#}"
    );
    // A block parcel (대지구분 1) has no PNU by nature: it is not counted.
    assert!(outcome(&rows('1', 100), None)?.contains("no_baseline"));
    // A table that declares no gate is not judged.
    assert_eq!(
        check_pnu_null_share(&stage, self::contract()?, &rows('0', 100), None)?,
        None
    );
    Ok(())
}

/// `name` holding `rows` of the apartment prices (the unit, the reference date, the price, the vintage).
fn prices(stage: &DuckDbParquetStage, name: &str, rows: &str) -> anyhow::Result<()> {
    let columns = apartment_prices()?
        .columns
        .iter()
        .map(|column| match column.name {
            "mgmt_key" | "base_date" | "price_won" | "vintage" => {
                format!("v.{}", column.name)
            }
            "ingested_at_utc" => "to_timestamp(4070908800) AS ingested_at_utc".to_owned(),
            "row_state" => "CAST(NULL AS VARCHAR) AS row_state".to_owned(),
            other => format!("'x' AS {other}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    stage.connection().execute_batch(&format!(
        "CREATE OR REPLACE TABLE {name} AS SELECT {columns} FROM ({rows}) \
         v(mgmt_key, base_date, price_won, vintage)"
    ))?;
    Ok(())
}

fn apartment_prices() -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contract_by_table_name(
        lakehouse_domain::SILVER_BUILDING_REGISTER_APARTMENT_PRICE
            .table_name
            .as_str(),
    )
    .context("the apartment prices table")
}

#[test]
fn a_release_that_shortens_too_many_histories_is_refused_and_rewritten_records_are_counted(
) -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract = apartment_prices()?;
    let rule = CompareRule::of(contract)?;
    assert_eq!(rule.key, ["mgmt_key", "base_date"]);
    // Two compare buckets of 1,000 units with two records each.
    let held = "SELECT p || '-' || i, d, 100, '209901' FROM (VALUES ('98'), ('99')) a(p), \
                range(1000) t(i), (VALUES ('20970101'), ('20980101')) b(d)";
    prices(&stage, "main_rows", held)?;
    let change = |release: &str| -> anyhow::Result<HistoryChange> {
        prices(&stage, "release_rows", release)?;
        let mut change = HistoryChange::default();
        for prefix in ["98", "99"] {
            let in_bucket = Bucket::Prefix(prefix.to_owned()).predicate(rule.key[0], 2);
            compare_bucket(
                &stage,
                contract,
                &rule,
                &format!("(SELECT * FROM release_rows WHERE {in_bucket})"),
                "main_rows",
                &in_bucket,
                Stamp {
                    source_snapshot_id: "209902",
                    edition: Some("209902"),
                    run_at: DateTime::from_timestamp(4_071_000_000, 0).context("an instant")?,
                },
            )?;
            change.add_bucket(&stage, &rule)?;
        }
        Ok(change)
    };
    let table = contract.table_name.as_str();
    let units = 2000;
    let records = 4000;

    // A new year for every unit, a new unit, and one record given another price.
    let grown = change(&format!(
        "SELECT u, d, CASE WHEN u = '98-7' AND d = '20970101' THEN 101 ELSE w END, '209902' \
         FROM ({held}) h(u, d, w, v) \
         UNION ALL SELECT DISTINCT u, '20990101', 120, '209902' FROM ({held}) h(u, d, w, v) \
         UNION ALL SELECT '98-new', '20990101', 120, '209902'"
    ))?;
    assert_eq!(
        grown,
        HistoryChange {
            units,
            shrunk_units: 0,
            records,
            rewritten_records: 1,
        }
    );
    grown.check(table)?;

    // One unit of each bucket is retired: 2 of 2,000 is the bound itself.
    let retired = change(&format!(
        "SELECT * FROM ({held}) h(u, d, w, v) WHERE u NOT IN ('98-1', '99-1')"
    ))?;
    assert_eq!((retired.units, retired.shrunk_units), (units, 2));
    retired.check(table)?;

    // Planted: a vintage loaded in part, three units short of one record each.
    let short = change(&format!(
        "SELECT * FROM ({held}) h(u, d, w, v) \
         WHERE NOT (u IN ('98-1', '98-2', '99-1') AND d = '20970101')"
    ))?;
    assert_eq!((short.shrunk_units, short.rewritten_records), (3, 0));
    let Err(error) = short.check(table) else {
        anyhow::bail!("a release that shortened histories passed");
    };
    assert!(format!("{error:#}").contains("fewer records"), "{error:#}");

    // A table with no current row has no history to lose.
    stage.connection().execute_batch("DELETE FROM main_rows")?;
    let first = change(held)?;
    assert_eq!(first, HistoryChange::default());
    first.check(table)
}

// ---- the geometry tolerance (the zone areas) ----------------------------------------------------

const ZONES: lakehouse_domain::TableName = lakehouse_domain::SILVER_REGULATION_ZONE.table_name;

/// Hex of a little-endian WKB `MultiPolygon` of one square of about 100 m at a synthetic place,
/// moved `metres` north.
fn zone_shape(metres: f64) -> String {
    let degree = 1.0 / 111_320.0;
    let (x, y, side) = (99.0, metres.mul_add(degree, 9.0), 100.0 * degree);
    let mut wkb = vec![1_u8];
    wkb.extend(6_u32.to_le_bytes());
    wkb.extend(1_u32.to_le_bytes());
    wkb.push(1);
    wkb.extend(3_u32.to_le_bytes());
    wkb.extend(1_u32.to_le_bytes());
    wkb.extend(5_u32.to_le_bytes());
    for (px, py) in [
        (x, y),
        (x + side, y),
        (x + side, y + side),
        (x, y + side),
        (x, y),
    ] {
        wkb.extend(px.to_le_bytes());
        wkb.extend(py.to_le_bytes());
    }
    wkb.iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .concat()
}

/// Rows of the zone table: `(feature id, zone name, checksum, shape hex, edition, load seconds)`.
fn zones(rows: &[(&str, &str, &str, String, &str, i64)]) -> anyhow::Result<String> {
    let contract =
        industrial_complex_lakehouse_contract_by_table_name(ZONES.as_str()).context("zones")?;
    let columns = contract
        .columns
        .iter()
        .map(|column| match (column.name, column.logical_type) {
            ("zone_feature_id", _) => "v.id AS zone_feature_id".to_owned(),
            ("zone_name", _) => "v.name AS zone_name".to_owned(),
            ("geometry_checksum_sha256", _) => "v.checksum AS geometry_checksum_sha256".to_owned(),
            ("geometry_wkb", _) => "from_hex(v.shape) AS geometry_wkb".to_owned(),
            ("source_snapshot_id", _) => "v.edition AS source_snapshot_id".to_owned(),
            ("ingested_at_utc", _) => "to_timestamp(v.loaded) AS ingested_at_utc".to_owned(),
            ("row_state", _) => "CAST(NULL AS VARCHAR) AS row_state".to_owned(),
            (name, "double") => format!("CAST(1 AS DOUBLE) AS {name}"),
            (name, "int") => format!("CAST(4326 AS INTEGER) AS {name}"),
            (name, _) => format!("'x' AS {name}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let values = rows
        .iter()
        .map(|(id, name, checksum, shape, edition, loaded)| {
            format!("('{id}', '{name}', '{checksum}', '{shape}', '{edition}', {loaded})")
        })
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "(SELECT {columns} FROM (VALUES {values}) v(id, name, checksum, shape, edition, loaded))"
    ))
}

#[test]
fn a_geometry_moved_within_the_tolerance_is_not_a_change() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract =
        industrial_complex_lakehouse_contract_by_table_name(ZONES.as_str()).context("zones")?;
    let rule = CompareRule::of(contract)?;
    let tolerance =
        GeometryTolerance::parse("geometry_wkb,geometry_checksum_sha256,0.1", contract, &rule)?;
    // Planted: a tolerance nobody would measure, and one over a content column.
    assert!(
        GeometryTolerance::parse("geometry_wkb,geometry_checksum_sha256,5", contract, &rule)
            .is_err()
    );
    assert!(
        GeometryTolerance::parse("zone_name,geometry_checksum_sha256,0.1", contract, &rule)
            .is_err()
    );
    let main = zones(&[
        ("near", "a", "c1", zone_shape(0.0), "e1", 4_070_908_800),
        ("far", "a", "c1", zone_shape(0.0), "e1", 4_070_908_800),
        ("renamed", "a", "c1", zone_shape(0.0), "e1", 4_070_908_800),
        ("same", "a", "c1", zone_shape(0.0), "e1", 4_070_908_800),
    ])?;
    let release = zones(&[
        // 5 cm: the provider's re-projection. 20 cm: a boundary change.
        ("near", "a", "c2", zone_shape(0.05), "e2", 4_073_587_200),
        ("far", "a", "c2", zone_shape(0.2), "e2", 4_073_587_200),
        // The name changed too: not the checksum alone.
        ("renamed", "b", "c2", zone_shape(0.05), "e2", 4_073_587_200),
        ("same", "a", "c1", zone_shape(0.0), "e2", 4_073_587_200),
    ])?;
    let stamp = Stamp {
        source_snapshot_id: "e2",
        edition: Some("e2"),
        run_at: DateTime::from_timestamp(4_073_600_000, 0).context("an instant")?,
    };
    let found = compare_bucket(&stage, contract, &rule, &release, &main, "TRUE", stamp)?;
    assert_eq!(found.changed_keys, 3);
    assert_eq!(
        tolerate(&stage, contract, &rule, &release, &main, "TRUE", &tolerance)?,
        1
    );
    let appended: Vec<String> = stage
        .connection()
        .prepare("SELECT zone_feature_id FROM rc_changes ORDER BY 1")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(appended, ["far", "renamed"]);
    Ok(())
}

/// Rows equal in every column become one, counted per 시도; a row that differs anywhere stays, and
/// a release without equal rows is read from the copy it came in.
#[test]
fn rows_equal_in_every_column_are_folded_and_counted_and_any_other_row_is_kept(
) -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let folded = std::fs::read_dir(directory.path())?
        .next()
        .context("the stage directory")??
        .path()
        .join("folded.parquet");
    let buckets = [
        Bucket::Prefix("99999101".to_owned()),
        Bucket::Prefix("99999201".to_owned()),
    ];
    let single = "('9999910100100010000', 'a1', NULL, 'load', 1, NULL),
         ('9999910100100010000', 'a1', '', 'load', 1, NULL)";
    table(&stage, "release_rows", single)?;
    let (relation, away) = fold(
        &stage,
        contract()?,
        "release_rows".to_owned(),
        &buckets,
        ("pnu", 8),
        &folded,
    )?;
    assert_eq!(relation, "release_rows");
    assert!(away.is_empty() && !folded.exists());

    table(
        &stage,
        "release_rows",
        &format!(
            "{single},
             ('9999910100100020000', 'b1', 'r', 'load', 1, NULL),
             ('9999910100100020000', 'b1', 'r', 'load', 1, NULL),
             ('9999910100100020000', 'b1', 'r', 'load', 1, NULL),
             ('9999920100100030000', 'c1', NULL, 'load', 1, NULL),
             ('9999920100100030000', 'c1', NULL, 'load', 2, NULL)"
        ),
    )?;
    let (relation, away) = fold(
        &stage,
        contract()?,
        "release_rows".to_owned(),
        &buckets,
        ("pnu", 8),
        &folded,
    )?;
    assert_eq!(away.into_iter().collect::<Vec<_>>(), [("99".to_owned(), 3)]);
    let differing: i64 = stage.connection().query_row(
        &format!(
            "WITH once AS (SELECT DISTINCT * REPLACE (to_timestamp(1) AS ingested_at_utc) FROM release_rows) \
             SELECT (SELECT count(*) FROM ((FROM once) EXCEPT ALL (SELECT * FROM {relation}))) \
             + (SELECT count(*) FROM ((SELECT * FROM {relation}) EXCEPT ALL (FROM once)))"
        ),
        [],
        |row| row.get(0),
    )?;
    assert_eq!(differing, 0);
    Ok(())
}

/// A table that holds equal rows from before loses them with its first folded release, and the next
/// release finds nothing changed.
#[test]
fn equal_rows_already_held_change_their_key_once() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let folded = std::fs::read_dir(directory.path())?
        .next()
        .context("the stage directory")??
        .path()
        .join("folded.parquet");
    let contract = contract()?;
    let rule = CompareRule::of(contract)?;
    let twice = |edition: &str, secs: i64| {
        format!(
            "('9999910100100010000', 'a1', 'r', '{edition}', {secs}, NULL),
             ('9999910100100020000', 'b1', 'r', '{edition}', {secs}, NULL),
             ('9999910100100020000', 'b1', 'r', '{edition}', {secs}, NULL)"
        )
    };
    table(&stage, "main_rows", &twice("e1", 4_070_908_800))?;
    table(&stage, "release_rows", &twice("load", 1))?;
    let (release, _) = fold(
        &stage,
        contract,
        "release_rows".to_owned(),
        &[Bucket::All],
        ("pnu", 0),
        &folded,
    )?;
    let mut found = Vec::new();
    for (edition, secs) in [("e2", 4_071_000_000), ("e3", 4_072_000_000)] {
        let changes = compare_bucket(
            &stage,
            contract,
            &rule,
            &release,
            "main_rows",
            "TRUE",
            Stamp {
                source_snapshot_id: edition,
                edition: Some(edition),
                run_at: DateTime::from_timestamp(secs, 0).context("an instant")?,
            },
        )?;
        stage.connection().execute_batch(
            "CREATE OR REPLACE TABLE appended AS SELECT * FROM rc_changes; \
             INSERT INTO main_rows SELECT * FROM appended",
        )?;
        found.push((
            changes.changed_keys,
            changes.fewer_row_keys,
            changes.removed_keys,
        ));
    }
    assert_eq!(found, [(1, 1, 0), (0, 0, 0)]);
    Ok(())
}

/// Two equal rows of a table that can hold two such things say how many they were, and a table
/// whose rows name their source line folds none.
#[test]
fn a_folded_row_says_how_many_times_the_source_holds_it() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let folded = std::fs::read_dir(directory.path())?
        .next()
        .context("the stage directory")??
        .path()
        .join("folded.parquet");
    let rows = |table: &str,
                varying: &str,
                values: &str|
     -> anyhow::Result<&'static LakehouseTableContract> {
        let contract = industrial_complex_lakehouse_contract_by_table_name(table)
            .with_context(|| format!("no contract for {table}"))?;
        let columns = contract
            .columns
            .iter()
            .map(|column| {
                if column.name == varying {
                    return format!("v.x AS {varying}");
                }
                let kind = match column.logical_type {
                    "int" => "INTEGER",
                    "long" => "BIGINT",
                    "double" => "DOUBLE",
                    "timestamp" => "TIMESTAMPTZ",
                    _ => "VARCHAR",
                };
                format!("CAST(NULL AS {kind}) AS {}", column.name)
            })
            .collect::<Vec<_>>()
            .join(", ");
        stage.connection().execute_batch(&format!(
            "CREATE OR REPLACE TABLE release_rows AS SELECT {columns} FROM (VALUES {values}) v(x)"
        ))?;
        Ok(contract)
    };
    let contract = rows(
        "silver.real_estate_broker_member",
        "member_name",
        "('synthetic one'), ('synthetic two'), ('synthetic two')",
    )?;
    let (relation, away) = fold(
        &stage,
        contract,
        "release_rows".to_owned(),
        &[Bucket::All],
        ("sigungu_code", 0),
        &folded,
    )?;
    assert_eq!(away.values().sum::<u64>(), 1);
    let found = stage
        .connection()
        .prepare(&format!(
            "SELECT member_name, source_row_count FROM {relation} ORDER BY 1"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<(String, Option<i32>)>, _>>()?;
    assert_eq!(
        found,
        [
            ("synthetic one".to_owned(), None),
            ("synthetic two".to_owned(), Some(2))
        ]
    );

    let contract = rows(
        "silver.building_permit_basis_outline",
        "mgmt_key",
        "('synthetic'), ('synthetic')",
    )?;
    let (relation, away) = fold(
        &stage,
        contract,
        "release_rows".to_owned(),
        &[Bucket::All],
        ("mgmt_key", 0),
        &folded,
    )?;
    assert_eq!(relation, "release_rows");
    assert!(away.is_empty());
    Ok(())
}
