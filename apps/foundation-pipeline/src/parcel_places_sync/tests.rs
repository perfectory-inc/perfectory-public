//! A few lands from the registry to an answer: the lane writes them, the edition is put in service, the reader finds them.

use std::future::ready;
use std::sync::Arc;

use foundation_publisher_silver::duckdb::params;
use foundation_publisher_silver::duckdb_parquet_stage::create_contract_table;
use foundation_serving_files::read::{Files, Keys};
use foundation_serving_files::shape::{texts, DOCUMENT, EDITION_KEY};
use foundation_serving_files::shelf::{Answers, Shelf};
use foundation_serving_files::write::{Release, Switched};
use tempfile::TempDir;

use super::*;
use crate::gold_versions_support::contract;

const DATASETS: [&str; 3] = [PARCEL, PARCEL_NUMBER, PARCEL_ID];

/// The one 동 of a 시도 here.
fn town(sido: &str) -> String {
    format!("{sido}99910100")
}

/// The number of a lot of that 동.
pub(crate) fn pnu(sido: &str, lot: u32) -> String {
    format!("{}1{lot:04}0000", town(sido))
}

/// The id of the land first registered as that lot.
pub(crate) fn id(sido: &str, lot: u32) -> String {
    format!("{lot:02x}000000-0000-5000-8000-0000000000{sido}")
}

/// The tables of the lands and the bucket their files go to.
pub(crate) struct Lands {
    pub(crate) connection: Connection,
    pub(crate) shelf: Arc<Shelf>,
    pub(crate) work: TempDir,
    /// The last version of each of the stage's tables, which is its snapshot here.
    pub(crate) tables: BTreeMap<String, i64>,
    pub(crate) code: &'static str,
}

impl Lands {
    /// `lots` lands of each of the 시도 98 and 99, which stand since the first day.
    pub(crate) fn new(lots: u32) -> anyhow::Result<Self> {
        let connection = Connection::open_in_memory()?;
        for table in stage::SOURCES.into_iter().chain([stage::NAMES_SOURCE]) {
            let name = table.as_str().replace('.', "_");
            create_contract_table(&connection, contract(table.as_str())?, &name)?;
        }
        let lands = Self {
            connection,
            shelf: Arc::default(),
            work: tempfile::tempdir()?,
            tables: stage::SOURCES
                .map(|table| (table.as_str().to_owned(), 1))
                .into(),
            code: "1",
        };
        // The 시도 and 시군구 have places in the registry too.
        lands.connection.execute_batch(
            "INSERT INTO gold_place_id_registry BY NAME SELECT 1 AS version_seq, 'admin' AS unit, 'national' AS scope, \
             'x' AS place_id, 'current' AS status",
        )?;
        for sido in ["98", "99"] {
            lands.connection.execute(
                "INSERT INTO silver_legal_dong_code BY NAME SELECT DATE '2090-01-01' AS snapshot_date, ? AS region_cd, \
                 '가상시 가상동' AS full_name, '존재' AS status",
                params![town(sido)],
            )?;
            for lot in 1..=lots {
                lands.stands(sido, lot)?;
            }
        }
        Ok(lands)
    }

    fn stands(&self, sido: &str, lot: u32) -> anyhow::Result<()> {
        let (id, code) = (id(sido, lot), pnu(sido, lot));
        self.registry(1, sido, lot, "current", Some(&code))?;
        self.line(sido, lot, &code)?;
        self.point(1, &id, &code, 127.123)
    }

    /// What the registry says from `version` on of the land first registered as the lot `lot` of `sido`.
    fn registry(
        &self,
        version: i64,
        sido: &str,
        lot: u32,
        status: &str,
        code: Option<&str>,
    ) -> anyhow::Result<()> {
        self.connection.execute(
            "INSERT INTO gold_place_id_registry BY NAME SELECT ? AS version_seq, 'parcel' AS unit, ? AS scope, \
             ? AS place_id, ? AS status, ? AS current_code",
            params![version, sido, id(sido, lot), status, code],
        )?;
        Ok(())
    }

