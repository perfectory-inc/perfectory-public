//! Bakes a polygon unit's static PMTiles release from its served rows and folds the admin edits they
//! contain, at any size up to a national parcel layer. The steps are the tile lanes' assets
//! ([`assets`]); this module holds what they share.
//!
//! The input is a prefix's handoff: the served rows — Silver with every ledgered edit applied, as
//! feature id + tile properties + WKB in the unit's Silver CRS, in create-only JSONL parts — and a
//! summary naming the snapshot, the CRS, the last edit it includes and each part with its row count and
//! SHA-256. The bake is unit-agnostic: it carries exactly the properties the rows carry.
//!
//! GDAL repairs and reprojects the rows (`-makevalid`), tippecanoe tiles them, both the versions
//! `config/tile-bake-containers.contract.json` pins. No `PostGIS` is read or written, and a failure
//! before the promotion changes nothing that is served.

use std::ffi::OsString;
use std::fs::File;
use std::io::{BufRead as _, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, ensure, Context as _};
use catalog_application::ports::{
    PromoteTileLayerStaticCommand, RecordVectorTileBuildResultCommand,
    RuntimeManifestPublicationCapability, StartLakehouseBakeCommand,
};
use catalog_application::{PromoteTileLayerStatic, VectorTileBuildLifecycle};
use catalog_domain::{
    static_file_asset_id_for_build, static_release_id_for_build, static_release_martin_source_id,
    static_release_pmtiles_object_key, BuildEvidenceDigest, CanonicalIcebergSnapshotId,
    PmtilesChecksum, RuntimeTilesUrlTemplate, ServingGeneration, ValidatedPmtilesArtifact,
    VectorTileBuildOutcome,
};
use catalog_infrastructure::{PgCatalogUnitOfWork, RELEASE_IS_LAKEHOUSE_MADE_SQL};
use foundation_outbox::object_storage::R2ObjectStorage;
use foundation_shared_kernel::ids::{StaffId, VectorTileBuildJobId, VectorTileReleaseId};
use foundation_shared_kernel::settings::{self, Database};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use sqlx::{PgPool, Row as _};
use uuid::Uuid;

use crate::tile_derivative_object_storage::{
    create_only_upload_and_rehash, TileDerivativeR2Config,
};

#[path = "pmtiles_feature_ids.rs"]
mod pmtiles_feature_ids;
#[path = "pmtiles_merge.rs"]
mod pmtiles_merge;
#[path = "subpixel.rs"]
mod subpixel;
#[path = "tile_equivalence.rs"]
mod tile_equivalence;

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
#[path = "lakehouse_tile_bake_upload.rs"]
mod upload;

use gate::classify_missing;
use gate::{gate_archive, IdGate, Missing, ServedLayer};
use min_zoom::{FeatureMinZoom, LowZoomGeneralization};
use recipe::tippecanoe_args;
use recipe::{bake_inputs, gdal_args, recipe_digest};
use tile_equivalence::{ActiveOrigin, SampleCollector, SampleContract};
use tools::run_tool;
use tools::{ensure_banner, tool_command, Tool};
use upload::{compared_with, publish};

const PREFIX: &str = "FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE";
const CONTRACT_JSON: &str = include_str!("../../../../config/tile-bake-containers.contract.json");
/// The one served-summary schema: the handoff is create-only JSONL parts the summary names.
const SERVED_SUMMARY: &str = "foundation-platform.polygon_served_gold.v2";
/// The unit whose bake binds the Silver snapshot it read; the ledger asks it of this
/// unit (`guard_vector_tile_lakehouse_bake_build`) and of no other.
const SILVER_BOUND_UNIT: &str = "parcels";
/// The Silver CRSs a served snapshot may arrive in; GDAL reprojects either to EPSG:4326.
const SERVED_SRIDS: [i32; 2] = [4326, 5186];
const MAP_EDIT_GATEWAY_BASE_URL_ENV: &str =
    foundation_shared_kernel::settings::names::MAP_EDIT_GATEWAY_BASE_URL;
const MAP_EDIT_WRITE_TOKEN_ENV: &str =
    foundation_shared_kernel::settings::names::MAP_EDIT_WRITE_TOKEN;
