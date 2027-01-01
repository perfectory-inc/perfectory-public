//! A few lands whose tables change run after run, and what their documents say then.

use std::sync::Arc;

use anyhow::bail;
use foundation_publisher_silver::duckdb_parquet_stage::{create_contract_table, open_engine};
use foundation_serving_files::shape::{file_key, list_key, List};
use foundation_serving_files::shelf::Shelf;

use super::*;
use crate::gold_versions_support::contract;

const REGISTRY: &str = PLACES_SOURCE.as_str();
const NUMBERS: &str = place_door::NUMBERS_SOURCE.as_str();
const FACTORIES: &str = "silver.registered_factory";
const ELECTRICITY: &str = "silver.building_energy_monthly_electricity";
const GAS: &str = "silver.building_energy_monthly_gas";
const DEALS: &str = "gold.parcel_real_transaction";
const TABLES: [&str; 7] = [
    REGISTRY,
    NUMBERS,
    place_door::CODES_SOURCE.as_str(),
    FACTORIES,
    ELECTRICITY,
    GAS,
    DEALS,
];

const SIDOS: [&str; 2] = ["98", "99"];

/// One whose source comes whole each time, one of two tables that are added to, and one of what a day changes.
const SECTIONS: [&str; 3] = ["factories", "energy", "deals"];

/// No deal of a document, whatever number of them its row says.
const NONE_SHOWN: &str = r#"{"transactions":[]}"#;

/// The one 동 of a 시도 here.
fn town(sido: &str) -> String {
    format!("{sido}99910100")
}

/// The number of a lot of that 동.
fn pnu(sido: &str, lot: u32) -> String {
    format!("{}1{lot:04}0000", town(sido))
}

/// The id of the land first registered as that lot.
fn id(sido: &str, lot: u32) -> String {
    format!("{lot:08x}-0000-5000-8000-0000000000{sido}")
}

/// The tables the lands are told of by, each row with the snapshot it came in, and the bucket of their documents.
struct Lands {
    connection: Connection,
    shelf: Arc<Shelf>,
    work: TempDir,
    pins: InputPins,
    days: BTreeMap<String, BTreeMap<String, String>>,
    lost: BTreeSet<(String, i64)>,
    code: &'static str,
}

impl Tables for Lands {
    fn connection(&self) -> &Connection {
        &self.connection
    }

    fn at<'a>(&self, pins: &'a InputPins) -> anyhow::Result<Source<'a>> {
        for (table, at) in &pins.0 {
            let name = table.replace('.', "_");
            self.connection.execute_batch(&format!(
                "CREATE OR REPLACE VIEW {name} AS SELECT * EXCLUDE (came) FROM {name}_rows WHERE came <= {at};"
            ))?;
        }
        Ok(Source::Local)
    }
}

impl Lands {
    /// `lots` lands born in each 시도, and where each of them is.
    async fn new(lots: u32) -> anyhow::Result<Self> {
        let connection = open_engine(None, None)?;
        for table in TABLES {
            let name = format!("{}_rows", table.replace('.', "_"));
            create_contract_table(&connection, contract(table)?, &name)?;
            connection.execute_batch(&format!("ALTER TABLE {name} ADD COLUMN came BIGINT;"))?;
        }
        let mut lands = Self {
            connection,
            shelf: Arc::default(),
            work: tempfile::tempdir()?,
            pins: InputPins(TABLES.map(|table| (table.to_owned(), 0)).into()),
            days: BTreeMap::new(),
            lost: BTreeSet::new(),
            code: "1",
        };
        let of = |sido| (1..=lots).map(move |lot| (sido, lot, Some(lot)));
        lands.release(&SIDOS.into_iter().flat_map(of).collect::<Vec<_>>())?;
        lands.place().await?;
        Ok(lands)
    }

    /// Writes to `table` once more.
    fn write(
        &mut self,
        table: &str,
        columns: &str,
        rows: impl Iterator<Item = String>,
    ) -> anyhow::Result<()> {
        let at = self.pins.0.entry(table.to_owned()).or_default();
        *at += 1;
        self.connection.execute_batch(&format!(
            "INSERT INTO {}_rows BY NAME SELECT *, {at} AS came FROM (VALUES {}) rows ({columns});",
            table.replace('.', "_"),
            rows.collect::<Vec<_>>().join(", ")
        ))?;
        Ok(())
    }

