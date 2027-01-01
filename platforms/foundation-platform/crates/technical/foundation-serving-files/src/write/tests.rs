//! The writer, against a bucket in memory.

use std::collections::{BTreeMap, BTreeSet};
use std::future::{ready, Future};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use anyhow::{bail, ensure, Context as _};
use arrow_array::{
    ArrayRef, BooleanArray, Date32Array, Float64Array, Int64Array, RecordBatch, StringArray,
};
use chrono::{DateTime, TimeDelta, Utc};
use parquet::arrow::ArrowWriter;
use tempfile::{NamedTempFile, TempDir};

use super::clear::Cleared;
use super::{Cut, Held, Part, Release, Switched, Writer, Written};
use crate::check::Checked;
use crate::customer::Asked;
use crate::datasets::COMPLEX;
use crate::read::{Files, Keys};
use crate::shape::{
    file_key, list_key, texts, Built, FileLine, Pointer, Sample, Section, DOCUMENT, EDITION_KEY,
    KEY, PLACE,
};
use crate::shelf::{Answers, Shelf};
use crate::synthetic::lands;

mod clearing;

const EDITION: &str = "202612-7";
const LAND: &str = "land";
const NUMBER: &str = "number";
const ENERGY: &str = "energy";
const OWNERSHIP: &str = "ownership";
const REGISTRY: &str = "gold.registry";

/// The two 시도 of these tests.
const HERE: &str = "99";
const THERE: &str = "98";

/// What a lane says of a land: a section's text, unless it has it no more, and whether its other source says it.
type Row = (String, Option<String>, bool);

/// A lane of these tests: its bucket, and the files its SQL would leave.
struct Lane {
    shelf: Arc<Shelf>,
    files: TempDir,
}

/// The lands of a town of the other 시도.
fn lands_there(town: u32, count: usize) -> Vec<String> {
    lands(town, count)
        .into_iter()
        .map(|land| land.replacen(HERE, THERE, 1))
        .collect()
}

/// That `section` says `text` of each of the lands.
fn say(lands: &[String], text: &str) -> Vec<Row> {
    let row = |land: &String| {
        let value = format!(r#"{{"says":"{text}","of":"{}"}}"#, &land[11..]);
        (land.clone(), Some(value), false)
    };
    lands.iter().map(row).collect()
}

/// That it says nothing of them any more.
fn say_nothing(lands: &[String]) -> Vec<Row> {
    let row = |land: &String| (land.clone(), None, false);
    lands.iter().map(row).collect()
}

/// What rows of the tables' version `snapshot` were built from.
fn built(snapshot: i64) -> Built {
    Built {
        as_of: BTreeMap::from([("원천".to_owned(), format!("2026-{snapshot:02}"))]),
        tables: BTreeMap::from([
            (REGISTRY.to_owned(), 7),
            ("silver.rows".to_owned(), snapshot),
        ]),
        version: "1".to_owned(),
        closed_revision: snapshot % 3,
        places: 0,
    }
}

/// The edition `edition` of a registry at `snapshot`.
const fn release(edition: &str, snapshot: i64) -> Release<'_> {
    Release {
        edition,
        table: REGISTRY,
        snapshot,
        datasets: &[LAND],
        unasked: &[LAND, NUMBER, "daily"],
        rehearsal: false,
    }
}

/// What a registry answers that keeps no parcels.
fn no_parcels() -> impl Future<Output = anyhow::Result<BTreeMap<String, u64>>> + Send {
    ready(Ok(BTreeMap::new()))
}

/// The rows of a section and a 시도 that a list has as they were given.
fn samples(held: &Held, section: &str, sido: &str) -> Vec<Sample> {
    let fact = held.list.facts().get(section);
    let rows = fact.and_then(|fact| fact.samples.get(sido));
    rows.cloned().unwrap_or_default()
}

/// How many of `rows` are among those `given`, letter for letter.
fn among(rows: &[Sample], given: &[Row]) -> usize {
    let given: BTreeSet<_> = given.iter().collect();
    let row = |row: &Sample| (row.key.clone(), row.value.clone(), row.other_source);
    rows.iter()
        .filter(|kept| given.contains(&row(kept)))
        .count()
}

/// Whether an edition waits for a person who took something back.
fn taken_back(switched: &Switched) -> bool {
    matches!(switched, Switched::Waits(why) if why.starts_with("a person took back"))
}

/// Whether an edition came into service.
const fn came(switched: &Switched) -> bool {
    matches!(switched, Switched::Now(..))
}

/// What the code says of the sections `names`.
fn sections(names: &[&str]) -> BTreeMap<String, Section> {
    let section = |name: &&str| {
        let section = Section {
            sources: vec!["원천".to_owned()],
            other_sources: Vec::new(),
            every_parcel: *name == OWNERSHIP,
        };
        ((*name).to_owned(), section)
    };
    names.iter().map(section).collect()
}

/// So many days from now on.
fn later(days: i64) -> DateTime<Utc> {
    Utc::now() + TimeDelta::days(days)
}

impl Lane {
    fn new() -> anyhow::Result<Self> {
        Ok(Self {
            shelf: Arc::default(),
            files: TempDir::new()?,
        })
    }

    fn writer(&self, run: &str) -> Writer<Arc<Shelf>> {
        Writer::new(Arc::clone(&self.shelf), run)
    }

    /// The rows as a file of a run's.
    fn file(&self, rows: &RecordBatch) -> anyhow::Result<std::path::PathBuf> {
        let (file, path) = NamedTempFile::new_in(self.files.path())?.keep()?;
        let mut writer = ArrowWriter::try_new(file, rows.schema(), None)?;
        writer.write(rows)?;
        writer.close()?;
        Ok(path)
    }

    fn part(
        &self,
        section: &str,
        whole: bool,
        rows: &[Row],
        snapshot: i64,
    ) -> anyhow::Result<Part> {
        let columns: [(&str, ArrayRef); 3] = [
            (
                KEY,
                Arc::new(StringArray::from_iter_values(rows.iter().map(|row| &row.0))),
            ),
            (
                "value",
                Arc::new(StringArray::from_iter(
                    rows.iter().map(|row| row.1.as_ref()),
                )),
            ),
            (
                "other_source",
                Arc::new(BooleanArray::from_iter(rows.iter().map(|row| Some(row.2)))),
            ),
        ];
        Ok(Part {
            section: section.to_owned(),
            whole,
            rows: self.file(&RecordBatch::try_from_iter(columns)?)?,
            built: built(snapshot),
            least: 0,
        })
    }

    async fn held(&self) -> anyhow::Result<Held> {
        self.writer("look").held(EDITION, LAND).await
    }

    /// A clearing at `now`, when the lanes make `datasets`: its preview says the same, and moves nothing.
    async fn clear(&self, datasets: &[&str], now: DateTime<Utc>) -> anyhow::Result<Cleared> {
        let made = datasets
            .iter()
            .map(|dataset| (*dataset).to_owned())
            .collect();
        let (writer, there) = (
            self.writer("clearing"),
            self.shelf.objects.lock().await.clone(),
        );
        let told = writer.clear(&made, now, true).await;
        ensure!(
            there == *self.shelf.objects.lock().await,
            "the preview moved something"
        );
        let cleared = writer.clear(&made, now, false).await?;
        ensure!(told? == cleared, "the preview said otherwise");
        Ok(cleared)
    }

    /// One run of the lane, of documents with a place, energy and ownership.
    async fn run(&self, run: &str, sido: &str, parts: Vec<Part>) -> anyhow::Result<Written> {
        let writer = self.writer(run);
        let held = writer.held(EDITION, LAND).await?;
        let sections = sections(&[PLACE, ENERGY, OWNERSHIP]);
        writer.documents(&held, sido, &sections, parts).await
    }

