//! The registry step gives the answers the Spark job's Python gave.
//!
//! `fixtures/python_answers.json` is what `parcel_identity` (the id, the fold, advance),
//! `parcel_registry_frames.advance_groups` and `lineage_review_queue` (a steward's fingerprint and
//! resolution) made of the cases `test_parcel_registry_frames.py` and `test_lineage_review_queue.py`
//! held, written before the job was removed. Reserved 99999 codes and 2099 dates only. Under
//! `parcel-identity.v2` (2026-12-09) its `jurisdiction_transfer` links read `parcel_number_change`,
//! an identity relation of the new rules as the other was of the old, and its run ids are the same
//! recipe over the new rules' name.

use std::collections::BTreeSet;

use anyhow::Context as _;
use serde_json::Value;

use super::{
    advance_groups, choose, editions, editions_through, fingerprint, follow, joined, macros,
    past_limits, recorded_late, resolve_stewarded, run_id, run_step, served, steward_resolved,
    text_rows, LineageRow, Mode, StepRequest, ID_RULES_VERSION, PROBLEMS,
};
use crate::duckdb_parquet_stage::DuckDbParquetStage;

type RegistryRow = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn answers() -> anyhow::Result<Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/parcel_registry_stage/fixtures/python_answers.json");
    Ok(serde_json::from_str(&std::fs::read_to_string(&path)?)?)
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn list<'a>(value: &'a Value, what: &str) -> anyhow::Result<&'a Vec<Value>> {
    value
        .as_array()
        .with_context(|| format!("{what} is a list"))
}

fn registry_rows(value: &Value) -> anyhow::Result<BTreeSet<RegistryRow>> {
    list(value, "registry rows")?
        .iter()
        .map(|row| {
            Ok((
                text(&row[0]).context("parcel id")?,
                text(&row[1]).context("pnu")?,
                text(&row[2]).context("status")?,
                text(&row[3]),
                text(&row[4]),
                text(&row[5]),
            ))
        })
        .collect()
}

/// A stage with the registry's readers and the three input tables, empty.
fn stage() -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage)> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(&macros()?)?;
    stage.connection().execute_batch(
        "CREATE TEMP TABLE registry_region (parcel_id VARCHAR, pnu VARCHAR, status VARCHAR, valid_from VARCHAR, \
         valid_to VARCHAR, redirect_to VARCHAR, to_snapshot_id VARCHAR, recorded_at_utc TIMESTAMPTZ);
         CREATE TEMP TABLE registry_after (pnu VARCHAR);
         CREATE TEMP TABLE registry_on_ledger (pnu VARCHAR);
         CREATE TEMP TABLE lineage_pair (predecessor_pnu VARCHAR, successor_pnu VARCHAR, relation VARCHAR, grade VARCHAR, \
         evidence_kind VARCHAR, evidence_ref VARCHAR, derived_at_utc TIMESTAMPTZ, from_snapshot_id VARCHAR, \
         to_snapshot_id VARCHAR);",
    )?;
    Ok((directory, stage))
}

fn put_registry(stage: &DuckDbParquetStage, rows: &BTreeSet<RegistryRow>) -> anyhow::Result<()> {
    let mut appender = stage.connection().appender("registry_region")?;
    for (parcel_id, pnu, status, valid_from, valid_to, redirect_to) in rows {
        appender.append_row(duckdb::params![
            parcel_id,
            pnu,
            status,
            valid_from,
            valid_to,
            redirect_to,
            "synthetic__parcel-209906",
            "2099-06-02"
        ])?;
    }
    appender.flush()?;
    Ok(())
}

fn put_after(stage: &DuckDbParquetStage, pnus: &Value) -> anyhow::Result<()> {
    let mut appender = stage.connection().appender("registry_after")?;
    for pnu in list(pnus, "the edition's parcels")? {
        appender.append_row(duckdb::params![text(pnu)])?;
    }
    appender.flush()?;
    Ok(())
}

/// Links as (predecessor, successor, relation, grade, evidence kind), of one derivation.
fn put_links(stage: &DuckDbParquetStage, links: &Value) -> anyhow::Result<()> {
    let mut appender = stage.connection().appender("lineage_pair")?;
    for link in list(links, "links")? {
        appender.append_row(duckdb::params![
            text(&link[0]),
            text(&link[1]),
            text(&link[2]),
            text(&link[3]),
            text(&link[4]),
            Option::<String>::None,
            Option::<String>::None,
            "synthetic__parcel-209906",
            "synthetic__parcel-209909"
        ])?;
    }
    appender.flush()?;
    Ok(())
}

fn staged_rows(stage: &DuckDbParquetStage, table: &str) -> anyhow::Result<BTreeSet<RegistryRow>> {
    let rows = stage
        .connection()
        .prepare(&format!(
            "SELECT parcel_id, pnu, status, valid_from, valid_to, redirect_to FROM {table}"
        ))?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })?
        .collect::<Result<BTreeSet<_>, _>>()?;
    Ok(rows)
}

fn pairs(stage: &DuckDbParquetStage, query: &str) -> anyhow::Result<Vec<Vec<String>>> {
    let rows = stage
        .connection()
        .prepare(query)?
        .query_map([], |row| Ok(vec![row.get::<_, String>(0)?, row.get(1)?]))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The lineage as the registry reads it, from `lineage_pair`.
fn carry(stage: &DuckDbParquetStage, day: &str) -> anyhow::Result<()> {
    run_step(stage, "lineage", day)?;
    resolve_stewarded(stage)?;
    run_step(stage, "carry", day)
}

/// An advance over the links it chooses itself.
fn advance(stage: &DuckDbParquetStage, day: &str) -> anyhow::Result<()> {
    for part in ["current", "settle", "choose", "advance"] {
        run_step(stage, part, day)?;
    }
    Ok(())
}

#[test]
fn a_parcel_id_is_the_uuid5_python_makes() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    for case in list(&answers()?["ids"], "ids")? {
        let id: String = stage.connection().query_row(
            "SELECT parcel_id_for(?, ?)",
            duckdb::params![text(&case[0]), text(&case[1])],
            |row| row.get(0),
        )?;
        assert_eq!(Some(id), text(&case[2]));
    }
    Ok(())
}