    /// Another release of the registry: each of these lands with the lot whose number it shows, none when it ended.
    fn release(&mut self, lands: &[(&str, u32, Option<u32>)]) -> anyhow::Result<()> {
        let version = self.pins.of(REGISTRY)? + 1;
        let places = lands.iter().map(|(sido, lot, shows)| {
            let (status, code) = shows.map_or_else(
                || ("historic", "NULL".to_owned()),
                |lot| ("current", format!("'{}'", pnu(sido, lot))),
            );
            format!(
                "('parcel', '{sido}', '{}', '{status}', {code}, {version}, 'active')",
                id(sido, *lot)
            )
        });
        self.write(
            REGISTRY,
            "unit, scope, place_id, status, current_code, version_seq, row_state",
            places,
        )?;
        let numbers = lands.iter().map(|(sido, lot, shows)| {
            format!(
                "('{}', '{}', '{}', {version}, '{}')",
                pnu(sido, shows.unwrap_or(*lot)),
                id(sido, *lot),
                town(sido),
                shows.map_or("removed", |_| "active")
            )
        });
        self.write(
            NUMBERS,
            "pnu, place_id, place_unit, version_seq, row_state",
            numbers,
        )
    }

    /// Another edition of the factories: the company on each of these lots.
    fn factories(&mut self, lots: &[(&str, u32, &str)]) -> anyhow::Result<()> {
        let edition = self.pins.of(FACTORIES)? + 1;
        let rows = lots.iter().enumerate().map(|(line, (sido, lot, company))| {
            let pnu = pnu(sido, *lot);
            format!("('{pnu}', '{company}', {line}, 'edition-{edition}', to_timestamp({edition}))")
        });
        self.write(
            FACTORIES,
            "pnu, company_name, source_line_number, source_snapshot_id, ingested_at_utc",
            rows,
        )
    }

    /// What the one meter of each of these lots says from now on.
    fn energy(&mut self, table: &str, lots: &[(&str, u32, u32)]) -> anyhow::Result<()> {
        let at = self.pins.of(table)? + 1;
        let rows = lots.iter().map(|(sido, lot, amount)| {
            let pnu = pnu(sido, *lot);
            let lot = format!(
                "'{}', '{}', '0', '{}', '{}'",
                &pnu[..5],
                &pnu[5..10],
                &pnu[11..15],
                &pnu[15..]
            );
            format!(
                "({lot}, '{pnu}', '209901', '{amount}', '20990{at}', to_timestamp({at}), 'active')"
            )
        });
        self.write(
            table,
            "sigungu_cd, bjdong_cd, san_gubun, bonbeon, bubeon, pnu, use_ym, usage_amount, vintage, ingested_at_utc, \
             row_state",
            rows,
        )
    }

    /// How many deals each of these lands has from now on, shown as `transactions`.
    fn deals(&mut self, lands: &[(&str, u32, u32)], transactions: &str) -> anyhow::Result<()> {
        let version = self.pins.of(DEALS)? + 1;
        let rows = lands.iter().map(|(sido, lot, total)| {
            let (id, town, pnu) = (id(sido, *lot), town(sido), pnu(sido, *lot));
            format!("('{id}', '{town}', '{pnu}', '{transactions}', {total}, {version}, 'active')")
        });
        self.write(
            DEALS,
            "place_id, place_unit, pnu, real_transaction_json, transaction_total, version_seq, row_state",
            rows,
        )
    }

    fn writer(&self) -> Writer<Arc<Shelf>> {
        Writer::new(Arc::clone(&self.shelf), "0a1b")
    }

    /// The edition the registry is of.
    fn edition(&self) -> anyhow::Result<String> {
        Ok(edition_of(self.pins.of(REGISTRY)?))
    }