    /// A number that land has had since the first day.
    fn line(&self, sido: &str, lot: u32, code: &str) -> anyhow::Result<()> {
        self.connection.execute(
            "INSERT INTO gold_place_id_bridge BY NAME SELECT 1 AS version_seq, 'parcel' AS unit, ? AS scope, \
             ? AS place_id, ? AS code, '2090-01-01' AS valid_from",
            params![sido, id(sido, lot), code],
        )?;
        Ok(())
    }

    fn point(&self, version: i64, id: &str, code: &str, lon: f64) -> anyhow::Result<()> {
        self.connection.execute(
            "INSERT INTO gold_parcel_marker BY NAME SELECT ? AS version_seq, ? AS pnu, ? AS place_id, \
             ? AS place_unit, ? AS marker_lon, 36.123::DOUBLE AS marker_lat",
            params![version, code, id, code.get(..10), lon],
        )?;
        Ok(())
    }

    pub(crate) fn writer(&self) -> Writer<Arc<Shelf>> {
        Writer::new(Arc::clone(&self.shelf), "0a1b")
    }

    /// The edition the registry is of.
    pub(crate) fn edition(&self) -> String {
        edition_of(self.tables[PLACES_SOURCE.as_str()])
    }

    /// One run of the lane, narrowed to `named`: its outcome, its summary and what it put.
    pub(crate) async fn run(
        &self,
        named: &[&str],
    ) -> anyhow::Result<(&'static str, Value, Vec<String>)> {
        self.shelf.put_since().await;
        let reading = Reading {
            edition: self.edition(),
            tables: self.tables.clone(),
            month: "2099-12".to_owned(),
            code: self.code.to_owned(),
            named: named.iter().map(|sido| (*sido).to_owned()).collect(),
        };
        let writer = self.writer();
        let there = There::of(&writer, &reading.edition).await?;
        let files = tempfile::tempdir_in(self.work.path())?;
        let source = Source::Local;
        // A snapshot here is the version it holds.
        let held_at = |_: &str, snapshot| -> anyhow::Result<Option<i64>> { Ok(Some(snapshot)) };
        let made = make(
            &self.connection,
            &source,
            &reading,
            &there,
            &held_at,
            files.path(),
        )?;
        let unnamed = stage::nameless(&self.connection, &source)?;
        let (outcome, summary) = finish(&writer, &there, &reading, made.as_ref(), &unnamed).await?;
        Ok((outcome, summary, self.shelf.put_since().await))
    }

    /// Puts the edition of the registry in service.
    pub(crate) async fn switch(&self) -> anyhow::Result<()> {
        let registry = PLACES_SOURCE.as_str();
        let release = Release {
            edition: &self.edition(),
            table: registry,
            snapshot: self.tables[registry],
            datasets: &DATASETS,
            unasked: &DATASETS,
            rehearsal: false,
        };
        let standing = ready(stage::standing(&self.connection, &Source::Local));
        let service = Answers::default();
        let switched = self.writer().switch(&release, standing, &service).await?;
        ensure!(matches!(switched, Switched::Now(..)), "{switched:?}");
        Ok(())
    }

    /// Why a run is refused, which put nothing then.
    async fn refused(&self, named: &[&str]) -> anyhow::Result<String> {
        let before = self.shelf.objects.lock().await.clone();
        let refused = self.run(named).await.err().context("the run was done")?;
        ensure!(
            *self.shelf.objects.lock().await == before,
            "it put something"
        );
        Ok(format!("{refused:#}"))
    }

    /// The point of the land a customer finds by `number` or, given none, by `id`, and the edition it is of.
    async fn found(&self, number: Option<&str>, id: &str) -> anyhow::Result<Option<(f64, String)>> {
        let files = Files::new(Arc::clone(&self.shelf), &DATASETS, 1 << 20);
        let edition = files.pointer().await?.edition;
        let edition = files.open_edition(edition, &[]).await?;
        let (dataset, asked) = number.map_or((PARCEL_ID, id), |number| (PARCEL_NUMBER, number));
        let one = |key: &str| vec![Keys::One(key.to_owned())];
        let ways = files
            .rows(&edition, dataset, one(asked), &["born_in", "place_id"])
            .await?;
        let Some(way) = ways.first().filter(|way| way.num_rows() == 1) else {
            return Ok(None);
        };
        let place_id = match texts(way, "place_id")?.value(0) {
            "" => asked,
            other => other,
        };
        ensure!(place_id == id, "it leads to {place_id}");
        let key = format!("{}{place_id}", texts(way, "born_in")?.value(0));
        let lands = files.rows(&edition, PARCEL, one(&key), &[DOCUMENT]).await?;
        let land = lands.first().context("it leads to no land")?;
        let document: Value = serde_json::from_str(texts(land, DOCUMENT)?.value(0))?;
        let lon = document["sections"][PLACE]["lon"]
            .as_f64()
            .context("it lies nowhere")?;
        Ok(Some((lon, edition.edition.edition.clone())))
    }
}

