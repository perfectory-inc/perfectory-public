//! Each file of a run loads or is held on its own.

use std::{path::Path, sync::Mutex};

use foundation_publisher_silver::{
    data_go_kr_file_data_stage::{FileDataSource, PlannedFile},
    duckdb_parquet_stage::DuckDbParquetStage,
};

use super::{contract, Held, HeldObject, Passes, Run};
use crate::test_table_pass::{recorded, LocalTables};

const HOUSEHOLDS: &str = "silver.administrative_dong_household";
const POPULATION: &str = "silver.administrative_dong_population";
const LINKAGE: &str = "silver.administrative_dong_to_legal_dong";

/// An edition of `slug`: the contract's header, and a row per one of `rows`, its first cells given and the rest empty.
fn edition(
    directory: &Path,
    source: &FileDataSource,
    slug: &str,
    leaf: &str,
    rows: &[&[&str]],
) -> anyhow::Result<PlannedFile> {
    let header = source.file(slug)?.header()?;
    let mut text = header.join(",") + "\n";
    for row in rows {
        let empty = std::iter::repeat_n("", header.len() - row.len());
        let cells = row.iter().copied().chain(empty).collect::<Vec<_>>();
        text += &(cells.join(",") + "\n");
    }
    file(directory, slug, leaf, &text)
}

fn file(directory: &Path, slug: &str, leaf: &str, text: &str) -> anyhow::Result<PlannedFile> {
    let path = directory.join(leaf);
    let (cp949, _, lossy) = encoding_rs::EUC_KR.encode(text);
    anyhow::ensure!(!lossy, "the fixture is not cp949 text");
    // The linkage is the one UTF-8 file of the three.
    let utf8 = slug == "adm_dong_code_linkage";
    std::fs::write(
        &path,
        if utf8 {
            text.as_bytes()
        } else {
            cp949.as_ref()
        },
    )?;
    Ok(PlannedFile {
        object_key: format!("bronze/source=datagokr__{slug}/{leaf}"),
        landing: format!("bronze/source=datagokr__{slug}/{leaf}"),
        slug: slug.to_owned(),
        path,
        ledger: serde_json::Value::Null,
    })
}

async fn run(warehouse: &Path) -> anyhow::Result<(LocalTables, Run)> {
    let tables = LocalTables::with(warehouse, contract(HOUSEHOLDS)?).await?;
    // The reconciler makes every current table ahead of its table's first load.
    for table in [HOUSEHOLDS, POPULATION, LINKAGE] {
        let current = contract(table)?.current_table();
        let current = current.ok_or_else(|| anyhow::anyhow!("{table} keeps no current table"))?;
        tables.committer().create_table_if_absent(current).await?;
    }
    let run = Run {
        source: FileDataSource::compiled()?,
        committer: tables.committer(),
        catalog: tables.rest()?,
        pins: None,
        ingested_at: chrono::DateTime::from_timestamp(4_071_006_245, 0)
            .ok_or_else(|| anyhow::anyhow!("a valid instant"))?,
    };
    Ok((tables, run))
}

fn names(held: &Held) -> Vec<(&str, &str)> {
    held.iter()
        .map(|(object, reason)| {
            let leaf = object.rsplit('/').next().unwrap_or_default();
            (leaf, reason.name.as_str())
        })
        .collect()
}