    /// Puts where every land that stands is, as the lane before this one does.
    async fn place(&self) -> anyhow::Result<()> {
        let writer = self.writer();
        let held = writer.held(&self.edition()?, PARCEL).await?;
        let sections = land_documents::sections(DocumentFile::Slow)?;
        for sido in SIDOS {
            let rows = self.work.path().join(format!("places-{sido}.parquet"));
            self.connection.execute_batch(&format!(
                "COPY (SELECT '{}' || place_id AS key, '{{}}' AS value, false AS other_source \
                 FROM gold_place_id_registry_rows WHERE scope = '{sido}' \
                 GROUP BY place_id HAVING arg_max(status, came) = 'current' ORDER BY key) \
                 TO '{}' (FORMAT parquet, COMPRESSION zstd);",
                town(sido),
                rows.display()
            ))?;
            let registry = self.pins.of(REGISTRY)?;
            let part = Part {
                section: PLACE.to_owned(),
                whole: true,
                rows,
                built: Built {
                    tables: BTreeMap::from([(REGISTRY.to_owned(), registry)]),
                    ..Built::default()
                },
                least: 0,
            };
            writer.documents(&held, sido, &sections, vec![part]).await?;
        }
        Ok(())
    }

    /// The lists of the documents' files in the edition of the registry, by what they are of.
    async fn lists(&self) -> anyhow::Result<BTreeMap<&'static str, List>> {
        let (pointer, edition) = (Shelf::pointer(&self.shelf).await?, self.edition()?);
        let objects = self.shelf.objects.lock().await.clone();
        let mut lists = BTreeMap::new();
        for file in DocumentFile::ALL {
            let dataset = land_documents::dataset(file);
            if let Some(name) = pointer.list_of(&edition, dataset) {
                let list = serde_json::from_slice(&objects[&list_key(dataset, name)])?;
                lists.insert(dataset, list);
            }
        }
        Ok(lists)
    }

    /// Puts the edition of the registry in service.
    async fn switch(&self) -> anyhow::Result<()> {
        let (pointer, edition) = (Shelf::pointer(&self.shelf).await?, self.edition()?);
        let lists: Vec<_> = DocumentFile::ALL
            .into_iter()
            .map(land_documents::dataset)
            .filter_map(|dataset| Some((dataset, pointer.list_of(&edition, dataset)?)))
            .collect();
        self.shelf.publish(&edition, &lists).await;
        Ok(())
    }

    /// One run for `sections` in the 시도 `named`.
    async fn run(
        &mut self,
        sections: &[&str],
        named: &[&str],
    ) -> anyhow::Result<Result<(&'static str, Value), NotYet>> {
        let version = self.code.repeat(64);
        let sections = sections.iter().map(|name| format!("{name}={version}"));
        let reading = Reading {
            edition: self.edition()?,
            pins: self.pins.clone(),
            days: self.days.clone(),
            sections: asked(&sections.collect::<Vec<_>>().join(","))?,
            named: named.iter().map(|sido| (*sido).to_owned()).collect(),
            lost: self.lost.clone(),
        };
        let writer = self.writer();
        let there = there(&writer, &reading.edition).await?;
        self.shelf.put_since().await;
        bring(self, &writer, &there, &reading).await
    }

    /// What one run for every section and 시도 says, and how many files it put that a list names.
    async fn done(&mut self) -> anyhow::Result<(Value, usize)> {
        let Ok((outcome, said)) = self.run(&SECTIONS, &[]).await? else {
            bail!("it waits");
        };
        let did = brought(&said).is_empty() && said["held"] == json!([]);
        ensure!((outcome == "unchanged") == did, "{outcome}: {said}");
        let lists = self.lists().await?;
        let named: BTreeSet<String> = lists
            .iter()
            .flat_map(|(dataset, list)| {
                let names = list.files().iter().map(|file| &file.name);
                names.map(move |name| file_key(dataset, name))
            })
            .collect();
        let put = self.shelf.put_since().await;
        let files = put.iter().filter(|key| named.contains(*key)).count();
        ensure!(said["files"] == files, "it put {files} files: {said}");
        Ok((said, files))
    }
}

/// What became of each section a run brought up: how, of how many lands it gave a row, and how many have it now.
fn brought(said: &Value) -> Vec<String> {
    let sections = said["sections"].as_object().into_iter().flatten();
    sections
        .flat_map(|(section, sidos)| {
            let sidos = sidos.as_object().into_iter().flatten();
            sidos.map(move |(sido, said)| {
                let how = said["how"].as_str().unwrap_or_default();
                format!(
                    "{section} {sido}: {how} {} {}",
                    said["rows"], said["places"]
                )
            })
        })
        .collect()
}