#[test]
fn an_advance_appends_the_rows_parcel_identity_appends() -> anyhow::Result<()> {
    let answers = answers()?;
    // Python closed every vanished PNU. The two no lineage link names close because the land and
    // forest ledger no longer holds them (the ledger is empty).
    let expected_rows = registry_rows(&answers["advance"]["rows"])?;
    let (_directory, stage) = stage()?;
    put_registry(&stage, &registry_rows(&answers["registry"])?)?;
    put_after(&stage, &answers["after"])?;
    put_links(&stage, &answers["links"])?;
    carry(&stage, "2099-09-01")?;
    advance(&stage, "2099-09-01")?;
    assert_eq!(staged_rows(&stage, "registry_rows")?, expected_rows);
    let counts: Vec<i64> = stage.connection().query_row(
        "SELECT kept, carried, issued, retired, missing, strays FROM registry_counts",
        [],
        |row| {
            Ok(vec![
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ])
        },
    )?;
    // Python's (kept, carried, issued, retired, redirected) was (1, 3, 4, 4, 0).
    assert_eq!(
        list(&answers["advance"]["counts"], "counts")?
            .iter()
            .map(|count| count.as_i64().unwrap_or(-1))
            .collect::<Vec<_>>(),
        vec![1, 3, 4, 4, 0]
    );
    assert_eq!(counts, vec![1, 3, 4, 4, 0, 0]);
    // The row a carry opens names the method of the link that carried the id; no other row names
    // one (the bridge reads it).
    assert_eq!(
        pairs(
            &stage,
            "SELECT pnu, method FROM registry_rows WHERE method IS NOT NULL ORDER BY pnu"
        )?,
        [
            "9999920100100010000",
            "9999920100100020000",
            "9999920100100030000"
        ]
        .map(|pnu| vec![pnu.to_owned(), "t".to_owned()])
    );
    run_step(&stage, "check", "2099-09-01")?;
    // The step reads its problems with this query, so it must parse (a bare `at` did not, DuckDB 2.0).
    assert_eq!(text_rows(&stage, PROBLEMS)?, Vec::new());
    Ok(())
}

