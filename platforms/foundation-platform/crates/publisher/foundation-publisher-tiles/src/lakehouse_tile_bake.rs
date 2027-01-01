//! Bakes the map archive of a prefix of a unit's served rows, at any size up to a national parcel layer, and makes the
//! map of the archives. The steps are the tile lanes' assets ([`assets`]); this module holds what they share.
//!
//! The input is a prefix's handoff: the served rows (Silver with every ledgered edit applied: feature
//! id, tile properties, WKB in the unit's Silver CRS, in create-only JSONL parts) and a
//! summary naming the snapshot, the CRS, the last edit it includes and each part with its row count and
//! SHA-256. The bake is unit-agnostic: it carries exactly the properties the rows carry.
//!
//! GDAL repairs and reprojects the rows (`-makevalid`), tippecanoe tiles them, both the versions
//! `config/tile-bake-containers.contract.json` pins. Where the archives and the map lie, and when a reader
//! sees them, is the serving files' to say (`foundation_serving_files::write`).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufRead as _, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, ensure, Context as _};
use foundation_serving_files::write::Squares;
use foundation_shared_kernel::ids::LaneRunId;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

#[path = "pmtiles_feature_ids.rs"]
mod pmtiles_feature_ids;
#[path = "subpixel.rs"]
mod subpixel;

#[path = "lakehouse_tile_bake_assets.rs"]
pub mod assets;
#[path = "lakehouse_tile_bake_config.rs"]
mod bake_settings;
#[path = "lakehouse_tile_bake_gate.rs"]
mod gate;
#[path = "lakehouse_tile_bake_min_zoom.rs"]
mod min_zoom;
#[path = "lakehouse_tile_bake_recipe.rs"]
mod recipe;
#[path = "lakehouse_tile_bake_tools.rs"]
mod tools;

use gate::{classify_missing, gate_archive, ServedLayer};
use min_zoom::{FeatureMinZoom, LowZoomGeneralization};
use recipe::{bake_inputs, gdal_args, tippecanoe_args};
use tools::{ensure_banner, run_tool, tool_command, Tool};

const PREFIX: &str = "FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE";
const CONTRACT_JSON: &str = include_str!("../../../../config/tile-bake-containers.contract.json");
/// The one served-summary schema: the handoff is create-only JSONL parts the summary names.
const SERVED_SUMMARY: &str = "foundation-platform.polygon_served_gold.v2";
/// The Silver CRSs a served snapshot may arrive in; GDAL reprojects either to EPSG:4326.
const SERVED_SRIDS: [i32; 2] = [4326, 5186];
const MAP_EDIT_GATEWAY_BASE_URL_ENV: &str =
    foundation_shared_kernel::settings::names::MAP_EDIT_GATEWAY_BASE_URL;
const MAP_EDIT_WRITE_TOKEN_ENV: &str =
    foundation_shared_kernel::settings::names::MAP_EDIT_WRITE_TOKEN;
/// The deepest zoom a map is drawn at.
const MAX_RENDER_ZOOM: u8 = 22;
/// tippecanoe's tile detail when `--full-detail` is not given: an extent of 4096.
const DEFAULT_TILE_DETAIL: u8 = 12;
/// How many ids a gate failure names; the counts are always complete.
const NAMED_IDS: usize = 5;
/// The most missing ids the gate reads geometry for; 202609 at detail 12 missed 542.
const MAX_CLASSIFIED_MISSING: usize = 100_000;

/// `config/tile-bake-containers.contract.json`: the pinned tools, the maps and how each unit is baked.
#[derive(Debug, Deserialize)]
pub struct BakeContract {
    images: ImageSet,
    /// Each map, by its dataset among the serving files.
    pub maps: BTreeMap<String, Squares>,
    /// What each unit is drawn as.
    pub layers: BTreeMap<String, ServedLayer>,
    /// Tippecanoe's `--full-detail` (maxzoom tile extent `2^detail`) for a unit
    /// whose features its default 12 drops; a unit not listed keeps the default.
    #[serde(default)]
    pub maxzoom_detail: BTreeMap<String, u8>,
    /// A unit listed here starts some features at a deeper zoom, by a property.
    #[serde(default)]
    pub feature_min_zoom: BTreeMap<String, FeatureMinZoom>,
    /// A unit listed here carries fewer properties and merged, simplified features below its maxzoom.
    #[serde(default)]
    pub low_zoom_generalization: BTreeMap<String, LowZoomGeneralization>,
}