/// The dataset an object is of.
fn dataset(key: &str) -> &str {
    key.split('/').nth(1).unwrap_or_default()
}

/// The files among what was put, by their datasets.
fn files_of(put: &[String]) -> Vec<&str> {
    put.iter()
        .filter(|key| key.contains("/files/"))
        .map(|key| dataset(key))
        .collect()
}

#[tokio::test]
async fn a_customer_finds_a_land_by_its_number_and_by_its_id() -> anyhow::Result<()> {
    let lands = Lands::new(2)?;
    let (outcome, summary, put) = lands.run(&[]).await?;
    assert_eq!(outcome, "changed");
    let pointer = Shelf::pointer(&lands.shelf).await?;
    assert_eq!(pointer.editions(), ("", Some("1")));
    lands.switch().await?;

    let found = Some((127.123, "1".to_owned()));
    for sido in ["98", "99"] {
        let id = id(sido, 2);
        assert_eq!(lands.found(Some(&pnu(sido, 2)), &id).await?, found);
        assert_eq!(lands.found(None, &id).await?, found);
    }
    assert_eq!(lands.found(Some(&pnu("99", 3)), "").await?, None);
    // A run that ends in the middle leaves lands no way leads to rather than ways to no land.
    let mut order: Vec<&str> = put.iter().map(|key| dataset(key)).collect();
    order.retain(|name| DATASETS.contains(name));
    order.dedup();
    assert_eq!(order, [PARCEL_NUMBER, PARCEL_ID, PARCEL]);
    assert_eq!(
        (&summary["numbers"], &summary["ids"]),
        (&json!(4), &json!(4))
    );
    assert_eq!(
        summary["lands"]["99"],
        json!({"given": 2, "gone": 0, "standing": 2, "unplaced": 0})
    );
    assert_eq!(summary["files"], files_of(&put).len());
    let there = There::of(&lands.writer(), "1").await?;
    let built = there.places.built(PLACE, "99").context("it is not said")?;
    let as_of = BTreeMap::from([(MAP.to_owned(), "2099-12".to_owned())]);
    assert_eq!(built.as_of, as_of);
    Ok(())
}

/// Each says when it was built from what: a run after it knows by that alone that nothing is behind.
#[tokio::test]
async fn a_run_nothing_moved_since_puts_nothing() -> anyhow::Result<()> {
    let mut lands = Lands::new(2)?;
    lands.run(&[]).await?;
    let (outcome, _, put) = lands.run(&[]).await?;
    assert_eq!((outcome, put), ("unchanged", Vec::new()));

    // Other code reads every land again, and what it makes the same is not put again.
    lands.code = "2";
    let (outcome, summary, put) = lands.run(&[]).await?;
    assert_eq!(outcome, "changed");
    assert_eq!(summary["lands"]["99"]["given"], 2);
    assert_eq!(files_of(&put), Vec::<&str>::new());
    let (outcome, _, put) = lands.run(&[]).await?;
    assert_eq!((outcome, put), ("unchanged", Vec::new()));
    Ok(())
}

#[tokio::test]
async fn a_point_that_moved_changes_the_file_of_its_town_alone() -> anyhow::Result<()> {
    let mut lands = Lands::new(2)?;
    lands.run(&[]).await?;
    lands.switch().await?;
    lands.point(2, &id("99", 1), &pnu("99", 1), 127.1234)?;
    lands
        .tables
        .insert(stage::SOURCES[2].as_str().to_owned(), 2);

    let (_, summary, put) = lands.run(&[]).await?;
    assert_eq!(summary["lands"]["99"]["given"], 1);
    assert_eq!(summary["lands"]["98"]["given"], 0);
    assert_eq!(files_of(&put), [PARCEL]);
    let others: Vec<&String> = put
        .iter()
        .filter(|key| *key != EDITION_KEY && dataset(key) != PARCEL)
        .collect();
    assert!(others.is_empty(), "{others:?}");
    let found = lands.found(Some(&pnu("99", 1)), &id("99", 1)).await?;
    assert_eq!(found, Some((127.1234, "1".to_owned())));
    Ok(())
}