/// The edition-gap incident: 202610 lacked 92,336 parcels of 48 that 202609 and 202611 hold. A
/// PNU an edition lacks with no lineage link at `evidence_weak` or stronger (none, or only one a
/// steward has yet to decide) keeps its id, and the edition that holds it again keeps the same id.
#[test]
fn a_parcel_an_edition_lacks_without_evidence_keeps_its_id_and_returns_with_it(
) -> anyhow::Result<()> {
    let registry: BTreeSet<RegistryRow> = [
        "9999910100100010000",
        "9999910100100020000",
        "9999910100100030000",
    ]
    .iter()
    .map(|pnu| {
        (
            format!("id-{pnu}"),
            (*pnu).to_owned(),
            "current".to_owned(),
            Some("2099-06-01".to_owned()),
            None,
            None,
        )
    })
    .collect();
    let (_directory, stage) = stage()?;
    put_registry(&stage, &registry)?;
    put_after(&stage, &serde_json::json!(["9999910100100010000"]))?;
    put_on_ledger(&stage, &["9999910100100020000", "9999910100100030000"])?;
    put_links(
        &stage,
        &serde_json::json!([[
            "9999910100100030000",
            "9999910100100040000",
            "code_change",
            "needs_review",
            "same_lot_unrecorded_dong"
        ]]),
    )?;
    carry(&stage, "2099-09-01")?;
    advance(&stage, "2099-09-01")?;
    let gap_rows = staged_rows(&stage, "registry_rows")?;
    assert!(
        gap_rows
            .iter()
            .all(|row| row.1 != "9999910100100020000" && row.1 != "9999910100100030000"),
        "{gap_rows:?}"
    );
    let (retired, missing): (i64, i64) = stage.connection().query_row(
        "SELECT retired, missing FROM registry_counts",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((retired, missing), (0, 2));

    let (_returned, stage) = self::stage()?;
    let mut held = registry;
    held.extend(gap_rows);
    put_registry(&stage, &held)?;
    put_after(
        &stage,
        &serde_json::json!(["9999910100100010000", "9999910100100020000"]),
    )?;
    carry(&stage, "2099-10-01")?;
    advance(&stage, "2099-10-01")?;
    assert!(staged_rows(&stage, "registry_rows")?
        .iter()
        .all(|row| row.1 != "9999910100100020000"));
    run_step(&stage, "check", "2099-10-01")?;
    assert_eq!(
        pairs(
            &stage,
            "SELECT pnu, parcel_id FROM registry_final WHERE pnu = '9999910100100020000'"
        )?,
        vec![vec![
            "9999910100100020000".to_owned(),
            "id-9999910100100020000".to_owned()
        ]]
    );
    Ok(())
}

/// Parcels the land and forest ledger dated on or after the edition still holds.
fn put_on_ledger(stage: &DuckDbParquetStage, pnus: &[&str]) -> anyhow::Result<()> {
    let mut appender = stage.connection().appender("registry_on_ledger")?;
    for pnu in pnus {
        appender.append_row(duckdb::params![pnu])?;
    }
    appender.flush()?;
    Ok(())
}

/// The three ends of a parcel an edition lacks: a lineage link
/// at `evidence_weak` or stronger closes it, the land and forest ledger's not holding it closes it,
/// and one the ledger holds that no such link names is missing and keeps its id.
#[test]
fn a_vanished_parcel_closes_on_a_link_or_the_ledger_and_is_missing_otherwise() -> anyhow::Result<()>
{
    let (linked, closed, held) = (
        "9999910100100020000",
        "9999910100100030000",
        "9999910100100040000",
    );
    let registry: BTreeSet<RegistryRow> = ["9999910100100010000", linked, closed, held]
        .iter()
        .map(|pnu| {
            (
                format!("id-{pnu}"),
                (*pnu).to_owned(),
                "current".to_owned(),
                Some("2099-06-01".to_owned()),
                None,
                None,
            )
        })
        .collect();
    let (_directory, stage) = stage()?;
    put_registry(&stage, &registry)?;
    put_after(
        &stage,
        &serde_json::json!(["9999910100100010000", "9999910100100050000"]),
    )?;
    // The linked parcel merged into the kept one; the ledger still holds it and the held one.
    put_links(
        &stage,
        &serde_json::json!([[
            linked,
            "9999910100100010000",
            "merge",
            "official",
            "history_text"
        ]]),
    )?;
    put_on_ledger(&stage, &[linked, held])?;
    carry(&stage, "2099-09-01")?;
    advance(&stage, "2099-09-01")?;
    let closing = pairs(
        &stage,
        "SELECT pnu, status FROM registry_rows WHERE status = 'historic' ORDER BY pnu",
    )?;
    assert_eq!(
        closing,
        vec![
            vec![linked.to_owned(), "historic".to_owned()],
            vec![closed.to_owned(), "historic".to_owned()],
        ]
    );
    assert_eq!(
        pairs(&stage, "SELECT pnu, parcel_id FROM registry_missing")?,
        vec![vec![held.to_owned(), format!("id-{held}")]]
    );
    let (retired, missing): (i64, i64) = stage.connection().query_row(
        "SELECT retired, missing FROM registry_counts",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((retired, missing), (2, 1));
    run_step(&stage, "check", "2099-09-01")?;
    Ok(())
}

/// A region's two maps as an advance finds them: a lot of each renumbered, kept, new and gone for good.
fn two_maps() -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage)> {
    let (directory, stage) = stage()?;
    let held = [
        "9999910100100010000",
        "9999910100100020000",
        "9999910100100030000",
    ];
    let registry = held.iter().map(|pnu| {
        let day = Some("2099-06-01".to_owned());
        let (id, pnu) = (format!("id-{pnu}"), (*pnu).to_owned());
        (id, pnu, "current".to_owned(), day, None, None)
    });
    put_registry(&stage, &registry.collect())?;
    let drawn = [
        "9999910100100010000",
        "9999920100100020000",
        "9999910100100090000",
    ];
    put_after(&stage, &serde_json::json!(drawn))?;
    run_step(&stage, "current", "2099-09-01")?;
    run_step(&stage, "settle", "2099-09-01")?;
    Ok((directory, stage))
}

/// What is decided of a region is in its file, and the rows are the file's: a run that finds the file follows it where
/// there is no lineage any more, and where the lineage would say another thing.
#[test]
fn the_rows_follow_the_links_file_whatever_the_lineage_says_later() -> anyhow::Result<()> {
    let day = "2099-09-01";
    let (_directory, first) = two_maps()?;
    let links = first.directory().join("links.json.gz");
    let renumbered = ["9999910100100020000", "9999920100100020000"];
    let said = |grade: &str| {
        serde_json::json!([[
            renumbered[0],
            renumbered[1],
            "code_change",
            grade,
            "same_lot"
        ]])
    };
    put_links(&first, &said("official"))?;
    super::carry(&first, day)?;
    choose(&first, day, &links)?;
    let counts = follow(&first, day, &links)?;
    assert_eq!(
        counts.into_iter().collect::<Vec<_>>(),
        [
            ("carried", 1),
            ("issued", 1),
            ("kept", 1),
            ("missing", 0),
            ("retired", 1),
            ("settled", 0)
        ]
        .map(|(name, count)| (name.to_owned(), count))
    );
    let rows = staged_rows(&first, "registry_rows")?;
    let mut text = String::new();
    std::io::Read::read_to_string(
        &mut flate2::read::MultiGzDecoder::new(std::fs::File::open(&links)?),
        &mut text,
    )?;
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            r#"{"edition":"2099-09-01","from":"9999910100100020000","to":"9999920100100020000","of":"2099-09-01","method":"same_lot"}"#,
            r#"{"edition":"2099-09-01","from":"9999910100100030000","to":null,"of":"2099-09-01","method":"land_forest_ledger"}"#,
        ]
    );

    for later in [serde_json::json!([]), said("needs_review")] {
        let (_directory, stage) = two_maps()?;
        put_links(&stage, &later)?;
        put_on_ledger(&stage, &["9999910100100030000"])?;
        let brought = stage.directory().join("links.json.gz");
        std::fs::copy(&links, &brought)?;
        follow(&stage, day, &brought)?;
        assert_eq!(staged_rows(&stage, "registry_rows")?, rows, "{later}");
    }
    Ok(())
}

/// A file of another edition, or one that names a parcel the two maps do not have, is not followed in part.
#[test]
fn links_of_other_maps_are_refused() -> anyhow::Result<()> {
    let (_directory, stage) = two_maps()?;
    let links = stage.directory().join("links.json.gz");
    let refused = |line: &str, day: &str| -> anyhow::Result<String> {
        let mut file = flate2::write::GzEncoder::new(
            std::fs::File::create(&links)?,
            flate2::Compression::default(),
        );
        std::io::Write::write_all(&mut file, line.as_bytes())?;
        file.finish()?;
        let found = follow(&stage, day, &links).err();
        Ok(found.context("followed")?.to_string())
    };
    let line = r#"{"edition":"2099-09-01","from":"9999910100100070000","to":null,"of":"2099-09-01","method":"x"}"#;
    assert!(refused(line, "2099-09-01")?.contains("1 links join no two parcels"));
    assert!(refused(line, "2099-12-01")?.contains("1 links are of an edition other than"));
    Ok(())
}