/// What the contract says of one unit: the map it is part of and all that decides its archives besides the rows.
#[derive(Debug, Clone)]
pub struct Unit {
    pub map: Squares,
    pub layer: ServedLayer,
    pub maxzoom_detail: Option<u8>,
    pub feature_min_zoom: Option<FeatureMinZoom>,
    pub low_zoom_generalization: Option<LowZoomGeneralization>,
}

#[derive(Debug, Deserialize)]
struct ImageSet {
    gdal: Image,
    tippecanoe: Image,
}

#[derive(Debug, Deserialize)]
pub struct Image {
    /// What the installed tool answers to `--version`: which one baked an archive, whatever image it came in.
    version_banner: String,
}

impl BakeContract {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let contract: Self = serde_json::from_str(text).context("tile-bake container contract")?;
        ensure!(
            contract
                .maxzoom_detail
                .values()
                .all(|detail| (12..=16).contains(detail)),
            "a maxzoom_detail is between tippecanoe's default 12 and 16"
        );
        for (unit, min_zoom) in &contract.feature_min_zoom {
            min_zoom.validate(unit)?;
        }
        for (unit, generalization) in &contract.low_zoom_generalization {
            generalization.validate(unit)?;
        }
        ensure!(
            contract
                .maps
                .values()
                .all(|map| map.most_tile_bytes != Some(0)),
            "a map's most_tile_bytes is positive"
        );
        for unit in contract.layers.keys() {
            contract.unit(unit)?;
        }
        Ok(contract)
    }

    /// What it says of `unit`.
    ///
    /// # Errors
    /// The unit or its map is not in it, or what it says of them does not fit together.
    pub fn unit(&self, unit: &str) -> anyhow::Result<Unit> {
        let layer = self
            .layers
            .get(unit)
            .with_context(|| format!("the bake contract names no layer of {unit}"))?;
        let (drawn, dataset) = (&layer.drawn, &layer.dataset);
        ensure!(
            drawn.tile_min_zoom <= drawn.tile_max_zoom
                && drawn.tile_max_zoom <= drawn.render_max_zoom
                && drawn.render_max_zoom <= MAX_RENDER_ZOOM,
            "{unit} has tiles from z{} to z{} and is drawn to z{}",
            drawn.tile_min_zoom,
            drawn.tile_max_zoom,
            drawn.render_max_zoom
        );
        let map = self
            .maps
            .get(dataset)
            .with_context(|| format!("the bake contract does not say how {dataset} is cut"))?;
        ensure!(
            map.zoom <= drawn.tile_min_zoom,
            "{unit} has tiles above z{}, which lie in no square of {dataset}",
            map.zoom
        );
        let said = Unit {
            map: map.clone(),
            layer: layer.clone(),
            maxzoom_detail: self.maxzoom_detail.get(unit).copied(),
            feature_min_zoom: self.feature_min_zoom.get(unit).cloned(),
            low_zoom_generalization: self.low_zoom_generalization.get(unit).cloned(),
        };
        if let Some(min_zoom) = &said.feature_min_zoom {
            min_zoom.validate_for(unit, layer)?;
        }
        if let Some(generalization) = &said.low_zoom_generalization {
            generalization.validate_for(unit, layer)?;
        }
        ensure_maxzoom_detail_reaches_render_max_zoom(layer, said.maxzoom_detail)?;
        Ok(said)
    }
}

/// One part of a handoff, as the served-Gold job recorded it.
#[derive(Debug, Clone, Deserialize)]
pub struct HandoffPart {
    pub path: String,
    pub rows: usize,
    pub sha256: String,
}

/// What the served-Gold job recorded about the state it wrote.
#[derive(Debug, Clone, Deserialize)]
pub struct ServedSummary {
    schema_version: String,
    pub unit: String,
    pub feature_id_property: String,
    pub geometry_srid: i32,
    pub canonical_iceberg_snapshot_id: String,
    pub edits_through_change_seq: u64,
    pub served_row_count: usize,
    status: String,
    pub handoff_parts: Vec<HandoffPart>,
}

impl ServedSummary {
    pub fn validate(&self, unit: &str) -> anyhow::Result<()> {
        ensure!(self.status == "ready", "served summary is not ready");
        ensure!(
            self.unit == unit,
            "served summary is for unit {}, not {unit}",
            self.unit
        );
        ensure!(
            self.served_row_count > 0,
            "the served snapshot is empty; baking it would erase the layer"
        );
        ensure!(
            SERVED_SRIDS.contains(&self.geometry_srid),
            "served snapshot CRS EPSG:{} is not one the bake reprojects",
            self.geometry_srid
        );
        ensure!(
            self.schema_version == SERVED_SUMMARY,
            "served summary schema is {}, not {SERVED_SUMMARY}",
            self.schema_version
        );
        self.validate_parts()
    }

