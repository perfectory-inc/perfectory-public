//! A made-up map of two 시도, baked and cut into squares, against a bucket in memory.

#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bytes::Bytes;
use pmtiles::{PmTilesReader, PmTilesWriter, TileCoord, TileId, TileType, PYRAMID_SIZE_BY_ZOOM};
use tempfile::NamedTempFile;

use super::{Baked, Squares};
use crate::mvt::tests::{features, layer, mvt};
use crate::read::tiles::Maps;
use crate::shape::{file_key, Built, Fact, Layer, EDITION_KEY};
use crate::shelf::Shelf;
use crate::write::{Held, Writer, Written};

const EDITION: &str = "202612-7";
const BAKED: &str = "map_lands_baked";
const MAP: &str = "map_lands";
/// The two 시도 of these tests.
const HERE: &str = "lands/98";
const THERE: &str = "lands/99";
/// Squares of zoom 2 are enough for a made-up map.
const CUT: Squares = Squares {
    zoom: 2,
    most_tile_bytes: None,
    edition_by: None,
};

/// The tiles of an archive: the lands in each, by the tile's key.
type Tiles<'a> = &'a [(&'a str, &'a [u64])];

const HERE_FIRST: Tiles<'_> = &[
    ("000", &[1]),
    ("001", &[2]),
    // The last tile of a square and the first of the next, the same: an archive says so in one entry.
    ("003", &[5]),
    ("010", &[5]),
    ("0110", &[3]),
    ("012", &[4]),
];
const THERE_FIRST: Tiles<'_> = &[("012", &[11]), ("020", &[12])];

/// The number of the tile of this key.
fn tile(key: &str) -> TileId {
    let place = u64::from_str_radix(key, 4).unwrap();
    TileId::new(PYRAMID_SIZE_BY_ZOOM[key.len()] + place).unwrap()
}

/// An archive of these tiles, as tippecanoe leaves one.
fn archive(tiles: Tiles<'_>) -> NamedTempFile {
    let file = NamedTempFile::new().unwrap();
    let mut writer = PmTilesWriter::new(TileType::Mvt)
        .create(file.reopen().unwrap())
        .unwrap();
    let mut tiles: Vec<_> = tiles
        .iter()
        .map(|(key, lands)| (tile(key), *lands))
        .collect();
    tiles.sort_unstable();
    for (tile, lands) in tiles {
        let names: Vec<String> = lands
            .iter()
            .map(|land| format!("99999{land:014}"))
            .collect();
        let properties: Vec<_> = names.iter().map(|name| [("pnu", name.as_str())]).collect();
        let lands: Vec<(u64, &[(&str, &str)])> = lands
            .iter()
            .zip(&properties)
            .map(|(land, name)| (*land, name.as_slice()))
            .collect();
        let bytes = mvt(vec![layer("lands", 4096, &lands)]);
        writer.add_tile(TileCoord::from(tile), &bytes).unwrap();
    }
    writer.finalize().unwrap();
    file
}

/// The archive that lies at `path`, baked of `rows`, as a run tells of it.
fn baked(key: &str, rows: &str, path: Option<&Path>) -> Baked {
    Baked {
        made_of: rows.to_owned(),
        archive: path.map(Path::to_owned),
        layer: "lands".to_owned(),
        drawn: Layer {
            feature_id_property: "pnu".to_owned(),
            tile_min_zoom: 3,
            tile_max_zoom: 4,
            render_min_zoom: 3,
            render_max_zoom: 5,
            feature_filter_properties: BTreeMap::new(),
        },
        region: key[6..].to_owned(),
        built: Built::default(),
    }
}

fn both() -> BTreeSet<String> {
    BTreeSet::from([HERE.to_owned(), THERE.to_owned()])
}

/// A lane of these tests: its bucket, and how many runs it had.
struct Lane {
    shelf: Arc<Shelf>,
    runs: u32,
}

impl Lane {
    async fn new() -> Self {
        let shelf = Arc::new(Shelf::default());
        shelf.publish(EDITION, &[]).await;
        Self { shelf, runs: 0 }
    }