/// Registers the edition of `day`, whose map holds `drawn`, by a file of what is `told` ("from", "to", "of"), and returns the
/// id of each lot that has one from then on, with how many lines put an earlier edition right.
fn register(
    stage: &DuckDbParquetStage,
    day: &str,
    drawn: &[&str],
    told: &[(Option<&str>, Option<&str>, &str)],
) -> anyhow::Result<(std::collections::BTreeMap<String, String>, u64)> {
    let links = stage.directory().join(format!("{day}.json.gz"));
    let mut file = flate2::write::GzEncoder::new(
        std::fs::File::create(&links)?,
        flate2::Compression::default(),
    );
    for (from, to, of) in told {
        let line =
            serde_json::json!({"edition": day, "from": from, "to": to, "of": of, "method": "m"});
        std::io::Write::write_all(&mut file, format!("{line}\n").as_bytes())?;
    }
    file.finish()?;
    let connection = stage.connection();
    connection.execute_batch("DELETE FROM registry_after")?;
    put_after(stage, &serde_json::json!(drawn))?;
    let counts = follow(stage, day, &links)?;
    run_step(stage, "check", day)?;
    assert_eq!(text_rows(stage, PROBLEMS)?, Vec::new());
    connection.execute_batch(&format!(
        "INSERT INTO registry_region SELECT parcel_id, pnu, status, valid_from, valid_to, redirect_to, \
         'of-{day}', '{day}'::DATE + 1 FROM registry_rows"
    ))?;
    let ids = pairs(
        stage,
        "SELECT pnu, parcel_id FROM registry_current_ids('registry_region')",
    )?;
    let ids = ids
        .into_iter()
        .map(|pair| (pair[0].clone(), pair[1].clone()));
    Ok((ids.collect(), counts["settled"]))
}

/// A lot that had number 1 and then, the map after, number 2.
const LOTS: [&str; 4] = [
    "9999910100100010000",
    "9999910100100020000",
    "9999910100100030000",
    "9999910100100040000",
];
const DAYS: [&str; 5] = [
    "2099-06-01",
    "2099-07-01",
    "2099-08-01",
    "2099-09-01",
    "2099-10-01",
];

/// A stage where the first map held lot 1 and a neighbour, and the second lot 2 and the neighbour: no record said what
/// lot 2 had been. `ended` is whether lot 1 was told to have ended.
fn unrecorded(ended: bool) -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage)> {
    let (directory, stage) = stage()?;
    let first = [LOTS[0], LOTS[3]].map(|pnu| {
        let day = Some(DAYS[0].to_owned());
        (
            format!("id-{pnu}"),
            pnu.to_owned(),
            "current".to_owned(),
            day,
            None,
            None,
        )
    });
    put_registry(&stage, &first.into_iter().collect())?;
    let end = [(Some(LOTS[0]), None, DAYS[1])];
    let (ids, _) = register(
        &stage,
        DAYS[1],
        &[LOTS[1], LOTS[3]],
        if ended { &end } else { &[] },
    )?;
    assert_ne!(ids[LOTS[1]], format!("id-{}", LOTS[0]));
    Ok((directory, stage))
}

/// The record of a renumbering that comes after its edition gives the lot the id it had, wherever the lot is by then:
/// where it was, under a third number, ended, or missing from the map.
#[test]
fn a_link_recorded_late_gives_the_lot_its_first_id_back() -> anyhow::Result<()> {
    let first = format!("id-{}", LOTS[0]);
    let late = (Some(LOTS[0]), Some(LOTS[1]), DAYS[1]);
    let renumbered = (Some(LOTS[1]), Some(LOTS[2]), DAYS[2]);
    let ended = (Some(LOTS[1]), None, DAYS[2]);
    for was_ended in [true, false] {
        for (drawn, lines, at) in [
            (vec![LOTS[1], LOTS[3]], vec![late], Some(LOTS[1])),
            (
                vec![LOTS[2], LOTS[3]],
                vec![late, renumbered],
                Some(LOTS[2]),
            ),
            (vec![LOTS[3]], vec![late, ended], None),
            (vec![LOTS[3]], vec![late], Some(LOTS[1])),
        ] {
            let (_directory, stage) = unrecorded(was_ended)?;
            let (ids, settled) = register(&stage, DAYS[2], &drawn, &lines)?;
            let found = ids
                .iter()
                .filter(|(pnu, _)| *pnu != LOTS[3])
                .collect::<Vec<_>>();
            let at = at.map(str::to_owned);
            assert_eq!(
                found,
                at.iter().map(|pnu| (pnu, &first)).collect::<Vec<_>>(),
                "{lines:?}"
            );
            assert_eq!(settled, 1);
        }
    }
    Ok(())
}

/// Two late records of one lot, in one edition or one after the other, lead to the id it had first; every id it had
/// between is redirected straight to that one.
#[test]
fn late_links_one_after_another_lead_to_the_first_id() -> anyhow::Result<()> {
    let first = format!("id-{}", LOTS[0]);
    let (older, newer) = (
        (Some(LOTS[0]), Some(LOTS[1]), DAYS[1]),
        (Some(LOTS[1]), Some(LOTS[2]), DAYS[2]),
    );
    let drawn = [LOTS[2], LOTS[3]];
    for editions in [vec![vec![older, newer]], vec![vec![newer], vec![older]]] {
        let (_directory, stage) = unrecorded(true)?;
        register(&stage, DAYS[2], &drawn, &[(Some(LOTS[1]), None, DAYS[2])])?;
        let mut ids = std::collections::BTreeMap::new();
        for (day, lines) in DAYS[3..].iter().zip(&editions) {
            (ids, _) = register(&stage, day, &drawn, lines)?;
        }
        assert_eq!(ids[LOTS[2]], first);
        let redirects: i64 = stage.connection().query_row(
            "SELECT count(DISTINCT parcel_id) FROM registry_region WHERE status = 'redirected' AND redirect_to = ?",
            [&first],
            |row| row.get(0),
        )?;
        assert_eq!(redirects, 2, "{editions:?}");
    }
    Ok(())
}