    /// The documents of these lands from their first run on, in service.
    async fn first(&self, lands: &[String]) -> anyhow::Result<()> {
        for sido in [HERE, THERE] {
            let of_sido: Vec<String> = lands
                .iter()
                .filter(|land| land.starts_with(sido))
                .cloned()
                .collect();
            // Whichever comes first: a run gives them as they were done.
            let parts = [ENERGY, PLACE, OWNERSHIP]
                .map(|section| self.part(section, true, &say(&of_sido, "first"), 1))
                .into_iter()
                .collect::<anyhow::Result<_>>()?;
            self.run("first", sido, parts).await?;
        }
        let first = release(EDITION, 7);
        assert!(came(
            &self
                .writer("first")
                .switch(&first, no_parcels(), &Answers::default())
                .await?
        ));
        self.shelf.read_since().await;
        self.shelf.put_since().await;
        Ok(())
    }

    /// Every document in service, by its land.
    async fn documents(&self) -> anyhow::Result<BTreeMap<String, String>> {
        let reader = Files::new(Arc::clone(&self.shelf), &[LAND], 1 << 20);
        let edition = reader.pointer().await?.edition;
        let served = reader.open_edition(edition, &[]).await?;
        let rows = reader
            .rows(&served, LAND, vec![Keys::All], &[KEY, DOCUMENT])
            .await?;
        self.shelf.read_since().await;
        let mut documents = BTreeMap::new();
        for rows in &rows {
            for (land, document) in texts(rows, KEY)?.iter().zip(texts(rows, DOCUMENT)?) {
                let (land, document) = land.zip(document).context("no document")?;
                documents.insert(land.to_owned(), document.to_owned());
            }
        }
        Ok(documents)
    }

    /// What `section` says in the document of `land`.
    async fn says(&self, section: &str, land: &str) -> anyhow::Result<Option<String>> {
        let documents = self.documents().await?;
        let document = documents.get(land).context("no such document")?;
        let document: crate::shape::Document<'_> = serde_json::from_str(document)?;
        Ok(document
            .sections
            .get(section)
            .map(|text| text.get().to_owned()))
    }
}

/// Numbers that come the same whenever the tests run.
struct Dice(usize);

impl Dice {
    const fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
}

/// What the tables say after each change, and the round each section was last given in.
struct World {
    dice: Dice,
    lands: BTreeMap<&'static str, Vec<String>>,
    says: BTreeMap<&'static str, BTreeMap<String, (String, bool)>>,
    built: BTreeMap<(&'static str, &'static str), i64>,
}

impl World {
    /// What a section says of the lands of a 시도.
    fn rows(&self, sido: &str, section: &str) -> Vec<Row> {
        let says = self.says[section].iter();
        says.filter(|(land, _)| land.starts_with(sido))
            .map(|(land, (text, other))| (land.clone(), Some(text.clone()), *other))
            .collect()
    }

    /// Takes in what a section says of lands from now on.
    fn take(&mut self, sido: &'static str, section: &'static str, rows: &[Row], round: i64) {
        self.built.insert((sido, section), round);
        for (land, text, other) in rows {
            if let Some(text) = text {
                let says = self.says.entry(section).or_default();
                says.insert(land.clone(), (text.clone(), *other));
                continue;
            }
            for (name, says) in &mut self.says {
                // A land that is no more takes everything with it.
                if *name == section || section == PLACE {
                    says.remove(land);
                }
            }
        }
    }