    /// The way of the next run.
    fn run(&mut self) -> Writer<Arc<Shelf>> {
        self.runs += 1;
        Writer::new(Arc::clone(&self.shelf), format!("run{}", self.runs))
    }

    async fn held(&mut self, dataset: &str) -> Held {
        self.run().held(EDITION, dataset).await.unwrap()
    }

    /// Bakes the archive of `key` of these tiles, read at the table's version `snapshot`.
    async fn bake(&mut self, key: &str, tiles: Tiles<'_>, snapshot: i64) -> Written {
        let held = self.held(BAKED).await;
        let archive = archive(tiles);
        let mut baked = baked(key, &format!("{tiles:?}"), Some(archive.path()));
        baked.built.tables = BTreeMap::from([("gold.lands".to_owned(), snapshot)]);
        self.run().baked(&held, &baked).await.unwrap()
    }

    /// Makes the map of the two archives.
    async fn cut(&mut self, cut: Squares) -> anyhow::Result<Written> {
        let (held, baked) = (self.held(MAP).await, self.held(BAKED).await);
        self.run().squares(&held, &baked, &both(), &cut).await
    }

    /// The map's file of this name.
    async fn file(&self, held: &Held, key: &str) -> Option<PmTilesReader<Bytes>> {
        let key = file_key(MAP, &held.list.file_over(key)?.name);
        let bytes = self.shelf.objects.lock().await[&key].clone();
        Some(PmTilesReader::try_from_source(bytes).unwrap())
    }

    /// The tile of this key out of the map, as a customer reads it.
    async fn tile(&mut self, key: &str) -> Option<Bytes> {
        let list = self.held(MAP).await.name.unwrap();
        let maps = Maps::new(Arc::clone(&self.shelf), 1 << 20);
        let at = TileCoord::from(tile(key));
        maps.tile(MAP, &list, at).await.unwrap()
    }

    /// The lands in a tile of the map, in order; none when there is no such tile.
    async fn lands(&mut self, key: &str) -> Option<Vec<u64>> {
        let lands = features(&self.tile(key).await?);
        Some(lands.keys().filter_map(|land| land.3).collect())
    }
}

/// The files and the facts of a map.
type Told<'a> = (
    Vec<(&'a str, &'a str, u64, &'a str)>,
    &'a BTreeMap<String, Fact>,
);

/// What a map is, whatever runs made it: of each file its key, its fingerprint, its size and what it was made of; and
/// the facts.
fn told(held: &Held) -> Told<'_> {
    let files = held.list.files().iter().map(|line| {
        let (key, sha256) = (line.first_key.as_str(), line.name.sha256.as_str());
        (key, sha256, line.bytes, line.made_of.as_str())
    });
    (files.collect(), held.list.facts())
}

#[tokio::test]
async fn a_map_changed_many_times_is_the_one_made_at_once() {
    let mut lane = Lane::new().await;
    lane.bake(HERE, HERE_FIRST, 1).await;
    lane.bake(THERE, THERE_FIRST, 1).await;
    assert_eq!(lane.cut(CUT).await.unwrap().files, 3);
    assert_eq!(lane.lands("012").await, Some(vec![4, 11]), "of both");
    assert_eq!(lane.lands("003").await, Some(vec![5]));
    assert_eq!(lane.lands("010").await, Some(vec![5]));
    assert_eq!(lane.lands("021").await, None);

    // One land is another: its square is made again, and no other put.
    let mut second = HERE_FIRST.to_vec();
    second[1] = ("001", &[22]);
    lane.bake(HERE, &second, 2).await;
    let before = lane.held(MAP).await;
    assert_eq!(lane.cut(CUT).await.unwrap().files, 1);
    let after = lane.held(MAP).await;
    let same =
        |key| before.list.file_at(key).unwrap().name == after.list.file_at(key).unwrap().name;
    assert_eq!(["00", "01", "02"].map(same), [false, true, true]);

    // A square loses all it had, and another gets its first.
    let third: Tiles<'_> = &[("0110", &[3]), ("012", &[4]), ("030", &[1, 22])];
    lane.bake(HERE, third, 3).await;
    lane.cut(CUT).await.unwrap();
    assert_eq!(lane.lands("000").await, None);
    assert_eq!(lane.lands("030").await, Some(vec![1, 22]));
    let last: Tiles<'_> = &[("012", &[11, 13]), ("020", &[12])];
    lane.bake(THERE, last, 4).await;
    lane.cut(CUT).await.unwrap();

    let mut other = Lane::new().await;
    other.bake(THERE, last, 4).await;
    other.bake(HERE, third, 4).await;
    other.cut(CUT).await.unwrap();
    assert_eq!(told(&lane.held(MAP).await), told(&other.held(MAP).await));
}