/// Two lots that both stand are two parcels, whatever a record says: a file that joins them is refused, and the lineage's
/// saying so chooses nothing.
#[test]
fn two_lots_that_both_stand_are_not_joined() -> anyhow::Result<()> {
    let (_directory, stage) = unrecorded(false)?;
    let late = (Some(LOTS[0]), Some(LOTS[1]), DAYS[1]);
    let refused = register(&stage, DAYS[2], &[LOTS[0], LOTS[1], LOTS[3]], &[late]).err();
    assert!(refused
        .context("joined")?
        .to_string()
        .contains("1 links join no two parcels"));
    Ok(())
}

/// What the lineage said of an edition after it was registered is chosen once; a steward's word that the link is none
/// undoes it by new rows, and the lot has its own id again.
#[test]
fn what_was_recorded_after_an_edition_is_chosen_and_a_steward_undoes_it() -> anyhow::Result<()> {
    let (_directory, stage) = unrecorded(true)?;
    let connection = stage.connection();
    let fresh: String =
        connection.query_row("SELECT parcel_id_for(?, ?)", [LOTS[1], DAYS[1]], |row| {
            row.get(0)
        })?;
    let snapshots = [
        "synthetic__parcel-209906".to_owned(),
        format!("of-{}", DAYS[1]),
    ];
    connection.execute_batch("CREATE TEMP TABLE said AS FROM lineage_pair LIMIT 0")?;
    let say = |from: Option<&str>, grade: &str, kind: &str, evidence: &str, at: &str| {
        connection.execute(
            "INSERT INTO said VALUES (?, ?, 'jibun_change', ?, ?, ?, ?::TIMESTAMPTZ, ?, ?)",
            duckdb::params![
                from,
                LOTS[1],
                grade,
                kind,
                evidence,
                at,
                snapshots[0],
                snapshots[1]
            ],
        )
    };
    let chosen = |day: &str| -> anyhow::Result<Vec<(Option<String>, String)>> {
        let through = [snapshots.to_vec(), vec![format!("of-{day}")]].concat();
        connection.execute_batch("DELETE FROM registry_after")?;
        put_after(&stage, &serde_json::json!([LOTS[1], LOTS[3]]))?;
        run_step(&stage, "current", day)?;
        recorded_late(&stage, "said", &through)?;
        run_step(&stage, "settle", day)?;
        let rows = connection
            .prepare(
                "SELECT \"from\", \"to\" FROM registry_settling UNION ALL SELECT NULL, \"to\" FROM registry_parting",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    };
    let drawn = [LOTS[1], LOTS[3]];

    // Known when the edition was registered, and not official: neither is a late record.
    say(Some(LOTS[0]), "official", "text", "before", "2099-06-30")?;
    assert_eq!(chosen(DAYS[2])?, []);
    connection.execute_batch("DELETE FROM said")?;
    say(
        Some(LOTS[0]),
        "evidence_strong",
        "text",
        "weaker",
        "2099-07-20",
    )?;
    assert_eq!(chosen(DAYS[2])?, []);
    connection.execute_batch("DELETE FROM said")?;

    say(Some(LOTS[0]), "official", "text", "after", "2099-07-20")?;
    assert_eq!(
        chosen(DAYS[2])?,
        [(Some(LOTS[0].to_owned()), LOTS[1].to_owned())]
    );
    let late = (Some(LOTS[0]), Some(LOTS[1]), DAYS[1]);
    let (ids, _) = register(&stage, DAYS[2], &drawn, &[late])?;
    assert_eq!(ids[LOTS[1]], format!("id-{}", LOTS[0]));
    assert_eq!(chosen(DAYS[3])?, []);

    let derived = super::lineage_rows(&stage, "said")?;
    let etag = fingerprint(&derived.iter().collect::<Vec<_>>())?;
    let decision =
        serde_json::json!({"evidence_etag": etag, "decided_at": "2099-08-20", "decision_id": "1"});
    say(
        None,
        "pending",
        "steward",
        &decision.to_string(),
        "2099-08-21",
    )?;
    assert_eq!(chosen(DAYS[3])?, [(None, LOTS[1].to_owned())]);
    let (ids, _) = register(&stage, DAYS[3], &drawn, &[(None, Some(LOTS[1]), DAYS[1])])?;
    assert_eq!(ids[LOTS[1]], fresh);
    assert_eq!(chosen(DAYS[4])?, []);
    Ok(())
}

#[test]
fn two_identity_claims_on_one_successor_are_a_conflict() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    stage.connection().execute_batch(
        "INSERT INTO lineage_pair VALUES
           ('9999910100100010000', '9999920100100010000', 'parcel_number_change', 'official', 't', NULL, NULL, 'a', 'b'),
           ('9999910100100020000', '9999920100100010000', 'jibun_change', 'official', 't', NULL, NULL, 'a', 'b')",
    )?;
    carry(&stage, "2099-09-01")?;
    let conflicts: Vec<String> = stage
        .connection()
        .prepare("SELECT successor_pnu FROM lineage_conflicts")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(conflicts, ["9999920100100010000"]);
    Ok(())
}

/// The official predecessors the registry has no row of are counted; a registered one, and one
/// only a weaker link names, are not (the size of the history the registry lacks).
#[test]
fn the_official_predecessors_the_registry_lacks_are_counted() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    stage.connection().execute_batch(
        "INSERT INTO registry_region VALUES
           ('p1', '9999910100100010000', 'current', '2099-06-01', NULL, NULL, 'a', NULL);
         INSERT INTO lineage_pair VALUES
           ('9999910100100010000', '9999920100100010000', 'jibun_change', 'official', 't', NULL, NULL, 'a', 'b'),
           ('9999910100100020000', '9999920100100020000', 'parcel_number_change', 'official', 't', NULL, NULL, 'a', 'b'),
           ('9999910100100030000', '9999920100100030000', 'split', 'inferred', 't', NULL, NULL, 'a', 'b')",
    )?;
    carry(&stage, "2099-09-01")?;
    let unregistered: Vec<String> = stage
        .connection()
        .prepare("SELECT predecessor_pnu FROM lineage_unregistered")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(unregistered, ["9999910100100020000"]);
    Ok(())
}