    /// Something else that a section says of `count` lands of a 시도, whichever the dice name.
    fn change(
        &mut self,
        sido: &'static str,
        section: &'static str,
        count: usize,
        round: i64,
    ) -> Vec<Row> {
        let mut rows = BTreeMap::new();
        for _ in 0..count {
            let land = self.dice.roll(self.lands[sido].len());
            let land = self.lands[sido][land].clone();
            let stands = section == PLACE || self.says[PLACE].contains_key(&land);
            let text = format!(r#"{{"at":{round}}}"#);
            let text = (stands && self.dice.roll(8) > 0).then_some(text);
            let other = text.is_some() && self.dice.roll(2) == 0;
            rows.insert(land.clone(), (land, text, other));
        }
        let rows: Vec<Row> = rows.into_values().collect();
        self.take(sido, section, &rows, round);
        rows
    }

    /// What one run is to say: of each section nothing, what changed, or all.
    fn round(&mut self, lane: &Lane, sido: &'static str, round: i64) -> anyhow::Result<Vec<Part>> {
        let mut parts = Vec::new();
        for section in [PLACE, ENERGY, OWNERSHIP] {
            let how = self.dice.roll(4);
            if how == 0 {
                continue;
            }
            let count = [0, 1, 40][self.dice.roll(3)];
            let changed = self.change(sido, section, count, round);
            let whole = how == 1;
            let rows = if whole {
                self.rows(sido, section)
            } else {
                changed
            };
            parts.push(lane.part(section, whole, &rows, round)?);
        }
        Ok(parts)
    }

    /// Everything, as one run of `sido` would say it.
    fn all(&self, lane: &Lane, sido: &'static str) -> anyhow::Result<Vec<Part>> {
        let part = |section| {
            let rows = self.rows(sido, section);
            lane.part(section, true, &rows, self.built[&(sido, section)])
        };
        [PLACE, ENERGY, OWNERSHIP].into_iter().map(part).collect()
    }

    /// That each row a list keeps is what was last said of its land.
    fn holds(&self, held: &Held) {
        for (section, fact) in held.list.facts() {
            for (sido, rows) in &fact.samples {
                assert!(rows.len() <= 100, "{} rows of {section}", rows.len());
                for row in rows {
                    let says = self.says[section.as_str()].get(&row.key);
                    let says = says.map(|(text, other)| (text.as_str(), *other));
                    let kept = row.value.as_deref().map(|text| (text, row.other_source));
                    assert_eq!(kept, says, "{section} of {}", row.key);
                    assert!(row.key.starts_with(sido), "{} is not of {sido}", row.key);
                }
            }
        }
    }

    /// Every document, as it is to be read.
    fn documents(&self) -> BTreeMap<String, String> {
        let document = |land: &String| {
            let said: Vec<_> = self
                .says
                .iter()
                .filter_map(|(section, says)| Some((section, says.get(land)?)))
                .collect();
            let sections: Vec<_> = said
                .iter()
                .map(|(section, (text, _))| format!(r#""{section}":{text}"#))
                .collect();
            let others: Vec<_> = said
                .iter()
                .filter(|(_, (_, other))| *other)
                .map(|(section, _)| format!(r#""{section}""#))
                .collect();
            let others = if others.is_empty() {
                String::new()
            } else {
                format!(r#","other_source":[{}]"#, others.join(","))
            };
            let text = format!(r#"{{"sections":{{{}}}{others}}}"#, sections.join(","));
            (land.clone(), text)
        };
        self.says[PLACE].keys().map(document).collect()
    }
}

#[tokio::test]
async fn a_dataset_changed_many_times_is_the_one_built_at_once() -> anyhow::Result<()> {
    let large = lands(1, 4_200);
    let mut world = World {
        dice: Dice(88_172_645_463_325_252),
        lands: BTreeMap::from([
            (HERE, [large.clone(), lands(2, 40)].concat()),
            (THERE, lands_there(1, 60)),
        ]),
        says: BTreeMap::new(),
        built: BTreeMap::new(),
    };
    let lane = Lane::new()?;
    for (sido, lands) in world.lands.clone() {
        world.take(sido, PLACE, &say(&lands, "first"), 1);
        for section in [ENERGY, OWNERSHIP] {
            world.take(sido, section, &say(&lands[..50], "first"), 1);
        }
        lane.run("r", sido, world.all(&lane, sido)?).await?;
    }
    lane.writer("r")
        .switch(&release(EDITION, 7), no_parcels(), &Answers::default())
        .await?;

    // 4,096 lands of a town are one file and one more are two: these make the town pass that, back and forth.
    let come_and_go: Vec<String> = large.iter().step_by(21).cloned().collect();
    let mut files_of_large = BTreeSet::new();
    for round in 2..40 {
        let (sido, parts) = if round % 6 == 0 {
            let rows = if world.says[PLACE].contains_key(&come_and_go[0]) {
                say_nothing(&come_and_go)
            } else {
                say(&come_and_go, "back")
            };
            world.take(HERE, PLACE, &rows, round);
            (HERE, vec![lane.part(PLACE, false, &rows, round)?])
        } else {
            let sido = if round % 5 == 0 { THERE } else { HERE };
            (sido, world.round(&lane, sido, round)?)
        };
        lane.run("r", sido, parts).await?;
        lane.clear(&[LAND], later(1)).await?;

        let held = lane.held().await?;
        let files = held.list.files().iter();
        let of_large = files.filter(|line| line.first_key.starts_with(&large[0][..10]));
        files_of_large.insert(of_large.count());
        assert!(
            lane.documents().await? == world.documents(),
            "round {round}"
        );
        world.holds(&held);
    }
    assert!(
        files_of_large.contains(&1) && files_of_large.len() > 1,
        "the large town was one file and was several: {files_of_large:?}"
    );

    let at_once = Lane::new()?;
    for sido in [HERE, THERE] {
        at_once.run("r", sido, world.all(&lane, sido)?).await?;
    }
    let (changed, at_once) = (lane.held().await?, at_once.held().await?);
    let built = |held: &Held| -> Vec<(String, Section, BTreeMap<String, Built>)> {
        let facts = held.list.facts().clone().into_iter();
        let built = facts.map(|(name, fact)| (name, fact.section, fact.built));
        built.collect()
    };
    assert_eq!(built(&changed), built(&at_once));
    assert_eq!(changed.list.files(), at_once.list.files());
    Ok(())
}

/// Which rows these are is another matter at each run: those it gives, and of the others those of before.
#[tokio::test]
async fn a_list_keeps_a_hundred_rows_as_they_were_given() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let lands = lands(1, 300);
    lane.first(&lands).await?;
    let keys = |rows: &[Sample]| -> BTreeSet<String> {
        let keys = rows.iter().map(|row| row.key.clone());
        keys.collect()
    };
    let held = lane.held().await?;
    let first = samples(&held, ENERGY, HERE);
    assert_eq!(
        (first.len(), among(&first, &say(&lands, "first"))),
        (100, 100)
    );
    for section in [PLACE, OWNERSHIP] {
        let others = keys(&samples(&held, section, HERE));
        assert_eq!(others, keys(&first), "one run's rows are of the same lands");
    }

    // The few that changed are all kept, and of the others as many as there is room for.
    let few = [say(&lands[..9], "few"), say_nothing(&lands[9..10])].concat();
    let part = lane.part(ENERGY, false, &few, 2)?;
    lane.run("second", HERE, vec![part]).await?;
    let second = samples(&lane.held().await?, ENERGY, HERE);
    let rest = say(&lands[10..], "first");
    assert_eq!(
        (second.len(), among(&second, &few), among(&second, &rest)),
        (100, 10, 90)
    );

    // Many that changed have half of the room.
    let many = say(&lands[10..90], "many");
    let part = lane.part(ENERGY, false, &many, 3)?;
    lane.run("third", HERE, vec![part]).await?;
    let third = samples(&lane.held().await?, ENERGY, HERE);
    let rest = [few, say(&lands[90..], "first")].concat();
    assert_eq!(
        (third.len(), among(&third, &many), among(&third, &rest)),
        (100, 50, 50)
    );

    let again = say(&lands, "again");
    let part = lane.part(ENERGY, true, &again, 4)?;
    lane.run("fourth", HERE, vec![part]).await?;
    let fourth = samples(&lane.held().await?, ENERGY, HERE);
    assert_eq!((fourth.len(), among(&fourth, &again)), (100, 100));
    assert_ne!(keys(&fourth), keys(&first), "each run draws anew");
    Ok(())
}

/// The nation has as many rows in all as one 시도 alone, but for those of the one read last.
#[tokio::test]
async fn each_part_of_the_nation_keeps_its_share_of_the_rows() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let (here, there) = (lands(1, 300), lands_there(1, 300));
    lane.first(&[here.clone(), there.clone()].concat()).await?;
    let held = lane.held().await?;
    let count = |held: &Held| [HERE, THERE].map(|sido| samples(held, ENERGY, sido).len());
    assert_eq!(count(&held), [50, 100]);

    let changed = say(&here[..80], "changed");
    let part = lane.part(ENERGY, false, &changed, 2)?;
    lane.run("second", HERE, vec![part]).await?;
    let held = lane.held().await?;
    // Fifty were left of the hundred, and those that changed are among them no more.
    let rows = samples(&held, ENERGY, HERE);
    assert_eq!(count(&held)[1], 50);
    assert!(
        rows.len() > 80 && among(&rows, &changed) >= 50,
        "{}",
        rows.len()
    );

    let part = lane.part(ENERGY, true, &say(&there, "changed"), 2)?;
    lane.run("third", THERE, vec![part]).await?;
    let held = lane.held().await?;
    assert_eq!(count(&held), [50, 100]);
    let rows = samples(&held, ENERGY, HERE);
    assert_eq!(
        among(&rows, &changed),
        25,
        "of its share too half has changed"
    );
    Ok(())
}

#[tokio::test]
async fn a_part_of_the_nation_without_rows_takes_none_of_the_room() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let here = lands(1, 300);
    let both = [here.clone(), lands_there(1, 300)].concat();
    lane.first(&both).await?;
    let none = [PLACE, ENERGY].map(|section| lane.part(section, true, &[], 1));
    let none = none.into_iter().collect::<anyhow::Result<_>>()?;
    lane.run("empty", "97", none).await?;

    let again = lane.part(ENERGY, true, &say(&here, "again"), 2)?;
    lane.run("again", HERE, vec![again]).await?;
    let held = lane.held().await?;
    let count = [HERE, THERE, "97"].map(|sido| samples(&held, ENERGY, sido).len());
    assert_eq!(count, [100, 50, 0]);
    Ok(())
}

#[tokio::test]
async fn no_row_is_kept_of_a_land_that_is_no_more() -> anyhow::Result<()> {
    for whole in [false, true] {
        let lane = Lane::new()?;
        let lands = lands(1, 100);
        lane.first(&lands).await?;
        let (gone, left) = lands.split_at(20);
        let rows = if whole {
            say(left, "first")
        } else {
            say_nothing(gone)
        };
        let places = lane.part(PLACE, whole, &rows, 2)?;
        lane.run("second", HERE, vec![places]).await?;

        let held = lane.held().await?;
        for section in [ENERGY, OWNERSHIP] {
            let kept = samples(&held, section, HERE);
            assert_eq!((kept.len(), among(&kept, &say(left, "first"))), (80, 80));
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_section_that_failed_keeps_its_text_and_its_day_while_the_others_go_out(
) -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let lands = lands(1, 20);
    lane.first(&lands).await?;
    let before = lane.says(OWNERSHIP, &lands[3]).await?;

    let energy = lane.part(ENERGY, true, &say(&lands, "new"), 2)?;
    let written = lane.run("second", HERE, vec![energy]).await?;

    let says = lane.says(ENERGY, &lands[3]).await?.context("energy")?;
    assert!(says.contains("new"), "{says}");
    assert_eq!(lane.says(OWNERSHIP, &lands[3]).await?, before);
    let held = lane.held().await?;
    let of = |section| held.built(section, HERE).cloned().unwrap_or_default();
    let places = |built| Built {
        places: 20,
        ..built
    };
    assert_eq!(of(ENERGY), places(built(2)));
    assert_eq!(of(OWNERSHIP), places(built(1)));
    assert_eq!(held.built(ENERGY, "97"), None, "a 시도 that was never read");
    assert_eq!(
        written.places,
        [PLACE, ENERGY, OWNERSHIP]
            .map(|section| (section.to_owned(), 20))
            .into()
    );
    Ok(())
}

#[tokio::test]
async fn the_same_rows_again_change_nothing_but_the_day_they_were_read() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let lands = lands(1, 20);
    lane.first(&lands).await?;
    let pointer = lane.shelf.pointer().await?;

    let same = lane.part(ENERGY, true, &say(&lands, "first"), 1)?;
    let written = lane.run("second", HERE, vec![same]).await?;
    assert_eq!((written.files, written.bytes), (0, 0));
    assert!(lane.shelf.put_since().await.is_empty());
    assert_eq!(lane.shelf.pointer().await?, pointer);

    let later = lane.part(ENERGY, false, &[], 2)?;
    lane.run("third", HERE, vec![later]).await?;
    let held = lane.held().await?;
    let name = held.name.clone().context("the list has a name")?;
    assert_eq!(
        lane.shelf.put_since().await,
        [list_key(LAND, &name), EDITION_KEY.to_owned()]
    );
    let energy = held.built(ENERGY, HERE).context("energy is built")?;
    assert_eq!(
        (energy.as_of["원천"].as_str(), energy.places),
        ("2026-02", 20)
    );
    Ok(())
}

/// What no row shows: that a section was read and no land has it, and where the code says that it is from.
#[tokio::test]
async fn what_a_list_says_of_its_sections_is_told_without_a_new_row() -> anyhow::Result<()> {
    const LAST: &str = "units";
    let lane = Lane::new()?;
    let places = lane.part(PLACE, true, &say(&lands(1, 20), "first"), 1)?;
    lane.run("first", HERE, vec![places]).await?;

    let mut sections = sections(&[PLACE, LAST]);
    let held = lane.held().await?;
    let none = lane.part(LAST, true, &[], 1)?;
    let writer = lane.writer("second");
    let written = writer.documents(&held, HERE, &sections, vec![none]).await?;
    assert_eq!(written.files, 0);
    let held = lane.held().await?;
    assert_eq!(held.built(LAST, HERE), Some(&built(1)));

    let last = sections.get_mut(LAST).context("no section")?;
    last.other_sources.push("대장".to_owned());
    let none = lane.part(LAST, false, &[], 1)?;
    let writer = lane.writer("third");
    let written = writer.documents(&held, HERE, &sections, vec![none]).await?;
    assert_eq!(written.files, 0);
    let held = lane.held().await?;
    assert_eq!(held.list.facts()[LAST].section, sections[LAST]);
    Ok(())
}

#[tokio::test]
async fn a_change_reads_and_puts_the_files_of_its_own_town_alone() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let (near, far) = (lands(1, 5_000), lands(2, 20));
    lane.first(&[near.clone(), far.clone(), lands_there(1, 5)].concat())
        .await?;
    let before = lane.held().await?;
    lane.shelf.read_since().await;

    let change = say(&near[77..78], "new");
    let change = lane.part(ENERGY, false, &change, 2)?;
    let written = lane.run("second", HERE, vec![change]).await?;

    let parted = |held: &Held| -> (Vec<String>, Vec<String>) {
        let files = held.list.files().iter();
        let (town, others): (Vec<_>, Vec<_>) =
            files.partition(|line| line.first_key.starts_with(&near[0][..10]));
        let keys = |lines: Vec<&FileLine>| {
            let keys = lines.iter().map(|line| file_key(LAND, &line.name));
            keys.collect()
        };
        (keys(town), keys(others))
    };
    let (files_before, others_before) = parted(&before);
    assert!(files_before.len() > 1, "a large town is several files");
    let read: BTreeSet<String> = lane.shelf.read_since().await.into_iter().collect();
    let list = |held: &Held| held.name.as_ref().map(|name| list_key(LAND, name));
    let expected = files_before.iter().cloned();
    let expected = expected
        .chain([EDITION_KEY.to_owned()])
        .chain(list(&before));
    assert_eq!(read, expected.collect());

    let after = lane.held().await?;
    let (files_after, others_after) = parted(&after);
    assert_eq!((others_after.len(), others_after), (2, others_before));
    let new: Vec<String> = files_after
        .into_iter()
        .filter(|file| !files_before.contains(file))
        .collect();
    assert_eq!((new.len(), written.files), (1, 1));
    let put = [new, list(&after).into_iter().collect()].concat();
    let put = [put, vec![EDITION_KEY.to_owned()]].concat();
    assert_eq!(lane.shelf.put_since().await, put);
    Ok(())
}

#[tokio::test]
async fn documents_given_whole_are_not_read_first() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let lands = lands(1, 20);
    lane.first(&lands).await?;

    let all = [PLACE, ENERGY, OWNERSHIP]
        .map(|section| lane.part(section, true, &say(&lands, "again"), 2))
        .into_iter()
        .collect::<anyhow::Result<_>>()?;
    lane.run("second", HERE, all).await?;

    let read = lane.shelf.read_since().await;
    assert!(!read.iter().any(|key| key.contains("/files/")), "{read:?}");
    Ok(())
}

#[tokio::test]
async fn a_section_too_few_places_would_have_is_not_put() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let lands = lands(1, 20);
    lane.first(&lands).await?;
    let before = lane.documents().await?;

    // Half a source, whether it is given whole or as what changed.
    for (whole, rows) in [
        (true, say(&lands[..9], "half")),
        (false, say_nothing(&lands[9..])),
    ] {
        let mut part = lane.part(ENERGY, whole, &rows, 2)?;
        part.least = 10;
        let refused = lane.run("half", HERE, vec![part]).await;
        let why = refused.err().context("half of it was put")?.to_string();
        assert!(why.contains("energy of 99 would be left to 9"), "{why}");
        assert!(why.contains("10 are the fewest"), "{why}");
        assert_eq!(lane.documents().await?, before);
    }
    let mut part = lane.part(ENERGY, true, &say(&lands[..9], "half"), 2)?;
    part.least = 9;
    lane.run("fewer", HERE, vec![part]).await?;
    assert_eq!(lane.says(ENERGY, &lands[9]).await?, None);
    Ok(())
}

#[tokio::test]
async fn runs_of_two_provinces_or_of_two_sections_at_once_both_go_out() -> anyhow::Result<()> {
    for (sido, section) in [(THERE, ENERGY), (HERE, OWNERSHIP)] {
        let lane = Arc::new(Lane::new()?);
        let (here, there) = (lands(1, 20), lands_there(1, 20));
        lane.first(&[here.clone(), there.clone()].concat()).await?;

        let lands = if sido == HERE { &here } else { &there };
        let other = lane.part(section, true, &say(lands, "other"), 3)?;
        let rival = Arc::clone(&lane);
        *lane.shelf.rival.lock().await = Some(Box::pin(async move {
            rival.run("other", sido, vec![other]).await?;
            Ok(())
        }));
        let mine = lane.part(ENERGY, true, &say(&here, "mine"), 2)?;
        lane.run("mine", HERE, vec![mine]).await?;

        let says = lane.says(ENERGY, &here[3]).await?.context("energy")?;
        assert!(says.contains("mine"), "{says}");
        let says = lane.says(section, &lands[3]).await?.context("the other")?;
        assert!(says.contains("other"), "{says}");
        let held = lane.held().await?;
        assert_eq!(held.built(ENERGY, HERE).map(|built| built.places), Some(20));
        assert_eq!(
            held.built(section, sido)
                .map(|built| &built.as_of["원천"][..]),
            Some("2026-03")
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_run_whose_section_another_wrote_meanwhile_changes_nothing() -> anyhow::Result<()> {
    let lane = Arc::new(Lane::new()?);
    let lands = lands(1, 20);
    lane.first(&lands).await?;

    let other = lane.part(ENERGY, true, &say(&lands, "other"), 3)?;
    let rival = Arc::clone(&lane);
    *lane.shelf.rival.lock().await = Some(Box::pin(async move {
        rival.run("other", HERE, vec![other]).await?;
        Ok(())
    }));
    let mine = lane.part(ENERGY, false, &say(&lands[..1], "mine"), 2)?;
    assert!(lane.run("mine", HERE, vec![mine]).await.is_err());

    let says = lane.says(ENERGY, &lands[0]).await?.context("energy")?;
    assert!(says.contains("other"), "{says}");
    Ok(())
}

#[tokio::test]
async fn a_move_of_the_pointer_whose_answer_was_lost_is_made_once() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let lands = lands(1, 20);
    lane.first(&lands).await?;

    lane.shelf.answer_lost.store(true, Ordering::Relaxed);
    let new = lane.part(ENERGY, true, &say(&lands, "new"), 2)?;
    lane.run("second", HERE, vec![new]).await?;

    let moves = lane.shelf.put_since().await;
    let moves = moves.iter().filter(|key| *key == EDITION_KEY).count();
    assert_eq!(moves, 1);
    assert_eq!(lane.shelf.pointer().await?.former.len(), 1);
    Ok(())
}

#[tokio::test]
async fn rows_that_cannot_be_right_change_nothing() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let (lands, unknown) = (lands(1, 20), lands(3, 1));
    lane.first(&[lands.clone(), lands_there(1, 5)].concat())
        .await?;
    let pointer = lane.shelf.pointer().await?;

    let new = say(&lands, "new");
    let turned = [new[1].clone(), new[0].clone()];
    let twice = [new[0].clone(), new[0].clone()];
    let elsewhere = say(&lands_there(2, 1), "new");
    let broken = [(lands[0].clone(), Some("{".to_owned()), false)];
    let refused = [
        ("out of order", ENERGY, &turned[..]),
        ("a land twice", ENERGY, &twice[..]),
        ("a land of another 시도", PLACE, &elsewhere[..]),
        (
            "a land that has no place",
            ENERGY,
            &say(&unknown, "new")[..],
        ),
        ("no JSON", ENERGY, &broken[..]),
        ("a section the code does not name", "colour", &new[..]),
    ]
    .map(|(why, section, rows)| (why, lane.part(section, true, rows, 2)));
    for (why, part) in refused {
        assert!(
            lane.run("second", HERE, vec![part?]).await.is_err(),
            "{why}"
        );
        assert_eq!(lane.shelf.pointer().await?, pointer, "{why}");
    }

    let part = || lane.part(ENERGY, true, &new, 2);
    let twice = lane.run("second", HERE, vec![part()?, part()?]).await;
    assert!(twice.is_err(), "a section in two parts");
    let never_whole = lane.part(ENERGY, false, &[], 2)?;
    let never_whole = lane.run("second", "97", vec![never_whole]).await;
    assert!(
        never_whole.is_err(),
        "changes of what was never given whole"
    );

    // Of plain rows a key may have several, so that their order is wrong is all that tells.
    let torn = numbers(
        &lane,
        &[&lands[..10], &unknown[..], &lands[10..]].concat(),
        2,
    )?;
    let writer = lane.writer("second");
    let held = writer.held(EDITION, NUMBER).await?;
    let cut = Cut {
        group: 10,
        rows_a_block: 256,
    };
    let source = Section::default();
    let torn = writer.rows(&held, HERE, cut, &source, torn).await;
    assert!(torn.is_err(), "a town in two places");
    assert_eq!(lane.shelf.pointer().await?, pointer);
    Ok(())
}

#[tokio::test]
async fn a_run_is_called_by_letters_and_digits_alone() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    for name in ["", "0a-1", "0a/0b", "하나"] {
        let held = lane.writer(name).held(EDITION, LAND).await;
        assert!(held.is_err(), "{name}");
    }
    assert!(lane.writer("0a1B").held(EDITION, LAND).await.is_ok());
    Ok(())
}

#[tokio::test]
async fn a_pointer_of_another_shape_is_left_alone() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    lane.first(&lands(1, 5)).await?;
    let mut pointer = lane.shelf.pointer().await?;
    pointer.edition.schema_version += 1;
    let text = serde_json::to_vec(&pointer)?;
    lane.shelf.put(EDITION_KEY.to_owned(), text).await;

    assert!(lane.held().await.is_err());
    assert!(lane
        .writer("second")
        .switch(&release("202701-8", 8), no_parcels(), &Answers::default())
        .await
        .is_err());
    assert_eq!(lane.shelf.pointer().await?, pointer);
    Ok(())
}

#[tokio::test]
async fn a_land_without_a_place_or_a_section_has_no_document() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let lands = lands(1, 20);
    lane.first(&lands).await?;