#[tokio::test]
async fn a_day_that_changes_no_tile_leaves_the_map_its_name() {
    let mut lane = Lane::new().await;
    lane.bake(HERE, HERE_FIRST, 1).await;
    lane.bake(THERE, THERE_FIRST, 1).await;
    lane.cut(CUT).await.unwrap();
    let before = lane.held(MAP).await.name.unwrap();
    lane.shelf.put_since().await;

    // The same rows, read at a newer version of the table: the archive lies there, and the list says the version.
    assert_eq!(lane.bake(HERE, HERE_FIRST, 2).await, Written::default());
    let put = lane.shelf.put_since().await;
    assert_eq!(put.len(), 2, "{put:?}");
    assert_eq!(put[1], EDITION_KEY);
    let held = lane.held(BAKED).await;
    let version = |region| held.list.facts()["lands"].built[region].tables["gold.lands"];
    assert_eq!((version("98"), version("99")), (2, 1));

    assert_eq!(lane.cut(CUT).await.unwrap(), Written::default());
    assert!(lane.shelf.put_since().await.is_empty());
    assert_eq!(lane.held(MAP).await.name.unwrap(), before);
}

#[tokio::test]
async fn an_edition_waits_for_its_own_map() {
    const NEXT: &str = "202701-8";
    let mut lane = Lane::new().await;
    let by_lands = || Squares {
        edition_by: Some("gold.lands".to_owned()),
        ..CUT
    };
    lane.bake(HERE, HERE_FIRST, 1).await;
    lane.bake(THERE, THERE_FIRST, 1).await;
    lane.cut(by_lands()).await.unwrap();

    // The archives of the next edition are the same, read at its own version; its map is not made yet.
    for (key, tiles) in [(HERE, HERE_FIRST), (THERE, THERE_FIRST)] {
        let held = lane.run().held(NEXT, BAKED).await.unwrap();
        let mut same = baked(key, &format!("{tiles:?}"), None);
        same.built.tables = BTreeMap::from([("gold.lands".to_owned(), 2)]);
        lane.run().baked(&held, &same).await.unwrap();
    }
    let early = lane.run().switch(NEXT, "gold.lands", 2).await;
    let early = format!("{:#}", early.unwrap_err());
    assert!(early.contains("map_lands/lands/98"), "{early}");

    let (held, archives) = (
        lane.run().held(NEXT, MAP).await.unwrap(),
        lane.run().held(NEXT, BAKED).await.unwrap(),
    );
    let run = lane.run();
    let made = run.squares(&held, &archives, &both(), &by_lands()).await;
    assert_eq!(made.unwrap(), Written::default(), "no square is another");
    assert!(lane.run().switch(NEXT, "gold.lands", 2).await.unwrap());
}

#[tokio::test]
async fn an_archive_made_of_the_same_need_not_be_baked_again() {
    let mut lane = Lane::new().await;
    lane.bake(HERE, HERE_FIRST, 1).await;
    let held = lane.held(BAKED).await;
    assert_eq!(held.made_of(THERE), None);
    let again = baked(HERE, held.made_of(HERE).unwrap(), None);
    assert_eq!(
        lane.run().baked(&held, &again).await.unwrap(),
        Written::default()
    );
    let other = baked(HERE, "other rows", None);
    let held = lane.held(BAKED).await;
    assert!(lane.run().baked(&held, &other).await.is_err());
}