/// tippecanoe's tile detail when `--full-detail` is not given: an extent of 4096.
const DEFAULT_TILE_DETAIL: u8 = 12;
/// How many ids a gate failure names; the counts are always complete.
const NAMED_IDS: usize = 5;
/// The most missing ids the gate reads geometry for; 202609 at detail 12 missed 542.
const MAX_CLASSIFIED_MISSING: usize = 100_000;
/// Range size for reading the active archive: one directory or a few tiles per request.
const EQUIVALENCE_READ_CHUNK_BYTES: usize = 256 * 1024;

/// `config/tile-bake-containers.contract.json`: the pinned tools and how each unit is baked.
#[derive(Debug, Deserialize)]
pub struct BakeContract {
    images: ImageSet,
    /// Tippecanoe's `--full-detail` (maxzoom tile extent `2^detail`) for a unit
    /// whose features its default 12 drops; a unit not listed keeps the default.
    #[serde(default)]
    pub maxzoom_detail: std::collections::BTreeMap<String, u8>,
    /// A unit listed here starts some features at a deeper zoom, by a property.
    #[serde(default)]
    pub feature_min_zoom: std::collections::BTreeMap<String, FeatureMinZoom>,
    /// W42: a unit listed here carries fewer properties and merged, simplified features below its
    /// maxzoom.
    #[serde(default)]
    pub low_zoom_generalization: std::collections::BTreeMap<String, LowZoomGeneralization>,
    /// W42: a unit listed here is refused when any stored (compressed) tile exceeds these bytes.
    #[serde(default)]
    pub tile_bytes_budget: std::collections::BTreeMap<String, u64>,
    /// The zoom a unit listed here is cut to, in place of the active release's;
    /// the release the bake promotes carries it.
    #[serde(default)]
    pub tile_max_zoom: std::collections::BTreeMap<String, u8>,
}

#[derive(Debug, Deserialize)]
struct ImageSet {
    gdal: Image,
    tippecanoe: Image,
}