    fn validate_parts(&self) -> anyhow::Result<()> {
        ensure!(
            !self.handoff_parts.is_empty(),
            "a served summary names its handoff parts"
        );
        let parts = &self.handoff_parts;
        let mut paths = std::collections::BTreeSet::new();
        for part in parts {
            let relative = Path::new(&part.path);
            ensure!(
                !part.path.is_empty()
                    && relative
                        .components()
                        .all(|component| matches!(component, Component::Normal(_))),
                "handoff part {:?} is not a path inside the parts directory",
                part.path
            );
            ensure!(
                part.sha256.len() == 64
                    && part
                        .sha256
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "handoff part {} has no lowercase hex SHA-256",
                part.path
            );
            ensure!(
                paths.insert(part.path.as_str()),
                "handoff part {} is named twice",
                part.path
            );
        }
        let rows: usize = parts.iter().map(|part| part.rows).sum();
        ensure!(
            rows == self.served_row_count,
            "the handoff parts hold {rows} rows, the summary promises {}",
            self.served_row_count
        );
        Ok(())
    }
}

/// One served row, as the tile bake reads it: the feature id, the tile properties, the geometry.
#[derive(Debug, Deserialize)]
pub struct ServedRow {
    pub feature_id: String,
    pub properties: BTreeMap<String, String>,
    pub geometry_wkb_hex: String,
    pub geometry_srid: i32,
}

/// The fixed-size stand-in for a feature id: the first 16 bytes of its SHA-256.
pub fn id_hash(id: &str) -> u128 {
    let digest = Sha256::digest(id.as_bytes());
    let mut first = [0_u8; 16];
    first.copy_from_slice(&digest[..16]);
    u128::from_be_bytes(first)
}

/// Every served feature id, as sorted distinct hashes: 16 bytes per feature.
#[derive(Debug)]
pub struct ServedIds {
    sorted: Vec<u128>,
}

impl ServedIds {
    /// Sorts the hashes; returns the first repeated one if a feature id was served twice.
    pub fn from_hashes(mut hashes: Vec<u128>) -> Result<Self, u128> {
        hashes.sort_unstable();
        if let Some(pair) = hashes.windows(2).find(|pair| pair[0] == pair[1]) {
            return Err(pair[0]);
        }
        Ok(Self { sorted: hashes })
    }

    pub(crate) fn len(&self) -> usize {
        self.sorted.len()
    }

    fn position(&self, hash: u128) -> Option<usize> {
        self.sorted.binary_search(&hash).ok()
    }
}

/// A reader that hashes every byte it hands on, so a part is checked in the same pass that reads it.
struct HashingReader<R> {
    inner: R,
    hasher: Sha256,
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.hasher.update(&buf[..read]);
        Ok(read)
    }
}

/// Calls `on_line` with every non-empty line of every part in the parts directory `handoff` and
/// where it came from, checking each part's row count and SHA-256 after reading it to its end.
fn for_each_handoff_line(
    summary: &ServedSummary,
    handoff: &Path,
    mut on_line: impl FnMut(&str, &dyn Fn() -> String) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    summary.handoff_parts.iter().try_for_each(|part| {
        let path = &handoff.join(&part.path);
        let file =
            File::open(path).with_context(|| format!("served handoff {}", path.display()))?;
        let mut reader = BufReader::with_capacity(
            1 << 20,
            HashingReader {
                inner: file,
                hasher: Sha256::new(),
            },
        );
        let mut line = String::new();
        let (mut number, mut rows) = (0_usize, 0_usize);
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 {
                break;
            }
            number += 1;
            if line.trim().is_empty() {
                continue;
            }
            rows += 1;
            on_line(line.trim_end_matches(['\n', '\r']), &|| {
                format!("served handoff {} line {number}", path.display())
            })?;
        }
        ensure!(
            rows == part.rows,
            "handoff part {} holds {rows} rows, the summary promises {}",
            part.path,
            part.rows
        );
        let sha256 = format!("{:x}", reader.into_inner().hasher.finalize());
        ensure!(
            sha256 == part.sha256,
            "handoff part {} hashes to {sha256}, the summary promises {}",
            part.path,
            part.sha256
        );
        Ok(())
    })
}

