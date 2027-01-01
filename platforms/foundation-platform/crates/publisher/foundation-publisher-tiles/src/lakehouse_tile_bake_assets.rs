//! The two steps of a map: a prefix's archive, and the map made of the archives. A caller (the publisher's tile asset
//! commands) reads the served rows of one prefix into a handoff and its summary, then calls these in turn.
//!
//! - [`bake_partition`]: one prefix's archive, listed among the serving files with the fingerprint of its rows and of the
//!   recipe: a prefix whose rows and recipe did not move is not baked again. It carries every served row but
//!   those too small to draw, or the bake is refused.
//! - [`make_map`]: the map of every prefix the served head holds, and of the other layers in the same map. Of its
//!   squares it makes those again that a changed archive has a tile in; readers see them all at once.

use std::collections::{BTreeMap, BTreeSet};
use std::io::BufWriter;
use std::sync::Arc;

use foundation_publisher_core::serving_store::{edition_of, ServingStore};
use foundation_serving_files::shape::Built;
use foundation_serving_files::write::{archive_key, Baked, Store, Writer, Written};
use serde::Serialize;
use uuid::Uuid;

use super::recipe::made_of;
use super::*;

/// The snapshot of each table some rows were read from.
pub type Tables = BTreeMap<String, i64>;

/// One prefix's archive, as its asset reports it.
#[derive(Clone, Debug, Serialize)]
pub struct Partition {
    /// The feature-id prefix (a 시도, a layer of the zones, or `all` for a unit baked whole).
    pub prefix: String,
    /// The fingerprint of its rows and of the recipe.
    pub made_of: String,
    /// The served rows it holds.
    pub rows: usize,
    /// Whether this run baked it (`false`: the list had the one of the same rows).
    pub baked: bool,
    /// How many of the rows this run left out of the deepest tiles, too small to draw there.
    pub too_small: usize,
    /// The edition it is of.
    pub edition: String,
    /// The last edit of the map its rows have in them.
    pub edits_through: u64,
}

/// The dataset the archives of a map lie in, which no reader of the map opens.
fn baked_of(map: &str) -> String {
    format!("{map}_baked")
}

/// The unit of this step: what its environment sets and what the contract says of it.
fn unit_of_step() -> anyhow::Result<(Config, BakeContract, Unit)> {
    let config = Config::from_env()?;
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    let unit = contract.unit(&config.unit_key)?;
    Ok((config, contract, unit))
}

async fn writer_of(run: LaneRunId) -> anyhow::Result<Writer<ServingStore>> {
    let store = ServingStore::from_env().await?;
    Ok(Writer::new(store, run.as_uuid().simple().to_string()))
}

/// The edition that rows read from `tables` are of: the one of the register the map is drawn by, else the one in
/// service.
///
/// # Errors
/// The rows were read from several snapshots of that register, or from none; or the pointer cannot be read.
async fn edition<'a, S: Store>(
    writer: &Writer<S>,
    map: &Squares,
    tables: impl IntoIterator<Item = &'a Tables>,
) -> anyhow::Result<String> {
    let Some(register) = &map.edition_by else {
        return writer.in_service().await;
    };
    let snapshots: BTreeSet<Option<i64>> = tables
        .into_iter()
        .map(|tables| tables.get(register).copied())
        .collect();
    match snapshots.iter().collect::<Vec<_>>().as_slice() {
        [Some(one)] => Ok(edition_of(*one)),
        _ => bail!("the rows are not of one snapshot of {register}: {snapshots:?}"),
    }
}

fn fresh_work(config: &Config, label: &str) -> anyhow::Result<PathBuf> {
    let work = config
        .work_root
        .join(format!("{}-{label}-{}", config.unit_key, Uuid::now_v7()));
    std::fs::create_dir_all(work.join("tmp"))
        .with_context(|| format!("work directory {}", work.display()))?;
    Ok(work)
}