    let gone = lane.part(PLACE, false, &say_nothing(&lands[..2]), 2)?;
    let written = lane.run("second", HERE, vec![gone]).await?;
    let left: Vec<String> = lane.documents().await?.into_keys().collect();
    assert_eq!(left, lands[2..]);
    assert_eq!(written.places[ENERGY], 18, "what it said of them went too");

    // Where the code names no place, a document is what any section says.
    let writer = lane.writer("third");
    let held = writer.held(EDITION, "daily").await?;
    let energy = sections(&[ENERGY]);
    let first = lane.part(ENERGY, true, &say(&lands[..2], "first"), 1)?;
    writer.documents(&held, HERE, &energy, vec![first]).await?;
    let held = writer.held(EDITION, "daily").await?;
    let gone = lane.part(ENERGY, false, &say_nothing(&lands[..2]), 2)?;
    writer.documents(&held, HERE, &energy, vec![gone]).await?;
    let held = writer.held(EDITION, "daily").await?;
    assert!(held.list.files().is_empty());
    assert_eq!(held.built(ENERGY, HERE).map(|built| built.places), Some(0));
    Ok(())
}

/// A land may have a document of each of its buildings: what is said of the land itself is said of them all.
#[tokio::test]
async fn a_row_speaks_for_every_document_under_its_key() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let of = |land: &String| ["", "11", "111", "12"].map(|building| format!("{land}{building}"));
    let buildings: Vec<String> = lands(1, 3).iter().flat_map(of).collect();
    lane.first(&buildings).await?;

    // Of the second land's four, one alone is told of again.
    let left = &buildings[6..7];
    let rows = [say_nothing(&buildings[4..5]), say(left, "second")].concat();
    let changed = lane.part(ENERGY, false, &rows, 2)?;
    lane.run("second", HERE, vec![changed]).await?;

    let at_once = Lane::new()?;
    let rest = say(&buildings, "first");
    let energy = [&rest[..4], &say(left, "second"), &rest[8..]].concat();
    let parts = vec![
        at_once.part(PLACE, true, &rest, 1)?,
        at_once.part(ENERGY, true, &energy, 2)?,
        at_once.part(OWNERSHIP, true, &rest, 1)?,
    ];
    at_once.run("first", HERE, parts).await?;
    at_once
        .writer("first")
        .switch(&release(EDITION, 7), no_parcels(), &Answers::default())
        .await?;
    assert_eq!(lane.documents().await?, at_once.documents().await?);

    // What was said of the second land's four before is no more so.
    let kept = samples(&lane.held().await?, ENERGY, HERE);
    let others = [&rest[..4], &rest[8..]].concat();
    assert_eq!(
        (kept.len(), among(&kept, &rows), among(&kept, &others)),
        (10, 2, 8)
    );
    Ok(())
}