/// The served handoff, validated and turned into the GDAL input.
#[derive(Debug)]
pub struct PreparedHandoff<W> {
    pub csv: W,
    /// The tile properties: the feature id first, then every row property.
    pub columns: Vec<String>,
    pub ids: ServedIds,
}

/// One GDAL input line: `fields` each quoted (a quote doubled) by the `csv` crate, then `last` as it
/// is. The hex WKB, and the header's `geometry`, stay unquoted, so a line is the bytes the bakes wrote
/// before the crate: the partition digests hash the lines and do not change.
fn csv_line<'a>(fields: impl IntoIterator<Item = &'a str>, last: &str) -> anyhow::Result<String> {
    let mut writer = csv::WriterBuilder::new()
        .quote_style(csv::QuoteStyle::Always)
        .terminator(csv::Terminator::Any(b','))
        .from_writer(Vec::new());
    writer.write_record(fields)?;
    let mut line = String::from_utf8(writer.into_inner()?)?;
    line.push_str(last);
    Ok(line)
}

/// Streams the handoff once into `csv` — one CSV row per feature: id, properties, hex WKB —
/// refusing repeats, a CRS or a property set that differs between rows, a part whose bytes or
/// count differ from the summary, and a total the summary did not promise.
pub fn prepare_handoff<W: Write>(
    summary: &ServedSummary,
    handoff: &Path,
    mut csv: W,
) -> anyhow::Result<PreparedHandoff<W>> {
    let mut columns: Option<Vec<String>> = None;
    let mut hashes = Vec::with_capacity(summary.served_row_count);
    for_each_handoff_line(summary, handoff, |line, location| {
        let row: ServedRow = serde_json::from_str(line)
            .with_context(|| format!("{} is not a served row", location()))?;
        ensure!(
            row.geometry_srid == summary.geometry_srid,
            "served row {} is EPSG:{}, the snapshot EPSG:{}",
            row.feature_id,
            row.geometry_srid,
            summary.geometry_srid
        );
        ensure!(
            !row.geometry_wkb_hex.is_empty()
                && row.geometry_wkb_hex.bytes().all(|b| b.is_ascii_hexdigit()),
            "served row {} has no WKB",
            row.feature_id
        );
        ensure!(
            !row.feature_id.is_empty()
                && !row.properties.contains_key(&summary.feature_id_property),
            "served row {} is missing its id or repeats it as a property",
            row.feature_id
        );
        if let Some(first) = &columns {
            ensure!(
                first[1..].iter().eq(row.properties.keys()),
                "served row {} carries other properties than the first row",
                row.feature_id
            );
        } else {
            let names: Vec<String> = std::iter::once(summary.feature_id_property.clone())
                .chain(row.properties.keys().cloned())
                .collect();
            writeln!(
                csv,
                "{}",
                csv_line(names.iter().map(String::as_str), "geometry")?
            )?;
            columns = Some(names);
        }
        let columns = columns.as_deref().unwrap_or_default();
        let fields = std::iter::once(row.feature_id.as_str()).chain(
            columns[1..]
                .iter()
                .map(|name| row.properties.get(name).map_or("", String::as_str)),
        );
        writeln!(csv, "{}", csv_line(fields, &row.geometry_wkb_hex)?)?;
        hashes.push(id_hash(&row.feature_id));
        Ok(())
    })?;
    ensure!(
        hashes.len() == summary.served_row_count,
        "served handoff holds {} rows, the summary promised {}",
        hashes.len(),
        summary.served_row_count
    );
    let ids = match ServedIds::from_hashes(hashes) {
        Ok(ids) => ids,
        Err(repeated) => {
            let named = ids_with_hashes(summary, handoff, &[repeated])?;
            bail!("feature {named:?} is served twice");
        }
    };
    Ok(PreparedHandoff {
        csv,
        columns: columns.unwrap_or_default(),
        ids,
    })
}

/// Names the served ids whose hashes are given, by reading the handoff again. Used only to word a
/// refusal, so the gate itself never holds the id strings.
fn ids_with_hashes(
    summary: &ServedSummary,
    handoff: &Path,
    hashes: &[u128],
) -> anyhow::Result<Vec<String>> {
    #[derive(Deserialize)]
    struct IdOnly {
        feature_id: String,
    }
    let mut named = Vec::new();
    for_each_handoff_line(summary, handoff, |line, _| {
        if named.len() < NAMED_IDS {
            let row: IdOnly = serde_json::from_str(line)?;
            if hashes.contains(&id_hash(&row.feature_id)) && !named.contains(&row.feature_id) {
                named.push(row.feature_id);
            }
        }
        Ok(())
    })?;
    Ok(named)
}

