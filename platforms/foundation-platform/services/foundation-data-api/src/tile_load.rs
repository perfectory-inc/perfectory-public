//! A measurement, not landed: a made-up edition behind a made-up S3, and the service's own routes on it.

use std::sync::Arc;

use anyhow::{Context as _, Result};
use arrow_array::{ArrayRef, RecordBatch, StringArray};
use axum::http::HeaderName;
use foundation_outbox::object_storage::WorkStoreSettings;
use foundation_serving_files::shape::{
    file_key, file_of, list_key, FileLine, List, Name, EDITION_KEY,
};
use foundation_serving_files::tiles::key_of;
use pmtiles::{Compression, PmTilesWriter, TileCoord, TileId, TileType};
use serde_json::{json, Value};

use crate::serving::shelf::{Shelf, CLOSED_KEY};
use crate::serving::{Bucket, Keeper, PARCEL, PARCEL_DAILY, PARCEL_ID, PARCEL_NUMBER};

const RUN: &str = "run1";
const TOWNS: u32 = 200;
const LANDS: u32 = 2_000;
const SECTIONS: u32 = 10;
/// The first of the squares of zoom 10; the others lie beside it.
const SQUARE: (u32, u32) = (870, 396);
const SQUARES: u32 = 8;

/// Numbers that look like none.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

fn town(at: u32) -> String {
    format!("99999{at:05}")
}

fn place(town: u32, land: u32) -> String {
    format!("00000000-0000-5000-8{town:03x}-{land:012x}")
}

fn pnu(at: u32, land: u32) -> String {
    format!("{}1{:04}0000", town(at), land + 1)
}

fn document(at: u32, land: u32, noise: &mut Noise) -> String {
    let mut sections = json!({ "place": {
        "place_id": place(at, land), "status": "standing", "pnu": pnu(at, land),
        "numbers": [{ "pnu": pnu(at, land), "from": null, "until": null }],
        "lon": 127.1, "lat": 36.1,
    } });
    for section in 0..SECTIONS {
        let rows: Vec<Value> = (0..5)
            .map(|_| {
                let says = format!("{:016x}", noise.next());
                json!({ "area_m2": noise.next() % 100_000, "says": says, "on": "2026-12-31" })
            })
            .collect();
        sections[format!("section_{section}")] = json!(rows);
    }
    json!({ "sections": sections }).to_string()
}

fn batch(columns: &[(&str, Vec<String>)]) -> Result<RecordBatch> {
    let columns = columns.iter().map(|(name, texts)| {
        let texts: ArrayRef = Arc::new(StringArray::from_iter_values(texts));
        (*name, texts)
    });
    Ok(RecordBatch::try_from_iter(columns)?)
}

/// Puts a dataset's list, and its name in the pointer.
async fn list(shelf: &Shelf, dataset: &str, lines: Vec<FileLine>, facts: Value) -> Result<()> {
    let bytes: u64 = lines.iter().map(|line| line.bytes).sum();
    let tails: u64 = lines.iter().map(|line| line.tail_bytes).sum();
    println!(
        "{dataset}: {} files, {bytes} bytes, {tails} of them indexes",
        lines.len()
    );
    let list = serde_json::to_vec(&List::new(lines, serde_json::from_value(facts)?)?)?;
    let name = Name::of(&list, RUN);
    shelf.put(&list_key(dataset, &name), list).await;
    let pointer = shelf.take(EDITION_KEY).await.context("no edition")?;
    let mut pointer: Value = serde_json::from_slice(&pointer)?;
    pointer["datasets"][dataset] = json!({ "list": name });
    shelf.put(EDITION_KEY, pointer.to_string()).await;
    Ok(())
}