#[tokio::test]
async fn a_section_the_code_names_no_more_leaves_every_document() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let (here, there) = (lands(1, 20), lands_there(1, 5));
    lane.first(&[here.clone(), there.clone()].concat()).await?;

    let writer = lane.writer("second");
    let held = writer.held(EDITION, LAND).await?;
    let left = sections(&[PLACE, OWNERSHIP]);
    let written = writer.documents(&held, HERE, &left, Vec::new()).await?;

    assert_eq!(lane.says(ENERGY, &here[3]).await?, None);
    assert!(lane.says(OWNERSHIP, &here[3]).await?.is_some());
    assert!(
        lane.says(ENERGY, &there[3]).await?.is_some(),
        "until its own run"
    );
    let held = lane.held().await?;
    assert_eq!(held.built(ENERGY, HERE), None);
    assert!(held.built(ENERGY, THERE).is_some());
    assert!(!written.places.contains_key(ENERGY));

    writer.documents(&held, THERE, &left, Vec::new()).await?;
    let held = lane.held().await?;
    let facts: Vec<&str> = held.list.facts().keys().map(String::as_str).collect();
    assert_eq!(facts, [OWNERSHIP, PLACE]);
    Ok(())
}

#[tokio::test]
async fn a_file_that_comes_back_is_named_by_the_run_that_put_it_again() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let lands = lands(1, 20);
    lane.first(&lands).await?;
    let first = lane.held().await?.list.files()[0].name.clone();

    for (run, says) in [("second", "new"), ("third", "first")] {
        let energy = lane.part(ENERGY, true, &say(&lands, says), 1)?;
        lane.run(run, HERE, vec![energy]).await?;
    }

    let again = lane.held().await?.list.files()[0].name.clone();
    assert_eq!(again.sha256, first.sha256, "it is the same file");
    assert_eq!((first.run.as_str(), again.run.as_str()), ("first", "third"));
    Ok(())
}