/// Coordinator 2026-12-22: the railway stations' new edition dropped a column, and its refusal ended the run before
/// any other file of the lane was committed.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_its_contract_refuses_is_held_and_the_others_load() -> anyhow::Result<()> {
    let warehouse = tempfile::tempdir()?;
    let directory = tempfile::tempdir()?;
    let files = directory.path();
    let (tables, run) = run(warehouse.path()).await?;
    let stage = Mutex::new(DuckDbParquetStage::open(&files.join("stage"))?);
    let month: &[&[&str]] = &[&["9999900001", "2099-01"], &["9999900002", "2099-01"]];
    let next: &[&[&str]] = &[&["9999900001", "2099-02"]];
    let planned = [
        file(
            files,
            "household_count",
            "a-wrong.csv",
            "행정기관코드\n9999900001\n",
        )?,
        edition(files, &run.source, "household_count", "b-month.csv", month)?,
        // Half the rows of the month before it, and none of its own month yet.
        edition(files, &run.source, "household_count", "c-shrunk.csv", next)?,
        edition(files, &run.source, "dong_population", "d-month.csv", month)?,
    ];
    let (mut passes, mut held) = (Passes::new(), Held::new());

    let (editions, _) = run
        .load_files(&stage, &mut passes, &planned, &mut held)
        .await?;

    assert_eq!(editions.len(), 2);
    assert_eq!(
        names(&held),
        [
            ("a-wrong.csv", "household_count"),
            ("c-shrunk.csv", "household_count")
        ]
    );
    let why = held.values().map(|reason| &reason.why).collect::<Vec<_>>();
    assert!(why[0].contains("header"), "{why:?}");
    assert!(why[1].contains("shrank past the 2 rows"), "{why:?}");
    for (table, object) in [
        (HOUSEHOLDS, &planned[1].object_key),
        (POPULATION, &planned[3].object_key),
    ] {
        let name = contract(table)?.table_name;
        let pass = passes
            .remove(table)
            .ok_or_else(|| anyhow::anyhow!("{table} has no pass"))?;
        pass.commit_having_read(None, &run.committer, &stage)
            .await?;
        let commits = tables.commits(name).await?;
        assert_eq!(
            recorded(&commits[0]),
            (Some(object.as_str()), Some("2")),
            "{table}: the held file is not recorded, so it stays owed"
        );
    }
    Ok(())
}

/// A held edition whose table is one whole edition is done with once a later one loads; a held month is not.
#[tokio::test(flavor = "multi_thread")]
async fn a_later_edition_takes_the_place_of_a_held_one() -> anyhow::Result<()> {
    let warehouse = tempfile::tempdir()?;
    let directory = tempfile::tempdir()?;
    let files = directory.path();
    let (tables, run) = run(warehouse.path()).await?;
    let stage = Mutex::new(DuckDbParquetStage::open(&files.join("stage"))?);
    let waiting = |slug: &str| {
        (
            format!("bronze/source=datagokr__{slug}/a-held.csv"),
            HeldObject {
                name: slug.to_owned(),
                why: "refused".to_owned(),
            },
        )
    };
    let mut held = Held::from([waiting("adm_dong_code_linkage"), waiting("household_count")]);
    let row: &[&[&str]] = &[&["", "", "", "", "9999900000", "9999900001", "9999910100"]];
    let month: &[&[&str]] = &[&["9999900001", "2099-01"]];
    let planned = [
        edition(files, &run.source, "adm_dong_code_linkage", "b.csv", row)?,
        edition(files, &run.source, "household_count", "c.csv", month)?,
    ];
    let mut passes = Passes::new();

    run.load_files(&stage, &mut passes, &planned, &mut held)
        .await?;

    assert_eq!(names(&held), [("a-held.csv", "household_count")]);
    let pass = passes
        .remove(LINKAGE)
        .ok_or_else(|| anyhow::anyhow!("{LINKAGE} has no pass"))?;
    let read = ("foundation.received-through".to_owned(), "{}".to_owned());
    pass.commit_having_read(Some(read), &run.committer, &stage)
        .await?;
    let commits = tables.commits(contract(LINKAGE)?.table_name).await?;
    let (Some(objects), rows) = recorded(&commits[0]) else {
        anyhow::bail!("the commit records no object");
    };
    assert_eq!(rows, Some("1"));
    let read = commits[0].summary.get("foundation.received-through");
    assert_eq!(read.map(String::as_str), Some("{}"), "how far it has read");
    assert!(
        objects.contains("a-held.csv") && objects.contains("b.csv"),
        "{objects}"
    );
    Ok(())
}
