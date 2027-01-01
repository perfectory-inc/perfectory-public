//! The industrial-complex boundary Silver rows, from the provider's Bronze ZIP.
//!
//! The zip holds an ESRI shapefile: `DAM_DAN.shp` carries the polygons, `DAM_DAN.dbf` carries one
//! attribute row per polygon in the same order, `DAM_DAN.prj` declares the CRS, and `DAM_DAN.cpg`
//! declares the attribute encoding. Only `DAN_ID` is read, in ASCII: the official industrial-complex
//! code and the join key. `DANJI_TYPE` is the *complex* kind, which
//! `silver.industrial_complex.complex_kind_raw` already carries, not the row's `boundary_kind`.
//!
//! The CRS is checked rather than assumed. The rows declare `geometry_srid = 5186`,
//! so a `.prj` that stops saying Korea 2000 Central Belt 2010 has to stop the run: relabelling a
//! different projection as 5186 produces coordinates nothing downstream can detect as wrong.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read as _,
    path::Path,
};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use lakehouse_application::{
    build_industrial_complex_boundary_silver_handoff,
    normalize_industrial_complex_boundary_silver_rows, IndustrialComplexBoundarySilverRowsInput,
    IndustrialComplexBoundarySource, BOUNDARY_KIND_OFFICIAL, INDUSTRIAL_COMPLEX_BOUNDARY_SRID,
};
use zip::ZipArchive;

use crate::{dbase_table::DbaseTable, shapefile_polygon_reader::read_shapefile_polygons};

const DEFAULT_SOURCE_SLUG: &str = "vworldkr__industrial_complex_boundary";

/// Attribute column carrying the official industrial-complex code.
const COMPLEX_CODE_COLUMN: &str = "DAN_ID";

/// Projected coordinate system name the boundary source declares in its `.prj`.
const EXPECTED_PROJECTION_NAME: &str = "Korea_2000_Korea_Central_Belt_2010";

/// What one run read and what it could not turn into a row.
pub(crate) struct BoundarySilverExportReport {
    pub(crate) shapefile_record_count: usize,
    /// Records whose shape type is the shapefile null shape: present, but drawing nothing.
    pub(crate) null_shape_count: usize,
    /// Records that carry geometry this normalizer refused, with the reason.
    pub(crate) skipped: Vec<(String, String)>,
}

/// The Silver handoff of the boundary ZIP at `object_path` (Bronze key `bronze_object_key`): its rows
/// with `complex_id` and `sido_code` left for the writer's join, and what the read counted. The
/// AWS lane (`industrial_complex_boundary_load`) reads a ZIP through it.
///
/// # Errors
/// The ZIP is not the expected shapefile, its CRS is not Korea 2000 Central Belt 2010, or no record
/// becomes a row.
pub(crate) fn boundary_handoff(
    object_path: &Path,
    bronze_object_key: String,
    source_snapshot_id: String,
    valid_from_utc: Option<DateTime<Utc>>,
) -> anyhow::Result<(
    lakehouse_application::IndustrialComplexBoundarySilverHandoff,
    BoundarySilverExportReport,
)> {
    let shapefile = read_shapefile_from_bronze_zip(object_path)?;
    ensure_expected_projection(&shapefile.projection, &bronze_object_key)?;

    let boundaries = join_geometry_to_attributes(&shapefile)?;
    let now = Utc::now();
    let valid_from_utc = valid_from_utc.unwrap_or(now);

    let mut rows = Vec::with_capacity(boundaries.rows.len());
    let mut skipped = Vec::new();
    for boundary in boundaries.rows {
        let source = [IndustrialComplexBoundarySource {
            official_complex_code: boundary.official_complex_code.clone(),
            geometry: boundary.geometry,
        }];
        // One record at a time, so a shape the normalizer refuses is a counted drop rather than a
        // run that loses the other 1,362 with it.
        match normalize_industrial_complex_boundary_silver_rows(
            &IndustrialComplexBoundarySilverRowsInput {
                boundaries: &source,
                source_record_id: bronze_object_key.as_str(),
                source_snapshot_id: source_snapshot_id.as_str(),
                valid_from_utc,
                ingested_at_utc: now,
            },
        ) {
            Ok(normalized) => rows.extend(normalized),
            Err(error) => skipped.push((boundary.official_complex_code, error.to_string())),
        }
    }

    ensure!(
        !rows.is_empty(),
        "the boundary source produced no rows at all; {} records were read",
        shapefile.records.len()
    );
    let handoff = build_industrial_complex_boundary_silver_handoff(&rows)
        .context("failed to build the industrial-complex boundary Silver handoff")?;

    let report = BoundarySilverExportReport {
        shapefile_record_count: shapefile.records.len(),
        null_shape_count: boundaries.null_shape_count,
        skipped,
    };
    Ok((handoff, report))
}