/// A grade ranks by its place in `lineage_steward_read::GRADES` (SSOT 28): `inferred` outranks
/// `code_derived`, so the inferred split is the successor's best link and nothing carries. Ranked
/// as one, the tie went to the code change by relation and it carried.
#[test]
fn an_inferred_link_outranks_a_code_derived_one() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    stage.connection().execute_batch(
        "INSERT INTO lineage_pair VALUES
           ('9999910100100010000', '9999920100100010000', 'code_change', 'code_derived', 't', NULL, NULL, 'a', 'b'),
           ('9999910100100020000', '9999920100100010000', 'split', 'inferred', 't', NULL, NULL, 'a', 'b')",
    )?;
    carry(&stage, "2099-09-01")?;
    let carried: i64 =
        stage
            .connection()
            .query_row("SELECT count(*) FROM registry_carry", [], |row| row.get(0))?;
    assert_eq!(carried, 0);
    Ok(())
}

#[test]
fn a_parcel_without_an_id_is_refused() -> anyhow::Result<()> {
    let answers = answers()?;
    let (_directory, stage) = stage()?;
    put_registry(&stage, &registry_rows(&answers["registry"])?)?;
    stage.connection().execute_batch(
        "INSERT INTO registry_after VALUES ('9999920100100090000');
         CREATE TEMP TABLE registry_rows AS SELECT parcel_id, pnu, status, valid_from, valid_to, redirect_to \
         FROM registry_region WHERE false;",
    )?;
    run_step(&stage, "check", "2099-09-01")?;
    let problems: Vec<String> = stage
        .connection()
        .prepare("SELECT problem FROM registry_problems")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(problems, ["no current id: 9999920100100090000"]);
    Ok(())
}

/// The table appends every derivation run: a pair derived again after a supersession holds two
/// runs, and only the newest one's rows are read; of one predecessor's code-change links, only
/// those of the best-graded pair source stand.
#[test]
fn only_the_newest_derivation_and_the_best_pair_source_are_read() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    stage.connection().execute_batch(
        "INSERT INTO lineage_pair VALUES
           -- the first run linked 1 -> A; the second run withdrew it and linked 1 -> B
           ('9999910100100010000', '9999920100100010000', 'code_change', 'code_derived', 'same_lot_paired_dong', 'derived:children', to_timestamp(4070000000), 'a', 'b'),
           ('9999910100100090000', '9999920100100010000', 'parcel_number_change', 'pending', 'x', NULL, to_timestamp(4070000900), 'a', 'b'),
           ('9999910100100010000', '9999920100100020000', 'code_change', 'code_derived', 'same_lot_paired_dong', 'derived:children', to_timestamp(4070000900), 'a', 'b'),
           -- two pair sources for one predecessor: the official one stands
           ('9999910100100030000', '9999920100100030000', 'code_change', 'code_derived', 'same_lot_paired_dong', 'derived:parcel-jibun:x', to_timestamp(4070000900), 'a', 'b'),
           ('9999910100100030000', '9999920100100040000', 'code_change', 'code_derived', 'same_lot_paired_dong', 'official:y', to_timestamp(4070000900), 'a', 'b')",
    )?;
    run_step(&stage, "lineage", "2099-09-01")?;
    assert_eq!(
        pairs(
            &stage,
            "SELECT predecessor_pnu, successor_pnu FROM lineage_resolved ORDER BY 1, 2"
        )?,
        [
            ["9999910100100010000", "9999920100100020000"],
            ["9999910100100030000", "9999920100100040000"],
            ["9999910100100090000", "9999920100100010000"],
        ]
    );
    Ok(())
}