/// AWS takes back the machine a run is on in the middle: what it has listed is there, and the next does the rest.
#[tokio::test]
async fn a_run_that_was_cut_goes_on_from_what_it_left() -> anyhow::Result<()> {
    let mut lands = Lands::new(2)?;
    lands.run(&[]).await?;
    lands.switch().await?;
    for sido in ["98", "99"] {
        lands.point(2, &id(sido, 1), &pnu(sido, 1), 127.1234)?;
    }
    lands
        .tables
        .insert(stage::SOURCES[2].as_str().to_owned(), 2);
    let (_, _, put) = lands.run(&[]).await?;
    let lists: Vec<&str> = put
        .iter()
        .filter_map(|key| key.strip_prefix("serving/parcel/lists/")?.split('-').next())
        .collect();
    let [first, last] = lists[..] else {
        bail!("the lands of each 시도 are listed by themselves: {lists:?}");
    };
    // The pointer as it was between the two.
    let pointer = lands.shelf.objects.lock().await[EDITION_KEY].clone();
    let cut = std::str::from_utf8(&pointer)?.replace(last, first);
    Shelf::put(&lands.shelf, EDITION_KEY.to_owned(), cut).await;
    let (here, there) = (id("98", 1), id("99", 1));
    let moved = Some((127.1234, "1".to_owned()));
    assert_eq!(lands.found(None, &here).await?, moved);
    assert_ne!(lands.found(None, &there).await?, moved);

    let (_, summary, _) = lands.run(&[]).await?;
    assert_eq!(summary["lands"]["99"]["given"], 1);
    assert_eq!(lands.found(None, &there).await?, moved);
    Ok(())
}

/// A release of the registry is another edition: what a customer asks is answered from the one of before until all of the
/// new one is there.
#[tokio::test]
async fn another_release_is_written_beside_the_one_in_service() -> anyhow::Result<()> {
    let mut lands = Lands::new(2)?;
    lands.run(&[]).await?;
    lands.switch().await?;
    let (land, again) = (id("99", 1), pnu("99", 7));
    lands.registry(2, "99", 1, "current", Some(&again))?;
    lands.connection.execute_batch(&format!(
        "INSERT INTO gold_place_id_bridge BY NAME SELECT * REPLACE (2 AS version_seq, '{again}' AS code, '2099-01-01' AS valid_from) \
         FROM gold_place_id_bridge WHERE place_id = '{land}'"
    ))?;
    for table in &stage::SOURCES[..2] {
        lands.tables.insert(table.as_str().to_owned(), 2);
    }

    lands.run(&[]).await?;
    assert_eq!(lands.found(Some(&again), &land).await?, None);
    lands.switch().await?;
    let found = Some((127.123, "2".to_owned()));
    assert_eq!(lands.found(Some(&again), &land).await?, found);
    assert_eq!(lands.found(Some(&pnu("99", 1)), &land).await?, found);
    Ok(())
}

