//! The map of two lanes in one file, and of one edition, against a bucket in memory.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Mutex;

use bytes::Bytes;
use foundation_serving_files::shape::{List, Pointer, EDITION_KEY};
use foundation_serving_files::write::Held;
use serde_json::json;

use super::super::pmtiles_feature_ids::tests::{archive, tile, written};
use super::*;

/// A bucket, whose pointer's version is its bytes.
#[derive(Default)]
struct Bucket(Mutex<BTreeMap<String, Bytes>>);

impl Store for &Bucket {
    async fn get(&self, key: &str) -> anyhow::Result<Bytes> {
        let there = self.0.lock().unwrap().get(key).cloned();
        there.with_context(|| format!("no object {key}"))
    }

    async fn range(&self, key: &str, range: Range<u64>) -> anyhow::Result<Bytes> {
        let range = usize::try_from(range.start)?..usize::try_from(range.end)?;
        Ok(self.get(key).await?.slice(range))
    }

    async fn put(&self, key: &str, bytes: Bytes) -> anyhow::Result<()> {
        self.0.lock().unwrap().insert(key.to_owned(), bytes);
        Ok(())
    }

    async fn put_file(&self, key: &str, path: &Path) -> anyhow::Result<()> {
        self.put(key, std::fs::read(path)?.into()).await
    }

    async fn pointer(&self) -> anyhow::Result<Option<(Bytes, String)>> {
        let there = self.0.lock().unwrap().get(EDITION_KEY).cloned();
        there
            .map(|bytes| Ok((bytes.clone(), String::from_utf8(bytes.into())?)))
            .transpose()
    }

    async fn move_pointer(&self, bytes: Bytes, _held: Option<&str>) -> anyhow::Result<bool> {
        self.put(EDITION_KEY, bytes).await?;
        Ok(true)
    }
}

/// A layer of the map `map` of these tests, one file and of the numbers' editions.
fn unit(map: &str, layer: &str) -> anyhow::Result<Unit> {
    Ok(Unit {
        map: serde_json::from_value(json!({"zoom": 0, "edition_by": "gold.numbers"}))?,
        layer: serde_json::from_value(json!({
            "dataset": map, "source_layer": layer, "feature_id_property": "pnu",
            "tile_min_zoom": 1, "tile_max_zoom": 1, "render_min_zoom": 1, "render_max_zoom": 1,
            "feature_filter_properties": {},
        }))?,
        maxzoom_detail: None,
        feature_min_zoom: None,
        low_zoom_generalization: None,
    })
}

fn read_at(numbers: i64) -> Tables {
    BTreeMap::from([("gold.numbers".to_owned(), numbers)])
}

/// Lists the archive of the prefix `prefix` of `unit`, whose one tile has the thing `id`.
async fn bake(
    writer: &Writer<&Bucket>,
    unit: &Unit,
    (prefix, id): (&str, &str),
    numbers: i64,
) -> anyhow::Result<()> {
    let edition = edition(writer, &unit.map, [&read_at(numbers)]).await?;
    let held = writer
        .held(&edition, &baked_of(&unit.layer.dataset))
        .await?;
    let file = written(&archive(
        1,
        1,
        &[(1, tile(&unit.layer.source_layer, &[id]))],
    ))?;
    let baked = Baked {
        made_of: id.to_owned(),
        archive: Some(file.path().to_owned()),
        layer: unit.layer.source_layer.clone(),
        drawn: unit.layer.drawn.clone(),
        region: prefix.to_owned(),
        built: Built {
            tables: read_at(numbers),
            ..Built::default()
        },
    };
    writer.baked(&held, &baked).await?;
    Ok(())
}

fn head(prefixes: &[(&str, i64)]) -> BTreeMap<String, Tables> {
    prefixes
        .iter()
        .map(|(prefix, numbers)| ((*prefix).to_owned(), read_at(*numbers)))
        .collect()
}