#[tokio::test]
async fn another_edition_is_read_only_once_it_is_there_whole() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let (here, there) = (lands(1, 20), lands_there(1, 5));
    lane.first(&[here.clone(), there.clone()].concat()).await?;
    let before = lane.documents().await?;

    // The next registry: what it changed is given on top of what is in service.
    let writer = lane.writer("second");
    let next = "202701-8";
    let of_next = release(next, 8);
    let early = writer
        .switch(&of_next, no_parcels(), &Answers::default())
        .await?;
    let none = format!("nothing of edition {next} is there");
    assert_eq!(early, Switched::Waits(none));
    let named = sections(&[PLACE, ENERGY, OWNERSHIP]);
    for (sido, lands) in [(HERE, &here), (THERE, &there)] {
        if sido == THERE {
            let early = writer
                .switch(&of_next, no_parcels(), &Answers::default())
                .await?;
            let Switched::Waits(why) = early else {
                bail!("half of it is there: {early:?}");
            };
            assert!(why.contains("land/place/98"), "{why}");
            assert!(!why.contains("/99"), "{why}");
        }
        let held = writer.held(next, LAND).await?;
        let parts = [PLACE, ENERGY, OWNERSHIP].map(|section| {
            let mut part = lane.part(section, false, &say(&lands[..1], "next"), 2)?;
            part.built.tables.insert(REGISTRY.to_owned(), 8);
            Ok(part)
        });
        let parts = parts.into_iter().collect::<anyhow::Result<_>>()?;
        writer.documents(&held, sido, &named, parts).await?;
        assert_eq!(lane.documents().await?, before, "nobody reads it yet");
    }
    let overdue = lane.writer("overdue");
    let running = overdue.held(EDITION, "daily").await?;

    let more = Release {
        datasets: &[LAND, "region"],
        ..of_next
    };
    let without = writer
        .switch(&more, no_parcels(), &Answers::default())
        .await?;
    let none = "not there of this release: region";
    assert_eq!(without, Switched::Waits(none.to_owned()));
    assert!(came(
        &writer
            .switch(&of_next, no_parcels(), &Answers::default())
            .await?
    ));
    let after = lane.documents().await?;
    let changed: Vec<&String> = after
        .iter()
        .filter(|(land, document)| before.get(*land) != Some(document))
        .map(|(land, _)| land)
        .collect();
    assert_eq!(changed, [&there[0], &here[0]]);
    let again = writer
        .switch(&of_next, no_parcels(), &Answers::default())
        .await?;
    assert_eq!(again, Switched::Already(Asked::default()));

    // A person goes back from it, and later lets it come again.
    assert_eq!(writer.in_service().await?, next);
    let back = |pointer: Pointer| pointer.back_to_edition(EDITION, Utc::now());
    assert!(writer.turn(back).await?);
    assert_eq!(lane.documents().await?, before);
    assert!(!writer.turn(back).await?, "it is there");
    let held = writer
        .switch(&of_next, no_parcels(), &Answers::default())
        .await?;
    assert!(taken_back(&held), "{held:?}");
    assert!(writer.turn(|pointer| Ok(pointer.let_go())).await?);
    assert!(came(
        &writer
            .switch(&of_next, no_parcels(), &Answers::default())
            .await?
    ));
    assert_eq!(lane.documents().await?, after);

    // A run of the edition before that is still at work, on what the next one took over as it was.
    let pointer = lane.shelf.pointer().await?;
    let energy = lane.part(ENERGY, true, &say(&here, "overdue"), 3)?;
    let daily = sections(&[ENERGY]);
    let written = overdue.documents(&running, HERE, &daily, vec![energy]);
    assert!(written.await.is_err());
    assert_eq!(lane.shelf.pointer().await?, pointer);
    Ok(())
}

#[tokio::test]
async fn what_a_person_took_back_stays_until_it_is_let_go() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let here = lands(1, 20);
    assert_eq!(lane.writer("look").in_service().await?, "");
    lane.first(&here).await?;
    assert_eq!(lane.writer("look").in_service().await?, EDITION);
    let before = lane.documents().await?;
    let list = lane.shelf.pointer().await?.edition.datasets[LAND]
        .list
        .clone();
    let energy = |text: &str| lane.part(ENERGY, false, &say(&here[..1], text), 2);
    lane.run("bad", HERE, vec![energy("bad")?]).await?;

    // Another run gets in between.
    let shelf = Arc::clone(&lane.shelf);
    let rows = lane.part(ENERGY, true, &say(&here, "daily"), 2)?;
    *lane.shelf.rival.lock().await = Some(Box::pin(async move {
        let writer = Writer::new(shelf, "rival");
        let held = writer.held(EDITION, "daily").await?;
        let daily = sections(&[ENERGY]);
        writer.documents(&held, HERE, &daily, vec![rows]).await?;
        Ok(())
    }));
    let person = lane.writer("person");
    let back = |pointer: Pointer| pointer.back_to_list(LAND, &list, Utc::now());
    assert!(person.turn(back).await?);
    assert_eq!(lane.documents().await?, before);
    let pointer = lane.shelf.pointer().await?;
    assert!(pointer.edition.datasets.contains_key("daily"));

    let refused = lane.run("again", HERE, vec![energy("again")?]).await;
    let why = refused.err().context("a run moves it")?.to_string();
    assert!(why.contains(LAND), "{why}");
    assert_eq!(lane.shelf.pointer().await?, pointer);

    // What is built for the next edition nobody reads, but it does not come into service either.
    let next = "202701-8";
    let held = person.held(next, LAND).await?;
    let named = sections(&[PLACE, ENERGY, OWNERSHIP]);
    let parts = vec![energy("next")?];
    person.documents(&held, HERE, &named, parts).await?;
    let held = person
        .switch(&release(next, 7), no_parcels(), &Answers::default())
        .await?;
    assert!(taken_back(&held), "{held:?}");
    assert_eq!(lane.documents().await?, before);

    assert!(person.turn(|pointer| Ok(pointer.let_go())).await?);
    assert!(came(
        &person
            .switch(&release(next, 7), no_parcels(), &Answers::default())
            .await?
    ));
    assert_ne!(lane.documents().await?, before);
    Ok(())
}

/// A file of numbers and their lands, as plain rows have them.
fn numbers(lane: &Lane, keys: &[String], snapshot: i64) -> anyhow::Result<Part> {
    let columns: [(&str, ArrayRef); 2] = [
        (KEY, Arc::new(StringArray::from_iter_values(keys))),
        (
            "at",
            Arc::new(Int64Array::from_iter_values(keys.iter().map(|_| snapshot))),
        ),
    ];
    Ok(Part {
        section: "numbers".to_owned(),
        whole: true,
        rows: lane.file(&RecordBatch::try_from_iter(columns)?)?,
        built: built(snapshot),
        least: 0,
    })
}