#[tokio::test]
async fn what_is_drawn_no_more_leaves_the_map_and_the_list() {
    let mut lane = Lane::new().await;
    assert_eq!(lane.run().in_service().await.unwrap(), EDITION);
    lane.bake(HERE, HERE_FIRST, 1).await;
    lane.bake(THERE, THERE_FIRST, 1).await;
    lane.cut(CUT).await.unwrap();

    let one = BTreeSet::from([HERE.to_owned()]);
    let held = lane.held(BAKED).await;
    lane.run().baked_only(&held, &one).await.unwrap();
    let left = lane.held(BAKED).await;
    assert_eq!(left.keys().collect::<Vec<_>>(), [HERE]);
    assert_eq!(left.list.facts()["lands"].built.len(), 1);
    let held = lane.held(MAP).await;
    lane.run().squares(&held, &left, &one, &CUT).await.unwrap();

    let mut other = Lane::new().await;
    other.bake(HERE, HERE_FIRST, 1).await;
    let (held, archives) = (other.held(MAP).await, other.held(BAKED).await);
    let run = other.run();
    run.squares(&held, &archives, &one, &CUT).await.unwrap();
    assert_eq!(told(&lane.held(MAP).await), told(&other.held(MAP).await));
}

#[tokio::test]
async fn what_cannot_be_made_whole_changes_nothing() {
    let mut lane = Lane::new().await;
    lane.bake(HERE, HERE_FIRST, 1).await;
    let refused = format!("{:#}", lane.cut(CUT).await.unwrap_err());
    assert!(refused.contains("not baked yet"), "{refused}");
    lane.bake(THERE, THERE_FIRST, 1).await;
    lane.cut(CUT).await.unwrap();
    let before = lane.held(MAP).await.name;

    // A tile of a lower zoom than the squares lies in several of them.
    lane.bake(THERE, &[("0", &[11])], 2).await;
    let refused = format!("{:#}", lane.cut(CUT).await.unwrap_err());
    assert!(refused.contains("lies in no square"), "{refused}");
    lane.bake(THERE, &[("012", &[11, 13])], 3).await;
    let small = Squares {
        most_tile_bytes: Some(20),
        ..CUT
    };
    let refused = format!("{:#}", lane.cut(small).await.unwrap_err());
    assert!(refused.contains("more than a tile"), "{refused}");
    assert_eq!(lane.held(MAP).await.name, before);
}

#[tokio::test]
async fn of_two_runs_at_once_the_slow_one_does_not_undo_the_other() {
    let mut lane = Lane::new().await;
    lane.bake(HERE, HERE_FIRST, 1).await;
    lane.bake(THERE, THERE_FIRST, 1).await;
    lane.cut(CUT).await.unwrap();
    let (held, archives) = (lane.held(MAP).await, lane.held(BAKED).await);
    lane.bake(THERE, &[("012", &[11, 13]), ("020", &[12])], 2)
        .await;
    lane.cut(CUT).await.unwrap();
    let last = lane.held(MAP).await.name;

    // It would make the map of the archives of before, which is the map it found: it has nothing to put.
    let slow = lane.run();
    slow.squares(&held, &archives, &both(), &CUT).await.unwrap();
    assert_eq!(lane.held(MAP).await.name, last);
    // Had it something to put, the square the other run made is not its to replace.
    let one = BTreeSet::from([HERE.to_owned()]);
    let refused = slow.squares(&held, &archives, &one, &CUT).await;
    let refused = format!("{:#}", refused.unwrap_err());
    assert!(refused.contains("another run"), "{refused}");
    assert_eq!(lane.held(MAP).await.name, last);
}