/// The facts of a dataset's list in the edition of `numbers`: each layer's regions.
async fn regions(
    bucket: &Bucket,
    dataset: &str,
    numbers: i64,
) -> anyhow::Result<BTreeMap<String, Vec<String>>> {
    let (pointer, _) = Store::pointer(&bucket).await?.context("a pointer")?;
    let pointer: Pointer = serde_json::from_slice(&pointer)?;
    let name = pointer.list_of(&edition_of(numbers), dataset);
    let key = foundation_serving_files::shape::list_key(dataset, name.context("a list")?);
    let list: List = serde_json::from_slice(&Store::get(&bucket, &key).await?)?;
    let facts = list.facts().iter();
    Ok(facts
        .map(|(layer, fact)| (layer.clone(), fact.built.keys().cloned().collect()))
        .collect())
}

fn keys(held: &Held) -> Vec<&str> {
    held.keys().collect()
}

#[tokio::test]
async fn two_lanes_draw_their_layers_into_one_map() -> anyhow::Result<()> {
    let bucket = Bucket::default();
    let writer = Writer::new(&bucket, "run1");
    let (one, other) = (unit("map_two", "one")?, unit("map_two", "other")?);
    // The first lane makes the map before the second has anything, and the second adds its layer.
    bake(&writer, &one, ("98", "99999-a"), 7).await?;
    bake(&writer, &one, ("99", "99999-b"), 7).await?;
    map_of(&writer, &one, &head(&[("98", 7), ("99", 7)])).await?;
    bake(&writer, &other, ("all", "99999-c"), 7).await?;
    map_of(&writer, &other, &head(&[("all", 7)])).await?;
    let both = regions(&bucket, "map_two", 7).await?;
    assert_eq!(both["one"], ["98", "99"]);
    assert_eq!(both["other"], ["all"]);

    // A prefix the head holds no more leaves the map; the other lane's layer stays.
    map_of(&writer, &one, &head(&[("98", 7)])).await?;
    let held = writer.held(&edition_of(7), "map_two_baked").await?;
    assert_eq!(keys(&held), ["one/98", "other/all"]);
    let left = regions(&bucket, "map_two", 7).await?;
    assert_eq!(
        (&left["one"], &left["other"]),
        (&vec!["98".to_owned()], &vec!["all".to_owned()])
    );

    // Its edits are laid over the map before until its edition is in service.
    let drawn = head(&[("98", 7)]);
    assert!(!is_seen(&writer, &one, &drawn).await?);
    writer.switch(&edition_of(7), "gold.numbers", 7).await?;
    assert!(is_seen(&writer, &one, &drawn).await?);
    Ok(())
}

#[tokio::test]
async fn a_map_is_of_one_edition() -> anyhow::Result<()> {
    let bucket = Bucket::default();
    let writer = Writer::new(&bucket, "run1");
    let lands = unit("map_lands", "lands")?;
    bake(&writer, &lands, ("98", "99999-a"), 7).await?;
    bake(&writer, &lands, ("99", "99999-b"), 7).await?;
    for (mixed, why) in [
        (head(&[("98", 7), ("99", 8)]), "not of one snapshot"),
        (
            BTreeMap::from([("98".to_owned(), Tables::new())]),
            "not of one snapshot",
        ),
        (BTreeMap::new(), "holds nothing"),
        (head(&[("97", 7), ("98", 7)]), "not baked yet"),
    ] {
        let refused = map_of(&writer, &lands, &mixed).await;
        let refused = format!("{:#}", refused.err().context("refused")?);
        assert!(refused.contains(why), "{refused}");
    }
    // A map no register names is of the edition in service.
    let free = Squares {
        edition_by: None,
        ..lands.map
    };
    let named = edition(&writer, &free, [&read_at(7)]).await?;
    assert_eq!(named, writer.in_service().await?);
    Ok(())
}