#[tokio::test]
async fn plain_rows_take_the_place_of_all_under_the_same_start() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let writer = lane.writer("first");
    let cut = Cut {
        group: 10,
        rows_a_block: 256,
    };
    let source = Section::default();
    let (one, two, there) = (lands(1, 5_000), lands(2, 20), lands_there(1, 20));
    let twice = [two.clone(), two[19..].to_vec()].concat();
    for (under, keys) in [
        (HERE, [one.clone(), twice].concat()),
        (THERE, there.clone()),
    ] {
        let held = writer.held(EDITION, NUMBER).await?;
        let rows = numbers(&lane, &keys, 1)?;
        writer.rows(&held, under, cut, &source, rows).await?;
    }
    let held = writer.held(EDITION, NUMBER).await?;
    assert_eq!(
        held.built("numbers", HERE).map(|built| built.places),
        Some(5_021)
    );
    let files = held.list.files().to_vec();
    let starts: BTreeSet<&str> = files.iter().map(|line| &line.first_key[..10]).collect();
    assert!(files.len() > 3, "a large town is several files");
    assert_eq!(
        starts,
        [&there[0][..10], &one[0][..10], &two[0][..10]].into()
    );

    lane.shelf.put_since().await;
    let rows = numbers(&lane, &one, 1)?;
    let second = lane.writer("second");
    let written = second.rows(&held, HERE, cut, &source, rows).await?;
    assert_eq!(written.files, 0, "the large town is as it was");
    let held = writer.held(EDITION, NUMBER).await?;
    assert_eq!(held.list.files(), &files[..files.len() - 1]);

    let part = numbers(&lane, &one, 1)?;
    let part = Part {
        whole: false,
        ..part
    };
    let changes = second.rows(&held, HERE, cut, &source, part).await;
    assert!(changes.is_err(), "plain rows are given whole");
    Ok(())
}

/// Whatever a dataset's columns are, the rows it keeps have all of them.
#[tokio::test]
async fn plain_rows_are_kept_with_all_that_they_say() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let writer = lane.writer("first");
    let cut = Cut {
        group: 2,
        rows_a_block: 256,
    };
    let source = Section::default();
    let part = |rows: RecordBatch| -> anyhow::Result<Part> {
        Ok(Part {
            section: "cities".to_owned(),
            whole: true,
            rows: lane.file(&rows)?,
            built: built(1),
            least: 0,
        })
    };
    let columns = |last: ArrayRef| -> anyhow::Result<RecordBatch> {
        let columns: [(&str, ArrayRef); 6] = [
            ("name", Arc::new(StringArray::from(vec![Some("가"), None]))),
            ("count", Arc::new(Int64Array::from(vec![3, 4]))),
            ("lat", Arc::new(Float64Array::from(vec![36.123_4, 36.0]))),
            ("sold", Arc::new(BooleanArray::from(vec![true, false]))),
            (KEY, Arc::new(StringArray::from(vec!["9901", "9902"]))),
            ("last", last),
        ];
        Ok(RecordBatch::try_from_iter(columns)?)
    };

    let held = writer.held(EDITION, NUMBER).await?;
    let rows = part(columns(Arc::new(StringArray::from(vec!["a", "b"])))?)?;
    writer.rows(&held, "", cut, &source, rows).await?;
    let held = writer.held(EDITION, NUMBER).await?;
    let mut kept = samples(&held, "cities", "00");
    kept.sort_unstable();
    let said = |row: &Sample| (row.key.clone(), row.value.clone().unwrap_or_default());
    assert_eq!(
        kept.iter().map(said).collect::<Vec<_>>(),
        [
            (
                "9901".to_owned(),
                r#"{"count":3,"last":"a","lat":36.1234,"name":"가","sold":true}"#.to_owned()
            ),
            (
                "9902".to_owned(),
                r#"{"count":4,"last":"b","lat":36.0,"name":null,"sold":false}"#.to_owned()
            ),
        ]
    );

    let rows = part(columns(Arc::new(Date32Array::from(vec![1, 2])))?)?;
    let refused = writer.rows(&held, "", cut, &source, rows).await;
    let refused = refused.err().context("a day is no type of a document")?;
    assert!(format!("{refused:#}").contains("last"), "{refused:#}");
    Ok(())
}

#[tokio::test]
async fn rows_that_are_no_places_are_the_whole_nations() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let writer = lane.writer("first");
    let ids: Vec<String> = lands(1, 9_000)
        .iter()
        .map(|land| land[11..].to_owned())
        .collect();
    let cut = Cut {
        group: 1,
        rows_a_block: 256,
    };
    let held = writer.held(EDITION, "id").await?;
    let rows = numbers(&lane, &ids, 1)?;
    writer
        .rows(&held, "", cut, &Section::default(), rows)
        .await?;

    let held = writer.held(EDITION, "id").await?;
    let starts: BTreeSet<&str> = held
        .list
        .files()
        .iter()
        .map(|line| &line.first_key[..1])
        .collect();
    assert_eq!((held.list.files().len(), starts.len()), (16, 16));
    assert!(held.built("numbers", "00").is_some());
    Ok(())
}

const MAP: &str = "map";

/// Whole files of the map: a folder of a run's with a file of each key.
fn cells(lane: &Lane, whole: bool, files: &[(&str, &str)], snapshot: i64) -> anyhow::Result<Part> {
    let folder = TempDir::new_in(lane.files.path())?.keep();
    for (key, text) in files {
        std::fs::write(folder.join(key), text)?;
    }
    Ok(Part {
        section: MAP.to_owned(),
        whole,
        rows: folder,
        built: built(snapshot),
        least: 0,
    })
}

/// One run that gives whole files of the map under the keys that begin with `under`.
async fn give(lane: &Lane, run: &str, under: &str, part: Part) -> anyhow::Result<Written> {
    let writer = lane.writer(run);
    let held = writer.held(EDITION, MAP).await?;
    let source = Section::default();
    writer.files(&held, under, &source, part).await
}

/// What the map holds now.
async fn map(lane: &Lane) -> anyhow::Result<Held> {
    lane.writer("look").held(EDITION, MAP).await
}

#[tokio::test]
async fn whole_files_lie_under_their_keys_as_they_were_given() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let given = [("870-396", "one"), ("870-397", "another one")];
    let part = cells(&lane, true, &given, 1)?;
    let written = give(&lane, "first", "", part).await?;

    assert_eq!((written.files, written.bytes), (2, 14));
    let held = map(&lane).await?;
    let lines = held.list.files();
    assert_eq!(lines.len(), 2);
    for ((key, text), line) in given.iter().zip(lines) {
        assert_eq!([&line.first_key, &line.last_key], [key, key]);
        assert_eq!(line.bytes, u64::try_from(text.len())?);
        let objects = lane.shelf.objects.lock().await;
        let object = objects.get(&file_key(MAP, &line.name)).cloned();
        drop(objects);
        assert_eq!(object.context("no such file")?, *text);
    }
    let built = held.built(MAP, "00").context("nothing was built")?;
    assert_eq!((built.places, built.tables["silver.rows"]), (2, 1));

    lane.shelf.put_since().await;
    let part = cells(&lane, true, &given, 1)?;
    let written = give(&lane, "second", "", part).await?;
    assert_eq!((written.files, written.bytes), (0, 0));
    assert!(
        lane.shelf.put_since().await.is_empty(),
        "the same files again change nothing"
    );
    Ok(())
}

#[tokio::test]
async fn whole_files_changed_many_times_are_those_given_at_once() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let first = [("a", "1"), ("b", "1"), ("c", "1")];
    give(&lane, "r", "", cells(&lane, true, &first, 1)?).await?;
    let rounds: [(&[(&str, &str)], usize); 3] = [
        (&[("b", "2"), ("d", "2")], 2),
        (&[("a", ""), ("d", "3"), ("never there", "")], 1),
        (&[("a", "1"), ("b", "2"), ("c", "")], 1),
    ];
    for (round, (changed, files)) in (2..).zip(rounds) {
        let part = cells(&lane, false, changed, round)?;
        let written = give(&lane, "r", "", part).await?;
        assert_eq!(written.files, files, "round {round}");
        lane.clear(&[MAP], later(1)).await?;
    }

    let at_once = Lane::new()?;
    let last = [("a", "1"), ("b", "2"), ("d", "3")];
    let written = give(&at_once, "r", "", cells(&at_once, true, &last, 4)?).await?;
    assert_eq!(written.places, [(MAP.to_owned(), 3)].into());
    assert_eq!(
        map(&lane).await?.name,
        map(&at_once).await?.name,
        "the lists' texts are the same"
    );
    Ok(())
}