#[derive(Debug, Deserialize)]
pub struct Image {
    image: String,
    #[serde(default)]
    version_banner: Option<String>,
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
            contract.tile_bytes_budget.values().all(|bytes| *bytes > 0),
            "a tile_bytes_budget is positive"
        );
        min_zoom::validate_tile_max_zoom(&contract)?;
        Ok(contract)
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
    /// The Silver snapshot the rows were read from: named by the parcels summary only.
    #[serde(default)]
    pub source_snapshot_id: Option<String>,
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
        match (
            self.unit == SILVER_BOUND_UNIT,
            self.source_snapshot_id.as_deref(),
        ) {
            (true, Some(id)) => ensure!(
                !id.is_empty(),
                "the {SILVER_BOUND_UNIT} summary names the Silver source snapshot it read"
            ),
            (true, None) => {
                bail!("the {SILVER_BOUND_UNIT} summary names the Silver source snapshot it read")
            }
            (false, None) => {}
            (false, Some(_)) => bail!(
                "only the {SILVER_BOUND_UNIT} summary names a Silver source snapshot, not {}'s",
                self.unit
            ),
        }
        self.validate_parts()
    }

    /// The Silver snapshot this bake binds: the parcels summary's, none for another unit.
    pub fn bound_silver_snapshot(&self) -> Option<&str> {
        self.source_snapshot_id.as_deref()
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
    pub properties: std::collections::BTreeMap<String, String>,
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

    /// Whether `id` is served (whether the new edition holds it anywhere).
    pub(crate) fn contains(&self, id: &str) -> bool {
        self.position(id_hash(id)).is_some()
    }

    /// Evidence: the SHA-256 of the sorted id hashes.
    pub fn digest(&self) -> String {
        let mut hasher = Sha256::new();
        for hash in &self.sorted {
            hasher.update(hash.to_be_bytes());
        }
        format!("{:x}", hasher.finalize())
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

struct Config {
    unit_key: String,
    served_handoff: PathBuf,
    work_root: PathBuf,
    public_tiles_base_url: String,
    operator_staff_id: StaffId,
    build_idempotency_key: String,
    promote_idempotency_key: String,
    tool_timeout: Duration,
    edit_store: Option<(String, String)>,
    /// The contract's maxzoom detail for this unit, if it sets one.
    maxzoom_detail: Option<u8>,
    /// The contract's per-feature first zooms for this unit, if it sets them.
    feature_min_zoom: Option<FeatureMinZoom>,
    /// W42: the contract's below-maxzoom generalization for this unit, if it sets one.
    low_zoom_generalization: Option<LowZoomGeneralization>,
    /// W42: the contract's largest stored tile for this unit, if it sets one.
    tile_bytes_budget: Option<u64>,
    /// The contract's maxzoom for this unit, if it sets one.
    tile_max_zoom: Option<u8>,
}

struct ActiveStatic {
    release_id: VectorTileReleaseId,
    /// The tile zooms the active release is cut at; `layer` carries the ones this bake cuts.
    served_tile_zoom: (u8, u8),
    origin: ActiveOrigin,
    pmtiles_object_key: String,
    serving_generation: ServingGeneration,
    snapshot: String,
    /// The recipe digest the release was baked under (`recipe_digest`); `None` before it was recorded.
    recipe: Option<String>,
    layer: ServedLayer,
}

impl ActiveStatic {
    /// The tiles already show `snapshot` only when they were also baked by `recipe`;
    /// a recipe change (images, tippecanoe, arguments) rebakes the snapshot they serve.
    fn shows(&self, snapshot: &str, recipe: &str) -> bool {
        self.snapshot == snapshot && self.recipe.as_deref() == Some(recipe)
    }
}

/// The active release, with `layer` the one the bake produces: the served layer, cut to the
/// contract's `tile_max_zoom` when it sets one.
async fn read_active_static(pool: &PgPool, config: &Config) -> anyhow::Result<ActiveStatic> {
    let unit_key = config.unit_key.as_str();
    let row = sqlx::query(&format!(
        "SELECT unit.active_release_id, unit.serving_generation, release.source_kind,
                release.canonical_iceberg_snapshot_id, release.pmtiles_object_key,
                release.bake_inputs_sha256,
                {RELEASE_IS_LAKEHOUSE_MADE_SQL} AS produced_by_lakehouse_bake,
                layer.source_layer, layer.feature_id_property,
                layer.tile_min_zoom, layer.tile_max_zoom, layer.render_max_zoom,
                layer.feature_filter_properties
         FROM catalog.vector_tile_publication_unit AS unit
         JOIN catalog.vector_tile_release AS release ON release.id = unit.active_release_id
         JOIN catalog.vector_tile_release_layer AS layer ON layer.release_id = release.id
         WHERE unit.unit_key = $1"
    ))
    .bind(unit_key)
    .fetch_all(pool)
    .await?;
    ensure!(
        row.len() == 1,
        "the active {unit_key} release must have exactly one layer, has {}",
        row.len()
    );
    let row = &row[0];
    let kind: String = row.try_get("source_kind")?;
    ensure!(
        kind == "static_pmtiles",
        "the active {unit_key} release is {kind}; a lakehouse bake replaces a static one"
    );
    let filters: Value = row.try_get("feature_filter_properties")?;
    let feature_id_property: String = row.try_get("feature_id_property")?;
    let mut properties = vec![feature_id_property.clone()];
    properties.extend(
        filters
            .as_object()
            .map(|map| map.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default(),
    );
    let tile_min_zoom = u8::try_from(row.try_get::<i16, _>("tile_min_zoom")?)?;
    let served_max_zoom = u8::try_from(row.try_get::<i16, _>("tile_max_zoom")?)?;
    let render_max_zoom = u8::try_from(row.try_get::<i16, _>("render_max_zoom")?)?;
    let tile_max_zoom = config.tile_max_zoom.unwrap_or(served_max_zoom);
    ensure!(
        (tile_min_zoom..=render_max_zoom).contains(&tile_max_zoom),
        "{unit_key} cannot be cut to z{tile_max_zoom}: its tiles start at z{tile_min_zoom} and are drawn to z{render_max_zoom}"
    );
    let layer = ServedLayer {
        source_layer: row.try_get("source_layer")?,
        feature_id_property,
        tile_min_zoom,
        tile_max_zoom,
        render_max_zoom,
        properties,
    };
    if let Some(min_zoom) = &config.feature_min_zoom {
        min_zoom.validate_for(unit_key, &layer)?;
    }
    if let Some(generalization) = &config.low_zoom_generalization {
        generalization.validate_for(unit_key, &layer)?;
    }
    Ok(ActiveStatic {
        release_id: VectorTileReleaseId::new(row.try_get("active_release_id")?),
        served_tile_zoom: (tile_min_zoom, served_max_zoom),
        origin: if row.try_get("produced_by_lakehouse_bake")? {
            ActiveOrigin::LakehouseBake
        } else {
            ActiveOrigin::OtherOven
        },
        pmtiles_object_key: row
            .try_get::<Option<String>, _>("pmtiles_object_key")?
            .context("the active static release names no PMTiles object")?,
        serving_generation: ServingGeneration::new(u64::try_from(
            row.try_get::<i64, _>("serving_generation")?,
        )?)
        .map_err(anyhow::Error::msg)?,
        snapshot: row.try_get("canonical_iceberg_snapshot_id")?,
        recipe: row.try_get("bake_inputs_sha256")?,
        layer,
    })
}

/// Nothing to bake, said on the line the job reads its outcome from.
fn unchanged(unit: &str, snapshot: &str) {
    println!("lakehouse-tile-bake-unchanged unit={unit} gold_snapshot={snapshot} reason=\"the tiles already show this snapshot under this bake recipe\"");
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
    let needed = 8 + layer.render_max_zoom.saturating_sub(layer.tile_max_zoom);
    ensure!(
        detail >= needed,
        "{} tiles end at z{} and are drawn to z{}: one unit at maxzoom detail {detail} is {} px there;          the contract's maxzoom_detail must give it at least {needed}",
        layer.source_layer,
        layer.tile_max_zoom,
        layer.render_max_zoom,
        1_u32 << (needed - detail)
    );
    Ok(())
}

/// GDAL then tippecanoe in `work`: `served.csv` in, `unit.pmtiles` out.
async fn bake_unit(
    config: &Config,
    images: &ImageSet,
    work: &Path,
    columns: &[String],
    srid: i32,
    layer: &ServedLayer,
) -> anyhow::Result<()> {
    ensure_maxzoom_detail_reaches_render_max_zoom(layer, config.maxzoom_detail)?;
    let tool = |tool: Tool, args: &[OsString]| tool_command(tool, work, args);
    let gdal_banner = run_tool(
        tool(Tool::Ogr2ogr, &["--version".into()]),
        config.tool_timeout,
        "ogr2ogr --version",
    )
    .await?;
    ensure_banner(
        "ogr2ogr",
        &gdal_banner,
        images.gdal.version_banner.as_deref(),
    )?;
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
    ensure_banner(
        "tippecanoe",
        &banner,
        images.tippecanoe.version_banner.as_deref(),
    )?;

    let tippecanoe = tippecanoe_args(
        layer,
        columns,
        config.maxzoom_detail,
        config.feature_min_zoom.as_ref(),
        config.low_zoom_generalization.as_ref(),
    );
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

async fn record_fold(
    config: &Config,
    through: u64,
    release_id: VectorTileReleaseId,
) -> anyhow::Result<()> {
    let Some((base_url, token)) = &config.edit_store else {
        ensure!(
            through == 0,
            "the snapshot folds edits through {through} but no edit store is configured"
        );
        return Ok(());
    };
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?
        .post(format!("{}/folds/{}", base_url.trim_end_matches('/'), config.unit_key))
        .bearer_auth(token)
        .json(&serde_json::json!({"folded_through_change_seq": through, "release_id": release_id.to_string()}))
        .send()
        .await
        .context("edit store unreachable while recording the fold")?
        .error_for_status()
        .context("edit store refused the fold")?;
    Ok(())
}

/// The contract's settings for the configured unit (its pinned images and what it says of the unit).
fn with_contract(mut config: Config) -> anyhow::Result<(Config, BakeContract)> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    config.maxzoom_detail = contract.maxzoom_detail.get(&config.unit_key).copied();
    config.feature_min_zoom = contract.feature_min_zoom.get(&config.unit_key).cloned();
    config.low_zoom_generalization = contract
        .low_zoom_generalization
        .get(&config.unit_key)
        .cloned();
    config.tile_bytes_budget = contract.tile_bytes_budget.get(&config.unit_key).copied();
    config.tile_max_zoom = contract.tile_max_zoom.get(&config.unit_key).copied();
    Ok((config, contract))
}

#[cfg(test)]
#[path = "lakehouse_tile_bake_tests.rs"]
mod tests;