/// What the three shapefile members this command reads jointly say.
struct ShapefileBundle {
    attributes: Vec<u8>,
    projection: String,
    records: Vec<crate::shapefile_polygon_reader::ShapefilePolygonRecord>,
}

/// One boundary as the shapefile and its attribute table jointly state it.
struct JoinedBoundary {
    official_complex_code: String,
    geometry: lakehouse_application::ParsedPolygonalGeometry,
}

struct JoinedBoundaries {
    rows: Vec<JoinedBoundary>,
    null_shape_count: usize,
}

fn read_shapefile_from_bronze_zip(object_path: &Path) -> anyhow::Result<ShapefileBundle> {
    let file = fs::File::open(object_path).with_context(|| {
        format!(
            "failed to open industrial-complex boundary Bronze zip {}",
            object_path.display()
        )
    })?;
    let mut archive = ZipArchive::new(file).with_context(|| {
        format!(
            "failed to read industrial-complex boundary Bronze zip {}",
            object_path.display()
        )
    })?;

    let mut names_by_extension = BTreeMap::<String, Vec<(usize, String)>>::new();
    for index in 0..archive.len() {
        let entry = archive
            .by_index_raw(index)
            .with_context(|| format!("failed to inspect zip entry {index}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .with_context(|| format!("failed to decode the name of zip entry {index}"))?
            .into_owned();
        let Some(extension) = name.rsplit('.').next().map(str::to_ascii_lowercase) else {
            continue;
        };
        names_by_extension
            .entry(extension)
            .or_default()
            .push((index, name));
    }

    let geometry_index = single_entry(&names_by_extension, "shp")?;
    let attribute_index = single_entry(&names_by_extension, "dbf")?;
    let projection_index = single_entry(&names_by_extension, "prj")?;
    let geometry = read_zip_entry(&mut archive, geometry_index)?;
    let attributes = read_zip_entry(&mut archive, attribute_index)?;
    let projection_bytes = read_zip_entry(&mut archive, projection_index)?;
    let projection = String::from_utf8(projection_bytes)
        .context("the shapefile projection sidecar is not UTF-8")?;

    let records = read_shapefile_polygons(&geometry)
        .with_context(|| format!("failed to read the polygons in {}", object_path.display()))?;
    Ok(ShapefileBundle {
        attributes,
        projection,
        records,
    })
}

fn single_entry(
    names_by_extension: &BTreeMap<String, Vec<(usize, String)>>,
    extension: &str,
) -> anyhow::Result<usize> {
    let entries = names_by_extension
        .get(extension)
        .with_context(|| format!("the boundary Bronze zip holds no .{extension} member"))?;
    let [(index, _)] = entries.as_slice() else {
        let names = entries
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        bail!("the boundary Bronze zip holds {} .{extension} members ({names}); the snapshot is ambiguous", entries.len());
    };
    Ok(*index)
}

fn read_zip_entry(archive: &mut ZipArchive<fs::File>, index: usize) -> anyhow::Result<Vec<u8>> {
    let mut entry = archive
        .by_index(index)
        .with_context(|| format!("failed to open zip entry {index}"))?;
    let mut bytes = Vec::new();
    entry
        .read_to_end(&mut bytes)
        .with_context(|| format!("failed to read zip entry {index}"))?;
    Ok(bytes)
}

/// Refuses a source whose declared projection is not the one the rows claim.
fn ensure_expected_projection(projection: &str, bronze_object_key: &str) -> anyhow::Result<()> {
    ensure!(
        projection.contains(EXPECTED_PROJECTION_NAME),
        "{bronze_object_key} declares a projection that is not {EXPECTED_PROJECTION_NAME}, so its \
         coordinates are not EPSG:{INDUSTRIAL_COMPLEX_BOUNDARY_SRID}; loading them under that srid \
         would misplace every complex. The .prj says: {projection}"
    );
    Ok(())
}

/// Joins polygons to attributes by position, which is how a shapefile relates its two files.
fn join_geometry_to_attributes(shapefile: &ShapefileBundle) -> anyhow::Result<JoinedBoundaries> {
    let table = DbaseTable::open(&shapefile.attributes)
        .context("the boundary attribute table is unreadable")?;
    ensure!(
        table.record_count() == shapefile.records.len(),
        "the boundary shapefile holds {} records but its attribute table declares {}; the two are \
         joined by position and cannot be joined at all when they disagree",
        shapefile.records.len(),
        table.record_count()
    );
    let code_field = table.field(COMPLEX_CODE_COLUMN).with_context(|| {
        format!(
            "the boundary attribute table has no {COMPLEX_CODE_COLUMN} column; columns present: {}",
            table
                .fields()
                .iter()
                .map(|field| field.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;

    let mut rows = Vec::with_capacity(shapefile.records.len());
    let mut null_shape_count = 0_usize;
    let mut seen = BTreeSet::<String>::new();
    for (index, record) in shapefile.records.iter().enumerate() {
        let Some(attributes) = table.record(index)? else {
            bail!(
                "attribute record {index} is marked deleted while its polygon is not; the two \
                 files no longer line up by position"
            );
        };
        let official_complex_code =
            ascii_cell(attributes.raw(code_field), COMPLEX_CODE_COLUMN, index)?;
        ensure!(
            !official_complex_code.is_empty(),
            "attribute record {index} has an empty {COMPLEX_CODE_COLUMN}, so its polygon names no \
             complex"
        );
        ensure!(
            seen.insert(official_complex_code.clone()),
            "{COMPLEX_CODE_COLUMN} {official_complex_code} appears twice; the contract allows at \
             most one active {BOUNDARY_KIND_OFFICIAL} boundary per complex"
        );
        let Some(geometry) = record.geometry.clone() else {
            null_shape_count += 1;
            continue;
        };
        rows.push(JoinedBoundary {
            official_complex_code,
            geometry,
        });
    }
    Ok(JoinedBoundaries {
        rows,
        null_shape_count,
    })
}

/// Reads one attribute cell as trimmed ASCII.
///
/// The attribute table is EUC-KR, which its `.cpg` declares, but both columns this command reads
/// are codes. A non-ASCII byte in one of them means the column is not what this command thinks it
/// is, and guessing an encoding for it would turn that into a silently wrong complex code.
fn ascii_cell(raw: Option<&[u8]>, column: &str, index: usize) -> anyhow::Result<String> {
    let raw = raw
        .with_context(|| format!("attribute record {index} is shorter than its {column} column"))?;
    let text = std::str::from_utf8(raw)
        .with_context(|| format!("attribute record {index} {column} is not ASCII"))?;
    ensure!(
        text.is_ascii(),
        "attribute record {index} {column} is not ASCII"
    );
    Ok(text.trim().to_owned())
}

pub(crate) fn default_source_snapshot_id(object_path: &Path) -> String {
    let stem = object_path.file_stem().map_or_else(
        || "unknown".to_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    format!("{DEFAULT_SOURCE_SLUG}-{stem}")
}

#[cfg(test)]
mod tests;