#[tokio::test]
async fn whole_files_under_another_start_stay() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let here = give(&lane, "one", HERE, cells(&lane, true, &[("99", "1")], 1)?);
    let there = give(
        &lane,
        "other",
        THERE,
        cells(&lane, true, &[("98", "1")], 1)?,
    );
    let (here, there) = tokio::join!(here, there);
    assert_eq!((here?.files, there?.files), (1, 1));

    let part = cells(&lane, true, &[("99-2", "2")], 2)?;
    give(&lane, "later", HERE, part).await?;

    let held = map(&lane).await?;
    let keys: Vec<&str> = held
        .list
        .files()
        .iter()
        .map(|line| line.first_key.as_str())
        .collect();
    assert_eq!(keys, ["98", "99-2"]);
    let read_at = |sido| Some(held.built(MAP, sido)?.tables["silver.rows"]);
    assert_eq!((read_at(THERE), read_at(HERE)), (Some(1), Some(2)));
    Ok(())
}

#[tokio::test]
async fn whole_files_that_cannot_be_right_change_nothing() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    give(&lane, "first", HERE, cells(&lane, true, &[("99", "1")], 1)?).await?;
    let pointer = lane.shelf.pointer().await?;

    let nowhere = Part {
        rows: lane.files.path().join("nowhere"),
        ..cells(&lane, true, &[], 2)?
    };
    let nested = cells(&lane, true, &[("99", "2")], 2)?;
    std::fs::create_dir(nested.rows.join("99-2"))?;
    for (why, under, part) in [
        (
            "a key of another start",
            HERE,
            cells(&lane, true, &[("98", "2")], 2)?,
        ),
        (
            "changes of what was never given whole",
            THERE,
            cells(&lane, false, &[("98", "2")], 2)?,
        ),
        ("no folder", HERE, nowhere),
        ("a folder in the folder", HERE, nested),
    ] {
        assert!(give(&lane, "second", under, part).await.is_err(), "{why}");
        assert_eq!(lane.shelf.pointer().await?, pointer, "{why}");
    }
    Ok(())
}

/// Two complexes that are at this `stage`, given by a `run`: what customers are to be told of them, by the paths they ask.
async fn complexes(
    lane: &Lane,
    run: &str,
    stage: &str,
) -> anyhow::Result<BTreeMap<String, String>> {
    let ids = ["c1", "c2"];
    let texts = |of: &dyn Fn(&str) -> String| -> ArrayRef {
        Arc::new(StringArray::from_iter_values(ids.map(of)))
    };
    let short = |id: &str| format!(r#"{{"id":"{id}"}}"#);
    let whole = |id: &str| format!(r#"{{"id":"{id}","stage":"{stage}"}}"#);
    let rows = RecordBatch::try_from_iter([
        (KEY, texts(&str::to_owned)),
        ("summary", texts(&short)),
        ("document", texts(&whole)),
    ])?;
    let part = Part {
        section: COMPLEX.to_owned(),
        whole: true,
        rows: lane.file(&rows)?,
        built: built(1),
        least: 0,
    };
    let writer = lane.writer(run);
    let held = writer.held(EDITION, COMPLEX).await?;
    let cut = Cut {
        group: 0,
        rows_a_block: 16,
    };
    let source = Section::default();
    writer.rows(&held, "", cut, &source, part).await?;

    let list = format!(r#"{{"complexes":[{}]}}"#, ids.map(short).join(","));
    let mut told = BTreeMap::from([("/v1/complexes".to_owned(), list)]);
    told.extend(ids.map(|id| (format!("/v1/complexes/{id}"), whole(id))));
    Ok(told)
}

/// The first edition, which is of these complexes alone.
const fn of_complexes() -> Release<'static> {
    Release {
        datasets: &[COMPLEX],
        ..release(EDITION, 7)
    }
}

/// A command's future is one that threads hand on to each other.
#[test]
fn a_switch_may_go_on_in_another_thread() {
    fn handed_on(_: impl Send) {}
    let writer = Writer::new(Arc::new(Shelf::default()), "run7");
    let (release, service) = (release(EDITION, 7), Answers::default());
    handed_on(writer.switch(&release, no_parcels(), &service));
}

#[tokio::test]
async fn an_edition_comes_into_service_when_customers_are_told_what_was_given() -> anyhow::Result<()>
{
    let lane = Lane::new()?;
    let right = complexes(&lane, "first", "완료").await?;
    let before = lane.shelf.pointer().await?;
    let (writer, release) = (lane.writer("switch"), of_complexes());

    let service = Answers::of(right.clone());
    service.shut.store(true, Ordering::Relaxed);
    let early = writer.switch(&release, no_parcels(), &service).await?;
    let why = format!("the service has not opened edition {EDITION}");
    assert_eq!(early, Switched::Waits(why));
    let other = Release {
        edition: "other",
        ..release
    };
    let early = writer
        .switch(&other, no_parcels(), &Answers::of(right.clone()))
        .await?;
    let why = "nothing of edition other is there";
    assert_eq!(early, Switched::Waits(why.to_owned()), "another is built");

    let mut wrong = right.clone();
    let other = r#"{"id":"c2","stage":"조성중"}"#;
    wrong.insert("/v1/complexes/c2".to_owned(), other.to_owned());
    let refused = writer
        .switch(&release, no_parcels(), &Answers::of(wrong.clone()))
        .await;
    let refused = refused.err().context("it came into service")?.to_string();
    assert!(refused.contains("complex of c2: .stage"), "{refused}");

    let told = Asked {
        told: BTreeMap::from([(COMPLEX.to_owned(), 2)]),
        ..Asked::default()
    };
    let rehearsal = Release {
        rehearsal: true,
        ..release
    };
    let service = Answers::of(right);
    let rehearsed = writer.switch(&rehearsal, no_parcels(), &service).await?;
    let found = Checked::default();
    assert_eq!(rehearsed, Switched::Rehearsed(found.clone(), told.clone()));
    assert_eq!(lane.shelf.pointer().await?, before);

    let switched = writer.switch(&release, no_parcels(), &service).await?;
    assert_eq!(switched, Switched::Now(found, told.clone()));
    let state = lane.shelf.pointer().await?.edition.state();
    let states = service.states.lock().await.clone();
    assert_eq!(states, [state].into(), "it is asked as it is to be");

    // What customers are told of the edition in service is looked at just so.
    let again = writer.switch(&release, no_parcels(), &service).await?;
    assert_eq!(again, Switched::Already(told));
    let refused = writer
        .switch(&release, no_parcels(), &Answers::of(wrong))
        .await;
    let refused = refused.err().context("it was taken for the same")?;
    assert!(refused.to_string().contains("complex of c2: .stage"));
    Ok(())
}

/// Lanes go on while a service is asked: here one gives other rows before the first answer, there one after the last.
#[tokio::test]
async fn what_was_given_since_it_was_asked_for_is_asked_for_too() -> anyhow::Result<()> {
    for after_the_last in [false, true] {
        let lane = Arc::new(Lane::new()?);
        let service = Arc::new(Answers::of(complexes(&lane, "first", "완료").await?));
        let (its, said) = (Arc::clone(&lane), Arc::clone(&service));
        let rival = Box::pin(async move {
            let right = complexes(&its, "second", "조성중").await?;
            *said.bodies.lock().await = right;
            Ok(())
        });
        if after_the_last {
            *lane.shelf.rival.lock().await = Some(rival);
        } else {
            *service.rival.lock().await = Some(rival);
        }

        let writer = lane.writer("switch");
        let switched = writer
            .switch(&of_complexes(), no_parcels(), &*service)
            .await?;
        assert!(came(&switched), "{after_the_last}: {switched:?}");
        assert_eq!(service.states.lock().await.len(), 2, "{after_the_last}");
    }
    Ok(())
}