#[test]
fn a_link_across_sido_reads_them_as_one_region() -> anyhow::Result<()> {
    let answers = answers()?;
    let groups = &answers["groups"];
    let strings = |value: &Value| -> anyhow::Result<Vec<String>> {
        list(value, "strings")?
            .iter()
            .map(|item| text(item).context("a string"))
            .collect()
    };
    let links = list(&groups["links"], "links")?
        .iter()
        .map(|link| Ok((text(&link[0]).context("a")?, text(&link[1]).context("b")?)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let found = advance_groups(&links, &strings(&groups["to"])?, &strings(&groups["from"])?);
    let expected = list(&groups["expected"], "groups")?
        .iter()
        .map(|group| {
            Ok((
                text(&group[0]).context("to")?,
                text(&group[1]).context("from")?,
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    assert_eq!(found, expected);
    assert_eq!(
        advance_groups(&[], &["98".to_owned()], &["98".to_owned()]),
        [("98".to_owned(), "98".to_owned())]
    );
    // A region whose links are decided is the one it was then: the lineage has lost the link that joined 97 and 98, and
    // has one now from 96 to 98.
    let sidos = |names: &[&str]| {
        names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>()
    };
    let now = [["96", "98"], ["94", "95"]].map(|[a, b]| (a.to_owned(), b.to_owned()));
    assert_eq!(
        advance_groups(
            &joined(now.to_vec(), &[sidos(&["97", "98"])]),
            &sidos(&["95", "96", "98"]),
            &sidos(&["94", "96", "97"])
        ),
        [("95", "94,95"), ("96", "96"), ("98", "97,98")]
            .map(|(to, from)| (to.to_owned(), from.to_owned()))
    );
    Ok(())
}

/// A map of before the first one would make every parcel it draws first seen on another day, and its number another.
#[test]
fn a_map_of_before_the_first_is_no_edition_of_the_chain() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    let drawn = "(SELECT unnest(['s__parcel-202603', 's__parcel-202609', 's__parcel-202606', NULL]) AS source_snapshot_id)";
    assert_eq!(
        editions(stage.connection(), drawn)?,
        ["s__parcel-202606", "s__parcel-202609"]
    );
    Ok(())
}

#[test]
fn a_read_as_of_an_edition_holds_it_and_the_ones_before() {
    let editions = ["209906", "209909", "209910"].map(|name| format!("synthetic__parcel-{name}"));
    assert_eq!(
        editions_through(&editions, "synthetic__parcel-209909"),
        editions[..2]
    );
}

/// 시도 98 holds four parcels and 99 a hundred in the first edition. Each case is a later edition's
/// parcels and the registry rows of its advance, as (status, id, PNU, valid from, valid to).
struct Later<'a> {
    parcels: Vec<String>,
    rows: Vec<(&'a str, String, String, &'a str, &'a str)>,
}

fn lot(sido: u8, number: u32) -> String {
    format!("{sido}99910100{number:09}")
}

fn first_edition() -> Vec<String> {
    (0..4)
        .map(|n| lot(98, n))
        .chain((0..100).map(|n| lot(99, n)))
        .collect()
}

/// What is served when `later` follow the first edition, one name each, each registered.
fn served_after(later: &[(&str, Later<'_>)], from: Option<&str>) -> anyhow::Result<super::Served> {
    let (_directory, stage) = stage()?;
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE TABLE parcels (pnu VARCHAR, source_snapshot_id VARCHAR);
         CREATE TABLE registry (parcel_id VARCHAR, pnu VARCHAR, status VARCHAR, valid_from VARCHAR,
           valid_to VARCHAR, redirect_to VARCHAR, to_snapshot_id VARCHAR, id_rules_version VARCHAR);",
    )?;
    let parcel = "INSERT INTO parcels VALUES (?, ?)";
    let row = &format!(
        "INSERT INTO registry VALUES (?, ?, ?, nullif(?, ''), nullif(?, ''), NULL, ?, {})",
        super::literal(ID_RULES_VERSION)
    );
    for pnu in first_edition() {
        connection.execute(parcel, duckdb::params![pnu, "p-209906"])?;
        let id = format!("id-{pnu}");
        connection.execute(
            row,
            duckdb::params![id, pnu, "current", "2099-06-01", "", "p-209906"],
        )?;
    }
    for (edition, held) in later {
        for pnu in &held.parcels {
            connection.execute(parcel, duckdb::params![pnu, edition])?;
        }
        for (status, id, pnu, from, to) in &held.rows {
            connection.execute(row, duckdb::params![id, pnu, status, from, to, edition])?;
        }
    }
    // Rules before the present ones registered every edition: no reader takes their word for one.
    connection.execute_batch(
        "INSERT INTO registry SELECT 'old-' || pnu, pnu, 'current', NULL, NULL, NULL, source_snapshot_id, \
         'synthetic-rules.v0' FROM parcels",
    )?;
    served(connection, "registry", "parcels", from, 0.01)
}

#[test]
fn an_edition_only_earlier_rules_registered_is_not_served_even_after_it_was() -> anyhow::Result<()>
{
    let unregistered = Later {
        parcels: first_edition(),
        rows: Vec::new(),
    };
    let later = [("p-209909", unregistered)];
    for from in [None, Some("p-209906"), Some("p-209909")] {
        let found = served_after(&later, from)?;
        assert_eq!(found.edition, "p-209906", "from {from:?}");
        assert_eq!(found.passed_over.len(), 1, "from {from:?}");
    }
    Ok(())
}

/// The rows that register an edition in both 시도 without moving a place.
fn registered(day: &str) -> Vec<(&str, String, String, &str, &str)> {
    [lot(98, 900), lot(99, 900)]
        .into_iter()
        .map(|pnu| ("current", format!("id-{pnu}"), pnu, day, ""))
        .collect()
}

#[test]
fn the_newest_edition_registered_whole_is_served() -> anyhow::Result<()> {
    let whole = Later {
        parcels: first_edition(),
        rows: registered("2099-09-01"),
    };
    let half = Later {
        parcels: first_edition(),
        rows: registered("2099-10-01").split_off(1),
    };
    let found = served_after(&[("p-209909", whole), ("p-209910", half)], None)?;
    assert_eq!(found.edition, "p-209909");
    assert_eq!(
        found.passed_over,
        [(
            "p-209910".to_owned(),
            "the registry lacks it in 시도 98".to_owned()
        )]
    );
    Ok(())
}

#[test]
fn an_edition_that_lost_a_regions_places_is_passed_over_until_one_holds_them() -> anyhow::Result<()>
{
    // Two of the hundred lots of 99 are gone and no row closes them: 2% there, whatever the country.
    let lacking = Later {
        parcels: first_edition()
            .into_iter()
            .filter(|pnu| ![lot(99, 1), lot(99, 2)].contains(pnu))
            .collect(),
        rows: registered("2099-09-01"),
    };
    let still = Later {
        parcels: lacking.parcels.clone(),
        rows: registered("2099-10-01"),
    };
    let back = Later {
        parcels: first_edition(),
        rows: registered("2099-11-01"),
    };
    let editions = [
        ("p-209909", lacking),
        ("p-209910", still),
        ("p-209911", back),
    ];
    let found = served_after(&editions[..2], Some("p-209906"))?;
    assert_eq!(found.edition, "p-209906");
    assert_eq!(found.passed_over.len(), 2, "{:?}", found.passed_over);
    assert_eq!(found.passed_over[0].1, "시도 99 lacks 2 of 100 places");
    assert_eq!(
        served_after(&editions, Some("p-209906"))?.edition,
        "p-209911"
    );
    Ok(())
}

#[test]
fn a_sigungu_that_lost_its_file_passes_the_edition_over_inside_a_whole_sido() -> anyhow::Result<()>
{
    let of = |missing: i64| {
        past_limits(
            &[
                ("99010".to_owned(), missing, 10_000),
                ("99020".to_owned(), 0, 990_000),
                // A code of one parcel: a share says nothing of it.
                ("98010".to_owned(), 0, 5_000),
                ("98020".to_owned(), 1, 1),
            ],
            0.01,
        )
    };
    assert_eq!(of(3_800)?, ["시군구 99010 lacks 3800 of 10000 places"]);
    assert_eq!(of(550)?, Vec::<String>::new());
    Ok(())
}

#[test]
fn a_renumbered_region_and_a_merged_lot_lose_no_place() -> anyhow::Result<()> {
    // Every lot of 98 is 97's from the next edition, under its own id; one lot of 99 closes.
    let day = "2099-09-01";
    let mut rows = vec![
        (
            "historic",
            format!("id-{}", lot(99, 1)),
            lot(99, 1),
            "",
            day,
        ),
        ("current", "id-new".to_owned(), lot(99, 900), day, ""),
    ];
    for n in 0..4 {
        let id = format!("id-{}", lot(98, n));
        rows.push(("historic", id.clone(), lot(98, n), "", day));
        rows.push(("current", id, lot(97, n), day, ""));
    }
    let parcels = (0..4)
        .map(|n| lot(97, n))
        .chain((0..100).filter(|n| *n != 1).map(|n| lot(99, n)))
        .collect();
    let found = served_after(&[("p-209909", Later { parcels, rows })], None)?;
    assert_eq!(found.edition, "p-209909", "{:?}", found.passed_over);
    // The same edition with nobody to say where 98 went: its places are lost, all of them.
    let parcels = (0..100).map(|n| lot(99, n)).collect();
    let rows = registered(day).split_off(1);
    let found = served_after(&[("p-209909", Later { parcels, rows })], None)?;
    assert_eq!(found.edition, "p-209906");
    assert_eq!(found.passed_over[0].1, "시도 98 lacks 4 of 4 places");
    Ok(())
}

fn lineage(value: &Value) -> anyhow::Result<Vec<LineageRow>> {
    list(value, "lineage rows")?
        .iter()
        .map(|row| {
            Ok(LineageRow {
                predecessor_pnu: text(&row[0]),
                successor_pnu: text(&row[1]).context("successor")?,
                relation: text(&row[2]).context("relation")?,
                grade: text(&row[3]).context("grade")?,
                evidence_kind: text(&row[4]),
                evidence_ref: text(&row[5]),
                derived_at_micros: None,
                from_snapshot_id: text(&row[6]).context("from")?,
                to_snapshot_id: text(&row[7]).context("to")?,
            })
        })
        .collect()
}

#[test]
fn the_fingerprint_is_the_one_the_queue_showed_a_steward() -> anyhow::Result<()> {
    for case in list(&answers()?["fingerprints"], "fingerprints")? {
        let rows = lineage(&case["rows"])?;
        let derived = rows.iter().collect::<Vec<_>>();
        assert_eq!(
            Some(fingerprint(&derived)?),
            text(&case["etag"]),
            "{}",
            case["candidates"]
        );
    }
    Ok(())
}

#[test]
fn a_standing_decision_replaces_the_derived_rows_and_a_lapsed_one_is_not_read() -> anyhow::Result<()>
{
    for case in list(&answers()?["steward"], "steward cases")? {
        // As the SQL hands the rows over and as Python wrote the answer: in one order.
        let key = |row: &LineageRow| {
            (
                row.predecessor_pnu.clone(),
                row.successor_pnu.clone(),
                row.grade.clone(),
                row.evidence_kind.clone(),
                row.evidence_ref.clone(),
            )
        };
        let mut found = steward_resolved(&lineage(&case["rows"])?)?;
        found.sort_by_key(key);
        let mut expected = lineage(&case["resolved"])?;
        expected.sort_by_key(key);
        assert_eq!(found, expected, "{}", case["what"]);
    }
    Ok(())
}

#[test]
fn the_run_id_is_the_one_python_made_of_the_same_inputs() -> anyhow::Result<()> {
    for case in list(&answers()?["run_ids"], "run ids")? {
        let strings = |value: &Value| -> Vec<String> {
            value
                .as_array()
                .map(|items| items.iter().filter_map(text).collect())
                .unwrap_or_default()
        };
        let mode = match case[3].as_str() {
            Some("bootstrap") => Mode::Bootstrap,
            _ => Mode::Advance,
        };
        let request = StepRequest {
            to_snapshot: text(&case[0]).context("to")?,
            to_date: "2099-09-01".to_owned(),
            to_sido: strings(&case[2]),
            from_sido: None,
            from_snapshot: text(&case[1]),
        };
        let found = run_id(
            &request,
            &strings(&case[2]),
            mode,
            &strings(&case[4]),
            case[5].as_u64().context("registry rows")?,
        )?;
        assert_eq!(Some(found), text(&case[6]));
    }
    Ok(())
}

/// A renumbered lot goes by its code change, whatever official records its past has beside it. Lot 3
/// is new: a record that names lot 2's old number does not take lot 2's id.
#[test]
fn a_renumbered_lot_keeps_its_id_whatever_its_past_records() -> anyhow::Result<()> {
    let (_directory, stage) = stage()?;
    stage.connection().execute_batch(
        "INSERT INTO lineage_pair VALUES
           ('9999910100100010000', '9999920100100010000', 'code_change', 'inferred', 'n', NULL, NULL, 'a', 'b'),
           ('9999920100200050000', '9999920100100010000', 'registration_conversion', 'official', 't', NULL, NULL, 'a', 'b'),
           ('9999910100100020000', '9999920100100020000', 'code_change', 'inferred', 'n', NULL, NULL, 'a', 'b'),
           ('9999910100100010000', '9999920100100020000', 'jibun_change', 'official', 't', NULL, NULL, 'a', 'b'),
           ('9999910100100020000', '9999920100100030000', 'jibun_change', 'official', 't', NULL, NULL, 'a', 'b')",
    )?;
    carry(&stage, "2099-09-01")?;
    assert_eq!(
        pairs(
            &stage,
            "SELECT successor_pnu, predecessor_pnu FROM registry_carry ORDER BY 1"
        )?,
        [
            ["9999920100100010000", "9999910100100010000"],
            ["9999920100100020000", "9999910100100020000"],
        ]
    );
    let conflicts: i64 =
        stage
            .connection()
            .query_row("SELECT count(*) FROM lineage_conflicts", [], |row| {
                row.get(0)
            })?;
    assert_eq!(conflicts, 0);
    Ok(())
}