/// `tests/fixtures/tile-join`: two archives the pinned tippecanoe (2.79.0) baked from synthetic squares with the
/// bake's flags, and what its `tile-join` made of them (`PROVENANCE.txt` there). A map of the two has the same tiles,
/// each with the same features, whether it is one file or many, and a tile only one has is stored as it is there.
#[tokio::test]
async fn a_map_of_two_baked_archives_is_what_tile_join_writes() {
    // Read when the test runs, not when it is compiled: cargo and nextest both set the variable.
    let fixtures = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("tests/fixtures/tile-join");
    let open = |name: &str| {
        let bytes = Bytes::from(std::fs::read(fixtures.join(name)).unwrap());
        PmTilesReader::try_from_source(bytes).unwrap()
    };
    let joined = open("joined.pmtiles");
    let parts = [open("a.pmtiles"), open("b.pmtiles")];
    for zoom in [0, 10] {
        let mut lane = Lane::new().await;
        for (key, name) in [(HERE, "a.pmtiles"), (THERE, "b.pmtiles")] {
            let held = lane.held(BAKED).await;
            let baked = baked(key, name, Some(&fixtures.join(name)));
            lane.run().baked(&held, &baked).await.unwrap();
        }
        lane.cut(Squares { zoom, ..CUT }).await.unwrap();

        let (mut tiles, mut alone) = (0, 0);
        for entry in joined.entries() {
            let entry = entry.unwrap();
            for number in entry.tile_id()..entry.tile_id() + u64::from(entry.run_length()) {
                let number = TileId::new(number).unwrap();
                let key = crate::tiles::key_of(number);
                let made = lane.tile(&key).await.unwrap();
                let expected = joined.get_tile(number).unwrap().unwrap();
                assert_eq!(features(&made), features(&expected), "tile {key}");
                let of: Vec<Bytes> = parts
                    .iter()
                    .filter_map(|part| part.get_tile(number).unwrap())
                    .collect();
                if let [only] = of.as_slice() {
                    assert_eq!(made, *only, "tile {key}");
                    alone += 1;
                }
                tiles += 1;
            }
        }
        assert_eq!((tiles, alone), (21, 13), "zoom {zoom}");
        let held = lane.held(MAP).await;
        let mut made = 0;
        for key in held.keys() {
            let file = lane.file(&held, key).await.unwrap();
            made += file
                .entries()
                .map(|entry| entry.unwrap().run_length())
                .sum::<u32>();
        }
        assert_eq!(made, 21, "no other tile, zoom {zoom}");
    }
}

/// A measurement, not landed: how long sixteen squares of zoom 10 take, each with all its tiles down to zoom 16, a
/// quarter of them drawn by both 시도.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement"]
async fn how_long_the_squares_take() {
    let keys = |squares: std::ops::Range<u64>| -> Vec<String> {
        let four = |place: u64, digits: usize| -> String {
            let digit = |at| char::from(b'0' + u8::try_from((place >> (2 * at)) & 3).unwrap());
            (0..digits).rev().map(digit).collect()
        };
        squares
            .flat_map(|square| {
                (0..=6).flat_map(move |deep| {
                    (0..1_u64 << (2 * deep))
                        .map(move |tile| four(700_000 + square, 10) + &four(tile, deep))
                })
            })
            .collect()
    };
    let mut lane = Lane::new().await;
    for (key, squares, first) in [(HERE, 0..10, 1_u64), (THERE, 6..16, 500_000_000)] {
        let keys = keys(squares);
        let lands: Vec<Vec<u64>> = (0..keys.len() as u64)
            .map(|tile| (0..60).map(|land| first + tile * 60 + land).collect())
            .collect();
        let tiles: Vec<(&str, &[u64])> = keys
            .iter()
            .zip(&lands)
            .map(|(key, lands)| (key.as_str(), lands.as_slice()))
            .collect();
        let archive = archive(&tiles);
        println!(
            "{key}: {} tiles, {} bytes",
            tiles.len(),
            archive.as_file().metadata().unwrap().len()
        );
        let held = lane.held(BAKED).await;
        let mut baked = baked(key, "rows", Some(archive.path()));
        baked.built.tables = BTreeMap::from([("gold.lands".to_owned(), 1)]);
        lane.run().baked(&held, &baked).await.unwrap();
    }
    let cut = Squares { zoom: 10, ..CUT };
    let began = std::time::Instant::now();
    let written = lane.cut(cut).await.unwrap();
    println!(
        "all: {} files, {} bytes, {:?}",
        written.files,
        written.bytes,
        began.elapsed()
    );
    let began = std::time::Instant::now();
    let written = lane.cut(Squares { zoom: 10, ..CUT }).await.unwrap();
    println!(
        "nothing changed: {} files, {:?}",
        written.files,
        began.elapsed()
    );
}