/// Bakes the prefix `prefix` of its handoff (`handoff`, `summary`), whose rows were read from `tables`, and lists it; not
/// again where the list has the archive of the same rows and recipe.
///
/// # Errors
/// The handoff or the store cannot be read, the bake fails, or its maxzoom tiles do not carry the served rows.
pub async fn bake_partition(
    prefix: &str,
    (handoff, summary): (PathBuf, PathBuf),
    tables: Tables,
    run: LaneRunId,
) -> anyhow::Result<Partition> {
    let (config, contract, unit) = unit_of_step()?;
    let served: ServedSummary =
        serde_json::from_str(&std::fs::read_to_string(&summary)?).context("served summary")?;
    served.validate(&config.unit_key)?;
    let writer = writer_of(run).await?;
    let edition = edition(&writer, &unit.map, [&tables]).await?;
    let held = writer
        .held(&edition, &baked_of(&unit.layer.dataset))
        .await?;
    let work = fresh_work(&config, prefix)?;
    let (srid, edits_through) = (served.geometry_srid, served.edits_through_change_seq);
    let handed = Arc::new((served, handoff));
    let (columns, ids) = {
        let (handed, csv) = (Arc::clone(&handed), work.join("served.csv"));
        tokio::task::spawn_blocking(move || -> anyhow::Result<(Vec<String>, ServedIds)> {
            let out = BufWriter::with_capacity(1 << 20, File::create(&csv)?);
            let prepared = prepare_handoff(&handed.0, &handed.1, out)?;
            prepared
                .csv
                .into_inner()
                .map_err(|error| error.into_error())?
                .sync_all()?;
            Ok((prepared.columns, prepared.ids))
        })
        .await
        .context("the handoff reader stopped")??
    };
    let rows = ids.len();
    let recipe = bake_inputs(&contract.images, srid, &unit, &columns);
    let made_of = made_of(&work.join("served.csv"), &recipe)?;
    let there = held.made_of(&archive_key(&unit.layer.source_layer, prefix));
    let (mut archive, mut too_small) = (None, 0);
    if there != Some(made_of.as_str()) {
        bake_unit(&config, (&contract.images, &unit), &work, &columns, srid).await?;
        let path = work.join("unit.pmtiles");
        let (gated, layer) = (path.clone(), unit.layer.clone());
        let gate = tokio::task::spawn_blocking(move || {
            gate_archive(&gated, &layer, &columns, &ids, |missing| {
                classify_missing(&handed.0, &handed.1, missing, layer.drawn.render_max_zoom)
            })
        });
        too_small = gate.await.context("the prefix gate stopped")??.len();
        archive = Some(path);
    }
    let partition = Partition {
        prefix: prefix.to_owned(),
        made_of: made_of.clone(),
        rows,
        baked: archive.is_some(),
        too_small,
        edition,
        edits_through,
    };
    let baked = Baked {
        made_of,
        archive,
        layer: unit.layer.source_layer,
        drawn: unit.layer.drawn,
        region: prefix.to_owned(),
        built: Built {
            tables,
            places: u64::try_from(rows)?,
            ..Built::default()
        },
    };
    writer.baked(&held, &baked).await?;
    if let Err(error) = std::fs::remove_dir_all(&work) {
        tracing::warn!(path = %work.display(), error = %error, "failed to remove the prefix work directory");
    }
    println!(
        "lakehouse-tile-partition-json {}",
        serde_json::to_string(&partition)?
    );
    Ok(partition)
}

/// Makes the unit's map of the prefixes in `head`, each with the tables its rows were read from, and of the other layers
/// the map has; then, where that map is in service, tells the store of its edits that those up to `edits_through` are in
/// it.
///
/// # Errors
/// A prefix is not baked in this edition yet, a tile is larger than it may be, another run made the map meanwhile, or a
/// store fails. Then the map stays as it is.
pub async fn make_map(
    head: &BTreeMap<String, Tables>,
    edits_through: u64,
    run: LaneRunId,
) -> anyhow::Result<Written> {
    let (config, _, unit) = unit_of_step()?;
    let writer = writer_of(run).await?;
    let written = map_of(&writer, &unit, head).await?;
    // The map of an edition being built is seen by nobody yet, and its edits stay laid over the one that is. The first
    // run after it went in service tells of them.
    if is_seen(&writer, &unit, head).await? {
        record_fold(&config, edits_through, run).await?;
    }
    Ok(written)
}

/// Whether the map made of `head` is of the edition in service.
async fn is_seen<S: Store>(
    writer: &Writer<S>,
    unit: &Unit,
    head: &BTreeMap<String, Tables>,
) -> anyhow::Result<bool> {
    let edition = edition(writer, &unit.map, head.values()).await?;
    Ok(writer.in_service().await? == edition)
}

async fn map_of<S: Store>(
    writer: &Writer<S>,
    unit: &Unit,
    head: &BTreeMap<String, Tables>,
) -> anyhow::Result<Written> {
    let (layer, map) = (&unit.layer.source_layer, &unit.layer.dataset);
    ensure!(!head.is_empty(), "the served head holds nothing of {layer}");
    let edition = edition(writer, &unit.map, head.values()).await?;
    let baked = writer.held(&edition, &baked_of(map)).await?;
    let own = archive_key(layer, "");
    let of_others = baked.keys().filter(|key| !key.starts_with(&own));
    let of: BTreeSet<String> = head
        .keys()
        .map(|prefix| archive_key(layer, prefix))
        .chain(of_others.map(str::to_owned))
        .collect();
    writer.baked_only(&baked, &of).await?;
    let baked = writer.held(&edition, &baked_of(map)).await?;
    let held = writer.held(&edition, map).await?;
    writer.squares(&held, &baked, &of, &unit.map).await
}

#[cfg(test)]
#[path = "lakehouse_tile_bake_assets_tests.rs"]
mod tests;