async fn parcels(shelf: &Shelf) -> Result<()> {
    let mut noise = Noise(1);
    let (mut whole, mut daily) = (Vec::new(), Vec::new());
    for at in 0..TOWNS {
        let keys: Vec<String> = (0..LANDS).map(|land| town(at) + &place(at, land)).collect();
        let texts = (0..LANDS)
            .map(|land| document(at, land, &mut noise))
            .collect();
        let rows = batch(&[("key", keys.clone()), ("document", texts)])?;
        let (bytes, line) = file_of(&rows, 16, RUN)?;
        shelf.put(&file_key(PARCEL, &line.name), bytes).await;
        whole.push(line);
        let texts = (0..LANDS)
            .map(|_| {
                let says = format!("{:016x}{:016x}", noise.next(), noise.next());
                let deals = json!({ "total": noise.next() % 9, "says": says });
                json!({ "sections": { "deals": deals } }).to_string()
            })
            .collect();
        let rows = batch(&[("key", keys), ("document", texts)])?;
        let (bytes, line) = file_of(&rows, 16, RUN)?;
        shelf.put(&file_key(PARCEL_DAILY, &line.name), bytes).await;
        daily.push(line);
    }
    let source = |name: &str| {
        let read = json!({ "as_of": { name: "2026-12-31" } });
        json!({ "sources": [name], "built": { "99": read } })
    };
    let mut facts = json!({ "place": source("one") });
    for section in 0..SECTIONS {
        facts[format!("section_{section}")] = source("one");
    }
    list(shelf, PARCEL, whole, facts).await?;
    let facts = json!({ "deals": source("two") });
    list(shelf, PARCEL_DAILY, daily, facts).await?;

    let (mut numbers, mut ids) = (Vec::new(), Vec::new());
    for first in (0..TOWNS).step_by(20) {
        let lands = || (first..first + 20).flat_map(|at| (0..LANDS).map(move |land| (at, land)));
        let born: Vec<String> = lands().map(|(at, _)| town(at)).collect();
        let places: Vec<String> = lands().map(|(at, land)| place(at, land)).collect();
        let none = places.iter().map(|_| String::new()).collect();
        let pnus = lands().map(|(at, land)| pnu(at, land)).collect();
        let rows = batch(&[
            ("key", pnus),
            ("born_in", born.clone()),
            ("place_id", places.clone()),
        ])?;
        let (bytes, line) = file_of(&rows, 512, RUN)?;
        shelf.put(&file_key(PARCEL_NUMBER, &line.name), bytes).await;
        numbers.push(line);
        let rows = batch(&[("key", places), ("born_in", born), ("place_id", none)])?;
        let (bytes, line) = file_of(&rows, 512, RUN)?;
        shelf.put(&file_key(PARCEL_ID, &line.name), bytes).await;
        ids.push(line);
    }
    list(shelf, PARCEL_NUMBER, numbers, json!({})).await?;
    list(shelf, PARCEL_ID, ids, json!({})).await
}

/// A map of [`SQUARES`] archives, with every tile of zoom 10 to 16 in them, of 1 KB to `most` bytes more.
async fn map(shelf: &Shelf, name: &str, layer: &str, most: u64) -> Result<()> {
    let mut noise = Noise(most);
    let mut lines = Vec::new();
    for square in 0..SQUARES {
        let mut tiles = Vec::new();
        for zoom in 10_u8..=16 {
            let wide = 1_u32 << (zoom - 10);
            for x in 0..wide {
                for y in 0..wide {
                    let (x, y) = ((SQUARE.0 + square) * wide + x, SQUARE.1 * wide + y);
                    tiles.push(TileId::from(TileCoord::new(zoom, x, y)?));
                }
            }
        }
        tiles.sort_unstable();
        let key = key_of(tiles[0]);
        let mut archive = std::io::Cursor::new(Vec::new());
        let mut writer = PmTilesWriter::new(TileType::Mvt)
            .precompressed(Compression::Gzip)
            .create(&mut archive)?;
        for tile in tiles {
            let words = (1_024 + noise.next() % most) / 8;
            let bytes: Vec<u8> = (0..words)
                .flat_map(|_| noise.next().to_le_bytes())
                .collect();
            writer.add_tile(TileCoord::from(tile), &bytes)?;
        }
        writer.finalize()?;
        let archive = archive.into_inner();
        let line = FileLine {
            first_key: key.clone(),
            last_key: key,
            name: Name::of(&archive, RUN),
            bytes: archive.len().try_into()?,
            tail_bytes: 0,
            made_of: String::new(),
        };
        shelf.put(&file_key(name, &line.name), archive).await;
        lines.push(line);
    }
    lines.sort_unstable_by(|one, other| one.first_key.cmp(&other.first_key));
    let facts = json!({ layer: { "sources": [], "layer": {
        "feature_id_property": "id",
        "tile_min_zoom": 10, "tile_max_zoom": 16, "render_min_zoom": 10, "render_max_zoom": 20,
        "feature_filter_properties": {},
    } } });
    list(shelf, name, lines, facts).await
}

/// The made-up S3, over HTTP on `address`.
///
/// # Errors
///
/// It cannot be made or served.
pub async fn store(address: &str) -> Result<()> {
    let shelf = Arc::new(Shelf::default());
    shelf.publish("first", Vec::new()).await?;
    shelf.close(&json!({})).await;
    let closed = shelf.take(CLOSED_KEY).await.context("no closed list")?;
    shelf.put(&crate::closed::object_key()?, closed).await;
    parcels(&shelf).await?;
    map(&shelf, "map_parcels", "parcels", 38 * 1_024).await?;
    map(&shelf, "map_zoning", "zoning", 14 * 1_024).await?;
    map(&shelf, "map_places", "complex", 4 * 1_024).await?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("ready");
    crate::serving::shelf::answer(shelf, listener).await
}

/// The service's routes that read the serving files, on `address`.
///
/// # Errors
///
/// The store or the address cannot be opened.
pub async fn serve(address: &str) -> Result<()> {
    let settings = WorkStoreSettings {
        bucket: "work".to_owned(),
        region: "ap-northeast-2".to_owned(),
    };
    let bucket = Bucket::open(&settings).await?;
    let (keeper, serving) = Keeper::new(bucket, crate::closed::object_key()?);
    tokio::spawn(keeper.keep());
    let named = HeaderName::from_static("foundation-parcel-edition");
    let listener = tokio::net::TcpListener::bind(address).await?;
    axum::serve(listener, crate::routes::router(serving, named)).await?;
    Ok(())
}