/// However often it was brought up, and in whatever order its tables changed, every document is the one a single run makes
/// of the tables as they are, and is said to be of the same.
#[tokio::test]
async fn brought_up_in_turn_they_are_what_is_made_at_once() -> anyhow::Result<()> {
    let mut lands = Lands::new(3).await?;
    // Two of the numbers are no land's yet.
    let elsewhere = [("98", 4, "마"), ("99", 7, "바")];
    let first = [
        ("98", 1, "가"),
        ("98", 2, "나"),
        ("99", 1, "다"),
        ("99", 2, "라"),
    ];
    lands.factories(&[&first[..], &elsewhere].concat())?;
    lands.energy(ELECTRICITY, &[("98", 1, 20), ("99", 1, 10)])?;
    lands.energy(GAS, &[("98", 2, 5)])?;
    lands.deals(&[("99", 1, 2)], NONE_SHOWN)?;
    let (said, _) = lands.done().await?;
    assert_eq!(
        brought(&said),
        [
            "deals 98: whole 0 0",
            "deals 99: whole 1 1",
            "energy 98: whole 2 2",
            "energy 99: whole 1 1",
            "factories 98: whole 2 2",
            "factories 99: whole 2 2",
        ]
    );
    assert_eq!(lands.done().await?.1, 0);

    // A factory goes, one comes and one has another name. An edition comes whole, so every land of
    // either is looked at again.
    let second = [
        ("98", 2, "나"),
        ("98", 3, "사"),
        ("99", 1, "다"),
        ("99", 2, "아"),
    ];
    lands.factories(&[&second[..], &elsewhere].concat())?;
    let (said, files) = lands.done().await?;
    assert_eq!(
        brought(&said),
        ["factories 98: changes 3 2", "factories 99: changes 2 2"]
    );
    assert_eq!(files, 2);
    lands.switch().await?;

    lands.energy(ELECTRICITY, &[("99", 1, 11)])?;
    lands.energy(GAS, &[("99", 2, 6)])?;
    lands.deals(&[("99", 1, 0), ("98", 3, 1)], NONE_SHOWN)?;
    let (said, _) = lands.done().await?;
    assert_eq!(
        brought(&said),
        [
            "deals 98: changes 1 1",
            "deals 99: changes 1 0",
            "energy 98: changes 0 2",
            "energy 99: changes 2 2",
        ]
    );

    // One land shows another number, one ends and one is new: an edition beside the one in service.
    lands.release(&[("99", 3, Some(7)), ("98", 2, None), ("98", 4, Some(4))])?;
    let Err(NotYet::Waits(why)) = lands.run(&SECTIONS, &[]).await? else {
        bail!("its lands are nowhere yet");
    };
    assert!(why.contains("release 2"), "{why}");
    lands.place().await?;
    let (said, _) = lands.done().await?;
    assert_eq!(
        brought(&said),
        [
            "deals 98: changes 2 1",
            "deals 99: changes 1 0",
            "energy 98: changes 2 1",
            "energy 99: changes 1 2",
            "factories 98: changes 2 2",
            "factories 99: changes 1 3",
        ]
    );
    assert_eq!(lands.done().await?.1, 0);

    let in_turn = lands.lists().await?;
    lands.shelf = Arc::default();
    lands.place().await?;
    let (said, _) = lands.done().await?;
    assert!(brought(&said).iter().all(|said| said.contains(": whole ")));
    let at_once = lands.lists().await?;
    assert_eq!(at_once.len(), in_turn.len());
    assert!(in_turn
        .iter()
        .all(|(dataset, list)| at_once[dataset].says_as(list)));
    Ok(())
}