/// What a person tries on one 시도 is what the whole run after it goes on from.
#[tokio::test]
async fn one_region_alone_is_listed_and_the_rest_follows() -> anyhow::Result<()> {
    let mut lands = Lands::new(2)?;
    let (_, summary, _) = lands.run(&["99"]).await?;
    assert_eq!(
        summary["lands"].as_object().map(serde_json::Map::len),
        Some(1)
    );
    let alone = lands.switch().await.err();
    let alone = alone.context("the nation is not there")?.to_string();
    assert!(
        alone.contains("stand in 98") && !alone.contains("stand in 99"),
        "{alone}"
    );
    let (outcome, _, put) = lands.run(&["99"]).await?;
    assert_eq!((outcome, put), ("unchanged", Vec::new()));

    let (_, summary, _) = lands.run(&[]).await?;
    let given = |sido: &str| summary["lands"][sido]["given"].as_u64();
    assert_eq!((given("98"), given("99")), (Some(2), Some(0)));
    lands.switch().await?;
    let there = id("98", 1);
    assert!(lands.found(None, &there).await?.is_some());
    let other = (pnu("99", 2), id("99", 2));
    assert!(lands.found(Some(&other.0), &other.1).await?.is_some());

    // And one 시도 tried again takes nothing from the others.
    lands.point(2, &there, &pnu("98", 1), 127.1234)?;
    lands
        .tables
        .insert(stage::SOURCES[2].as_str().to_owned(), 2);
    lands.run(&["98"]).await?;
    assert_eq!(
        lands.found(None, &there).await?,
        Some((127.1234, "1".to_owned()))
    );
    assert!(lands.found(Some(&other.0), &other.1).await?.is_some());
    Ok(())
}

#[tokio::test]
async fn a_region_tied_to_another_is_not_read_alone() -> anyhow::Result<()> {
    let lands = Lands::new(1)?;
    lands.line("98", 1, &pnu("99", 9))?;
    let refused = lands.refused(&["99"]).await?;
    assert!(refused.contains("1 numbers tie"), "{refused}");
    let refused = lands.refused(&["97"]).await?;
    assert!(refused.contains("97"), "{refused}");
    lands.run(&["98", "99"]).await?;
    Ok(())
}

/// The markers of a land are built after the registry has it.
#[tokio::test]
async fn lands_without_their_points_are_refused() -> anyhow::Result<()> {
    let lands = Lands::new(1)?;
    lands.registry(1, "99", 2, "current", Some(&pnu("99", 2)))?;
    lands.line("99", 2, &pnu("99", 2))?;
    let refused = lands.refused(&[]).await?;
    assert!(
        refused.contains("1 parcels of 시도 99") && !refused.contains("시도 98"),
        "{refused}"
    );
    Ok(())
}

/// The registry keeps every land it ever had: one that says fewer than the last time was not read whole.
#[tokio::test]
async fn lands_that_are_lost_are_refused() -> anyhow::Result<()> {
    let mut lands = Lands::new(2)?;
    // The one number that begins so.
    lands.connection.execute_batch(&format!(
        "INSERT INTO gold_place_id_bridge BY NAME SELECT * REPLACE ('{}' AS code, '' AS valid_from) \
         FROM gold_place_id_bridge WHERE place_id = '{}'",
        pnu("97", 2),
        id("99", 2)
    ))?;
    lands.run(&[]).await?;
    for table in ["gold_place_id_registry", "gold_place_id_bridge"] {
        lands.connection.execute(
            &format!("DELETE FROM {table} WHERE place_id = ?"),
            params![id("99", 2)],
        )?;
    }
    lands.code = "2";
    let refused = lands.refused(&[]).await?;
    for lost in [
        "1 lands of 99",
        "1 numbers of 99",
        "0 numbers of 97",
        "3 ids of 0",
    ] {
        assert!(refused.contains(lost), "{lost}: {refused}");
    }
    Ok(())
}

/// The registry follows a 동 to another code when it is released, so a land may stand under one no list of names has.
#[tokio::test]
async fn a_town_without_a_name_is_said_by_every_run() -> anyhow::Result<()> {
    let lands = Lands::new(2)?;
    let (_, summary, _) = lands.run(&[]).await?;
    assert_eq!(summary["unnamed"], 0);
    lands.connection.execute_batch(
        "UPDATE silver_legal_dong_code SET full_name = '' WHERE region_cd LIKE '98%'",
    )?;
    let (outcome, summary, _) = lands.run(&[]).await?;
    assert_eq!(outcome, "unchanged");
    assert_eq!(summary["unnamed"], 2);
    assert_eq!(summary["unnamed_towns"], json!({ town("98"): 2 }));
    Ok(())
}

#[test]
fn the_month_is_the_parcel_maps() -> anyhow::Result<()> {
    assert_eq!(month_of("vworld-209912")?, "2099-12");
    for other in ["vworld-209913", "vworld-20991", "vworld", ""] {
        assert!(month_of(other).is_err(), "{other}");
    }
    Ok(())
}