/// What a step's environment sets.
struct Config {
    unit_key: String,
    work_root: PathBuf,
    tool_timeout: Duration,
    /// The address and the token of the store of the map's edits; none where the lane has no edits.
    edit_store: Option<(String, String)>,
}

/// The maxzoom tiles are drawn up to `render_max_zoom`, overzoomed, so one maxzoom
/// tile unit must be at most one pixel (of a 256-pixel tile) there: `2^detail >= 256 x
/// 2^(render_max_zoom - tile_max_zoom)`. The 2026-11-09 audit measured `complex` (z16 tiles drawn to
/// 22 at tippecanoe's default 12) off its Gold boundary by one unit, 4 px at zoom 22; a unit missing
/// from the contract's `maxzoom_detail` no longer bakes like that.
pub fn ensure_maxzoom_detail_reaches_render_max_zoom(
    layer: &ServedLayer,
    maxzoom_detail: Option<u8>,
) -> anyhow::Result<()> {
    let detail = maxzoom_detail.unwrap_or(DEFAULT_TILE_DETAIL);
    let drawn = &layer.drawn;
    let needed = 8 + drawn.render_max_zoom.saturating_sub(drawn.tile_max_zoom);
    ensure!(
        detail >= needed,
        "{} tiles end at z{} and are drawn to z{}: one unit at maxzoom detail {detail} is {} px there; the contract's maxzoom_detail must give it at least {needed}",
        layer.source_layer,
        drawn.tile_max_zoom,
        drawn.render_max_zoom,
        1_u32 << (needed - detail)
    );
    Ok(())
}

/// GDAL then tippecanoe in `work`: `served.csv` in, `unit.pmtiles` out.
async fn bake_unit(
    config: &Config,
    (images, unit): (&ImageSet, &Unit),
    work: &Path,
    columns: &[String],
    srid: i32,
) -> anyhow::Result<()> {
    let tool = |tool: Tool, args: &[OsString]| tool_command(tool, work, args);
    let gdal_banner = run_tool(
        tool(Tool::Ogr2ogr, &["--version".into()]),
        config.tool_timeout,
        "ogr2ogr --version",
    )
    .await?;
    ensure_banner("ogr2ogr", &gdal_banner, &images.gdal.version_banner)?;
    run_tool(
        tool(Tool::Ogr2ogr, &gdal_args(srid)),
        config.tool_timeout,
        "ogr2ogr",
    )
    .await?;
    // The GDAL input is no longer needed and is as large as the handoff.
    std::fs::remove_file(work.join("served.csv"))?;

    let banner = run_tool(
        tool(Tool::Tippecanoe, &["--version".into()]),
        config.tool_timeout,
        "tippecanoe --version",
    )
    .await?;
    ensure_banner("tippecanoe", &banner, &images.tippecanoe.version_banner)?;

    let tippecanoe = tippecanoe_args(unit, columns);
    run_tool(
        tool(Tool::Tippecanoe, &tippecanoe),
        config.tool_timeout,
        "tippecanoe",
    )
    .await?;
    // The GeoJSON sequence is the largest file in the work directory; the gate reads the archive.
    std::fs::remove_file(work.join("served.geojsons"))?;
    Ok(())
}

/// Tells the store of the map's edits that the map shows those up to `through` itself, so that they are laid over it no
/// more. `run` is the run that made the map: the store keeps it with the number.
async fn record_fold(config: &Config, through: u64, run: LaneRunId) -> anyhow::Result<()> {
    if through == 0 {
        return Ok(());
    }
    let (base_url, token) = config.edit_store.as_ref().with_context(|| {
        format!("the map folds edits through {through} but no edit store is configured")
    })?;
    let base_url = base_url.trim_end_matches('/');
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?
        .post(format!("{base_url}/folds/{}", config.unit_key))
        .bearer_auth(token)
        .json(&serde_json::json!({"folded_through_change_seq": through, "release_id": run}))
        .send()
        .await
        .context("edit store unreachable while recording the fold")?
        .error_for_status()
        .context("edit store refused the fold")?;
    Ok(())
}

#[cfg(test)]
#[path = "lakehouse_tile_bake_tests.rs"]
mod tests;