/// What a section came to say of too few lands, or cannot say at all, is not said: it stays as it was, with the day it was
/// of, and no other waits for it.
#[tokio::test]
async fn a_section_that_is_refused_stays_as_it_was() -> anyhow::Result<()> {
    let mut lands = Lands::new(20).await?;
    let on = |sido, lots: u32| (1..=lots).map(move |lot| (sido, lot, "가"));
    let every: Vec<_> = on("98", 20).chain(on("99", 20)).collect();
    let day = |day: &str| BTreeMap::from([(WHOLE.to_owned(), day.to_owned())]);
    lands.factories(&every)?;
    lands.energy(ELECTRICITY, &[("99", 1, 10)])?;
    lands.deals(&[("99", 1, 2)], NONE_SHOWN)?;
    lands.days.insert(FACTORIES.to_owned(), day("2099-01-01"));
    lands.done().await?;
    let before = lands.lists().await?;

    // Half of an edition, and deals no document can show.
    lands.factories(&on("98", 20).chain(on("99", 2)).collect::<Vec<_>>())?;
    lands.energy(ELECTRICITY, &[("99", 1, 11)])?;
    lands.deals(&[("99", 2, 1)], r#"{"transactions":[{}]}"#)?;
    lands.days.insert(FACTORIES.to_owned(), day("2099-02-01"));
    for _ in 0..2 {
        let (said, _) = lands.done().await?;
        let held = said["held"].as_array().context("nothing is held")?;
        let held: Vec<_> = held
            .iter()
            .map(|held| (&held["section"], &held["sido"]))
            .collect();
        assert_eq!(
            held,
            [
                (&json!("deals"), &json!("99")),
                (&json!("factories"), &json!("99"))
            ]
        );
        let after = lands.lists().await?;
        let built = |lists: &BTreeMap<&str, List>, dataset: &str, section: &str, sido: &str| {
            lists[dataset].facts()[section].built[sido].clone()
        };
        let old = |dataset, section, sido| {
            built(&after, dataset, section, sido) == built(&before, dataset, section, sido)
        };
        assert!(old("parcel", "factories", "99") && old("parcel-daily", "deals", "99"));
        assert!(!old("parcel", "factories", "98") && !old("parcel", "energy", "99"));
        let days: Vec<_> = SIDOS
            .map(|sido| built(&after, "parcel", "factories", sido).as_of)
            .into();
        assert!(days[0].values().eq(["2099-02-01"]) && days[1].values().eq(["2099-01-01"]));
    }

    lands.factories(&every)?;
    lands.deals(&[("99", 2, 1)], NONE_SHOWN)?;
    let (said, _) = lands.done().await?;
    assert_eq!(said["held"], json!([]));
    assert!(brought(&said).contains(&"deals 99: changes 1 2".to_owned()));
    Ok(())
}

/// What a run reads again is no more than what its files lack.
#[tokio::test]
async fn a_run_makes_what_its_files_lack() -> anyhow::Result<()> {
    let mut lands = Lands::new(2).await?;
    lands.factories(&[("98", 1, "가"), ("99", 1, "나")])?;
    lands.energy(ELECTRICITY, &[("99", 1, 10)])?;
    lands.done().await?;

    // The day alone: of a 시도 by itself, where the table tells of each.
    let day = |sido: &str| (sido.to_owned(), "2099-02-01".to_owned());
    lands.days.insert(FACTORIES.to_owned(), [day("98")].into());
    let (said, files) = lands.done().await?;
    assert_eq!(
        (brought(&said), files),
        (vec!["factories 98: day 0 1".to_owned()], 0)
    );
    assert!(said["undated"]["factories"].is_array(), "{said}");

    // A snapshot that is no more: what changed since cannot be told.
    lands.lost.insert((ELECTRICITY.to_owned(), 1));
    lands.energy(ELECTRICITY, &[("99", 2, 10)])?;
    let (said, _) = lands.done().await?;
    assert_eq!(
        brought(&said),
        ["energy 98: whole 0 0", "energy 99: whole 2 2"]
    );

    // Other code: every land again, and no file when it says the same.
    lands.code = "2";
    let (said, files) = lands.done().await?;
    assert_eq!(files, 0);
    assert_eq!(brought(&said).len(), SECTIONS.len() * SIDOS.len());

    // And one section of one 시도 by itself.
    lands.factories(&[("98", 2, "가"), ("99", 2, "나")])?;
    lands.energy(ELECTRICITY, &[("99", 2, 12)])?;
    let Ok((_, said)) = lands.run(&["factories"], &["99"]).await? else {
        bail!("it waits");
    };
    assert_eq!(brought(&said), ["factories 99: changes 2 1"]);
    let (said, _) = lands.done().await?;
    assert_eq!(
        brought(&said),
        [
            "energy 98: changes 0 0",
            "energy 99: changes 1 2",
            "factories 98: changes 2 1",
        ]
    );
    Ok(())
}

#[test]
fn a_setting_names_sections_that_are() {
    let version = "1".repeat(64);
    let refused = [
        "energy".to_owned(),
        "energy=1".to_owned(),
        format!("place={version}"),
        format!("energy={version},energy={version}"),
    ];
    for text in refused {
        assert!(asked(&text).is_err(), "{text}");
    }
}
