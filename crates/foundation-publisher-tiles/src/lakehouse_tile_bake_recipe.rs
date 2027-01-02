//! What decides a baked tile's bytes besides its rows: GDAL's and tippecanoe's arguments and the
//! versions they run in. An archive is listed with the fingerprint of its rows and of this recipe, and none is baked
//! again of the same. This file is part of the tile lanes' prefix shape
//! (`tile_lane.PARTITION_SHAPE`), so a release that changes an argument asks every prefix again.

use std::ffi::OsString;
use std::fs::File;
use std::path::Path;

use anyhow::Context as _;
use sha2::{Digest as _, Sha256};

use super::{min_zoom, ImageSet, Unit};

/// GDAL's arguments after the image: the served CSV, in `EPSG:{srid}`, repaired and reprojected into
/// the GeoJSON sequence tippecanoe reads.
pub(super) fn gdal_args(srid: i32) -> Vec<OsString> {
    let source_srs = format!("EPSG:{srid}");
    [
        "-f",
        "GeoJSONSeq",
        "/w/served.geojsons",
        "/w/served.csv",
        "-oo",
        "GEOM_POSSIBLE_NAMES=geometry",
        "-oo",
        "KEEP_GEOM_COLUMNS=NO",
        "-s_srs",
        source_srs.as_str(),
        "-t_srs",
        "EPSG:4326",
        "-makevalid",
        "-nlt",
        "PROMOTE_TO_MULTI",
        "-lco",
        "RS=NO",
        "-lco",
        "COORDINATE_PRECISION=7",
    ]
    .map(OsString::from)
    .into()
}

/// tippecanoe's arguments after the image: the flags measured on the Seoul pilot,
/// plus `-t` so its temporary files stay on the work disk and `-P` because the GeoJSON sequence
/// has one feature per line.
pub fn tippecanoe_args(unit: &Unit, columns: &[String]) -> Vec<OsString> {
    let layer = &unit.layer;
    let mut args: Vec<OsString> = [
        "-o".to_owned(),
        "/w/unit.pmtiles".to_owned(),
        "-t".to_owned(),
        "/w/tmp".to_owned(),
        "-P".to_owned(),
        "-l".to_owned(),
        layer.source_layer.clone(),
        "-Z".to_owned(),
        layer.drawn.tile_min_zoom.to_string(),
        "-z".to_owned(),
        layer.drawn.tile_max_zoom.to_string(),
        "--no-feature-limit".to_owned(),
        "--no-tile-size-limit".to_owned(),
        "--no-tiny-polygon-reduction".to_owned(),
        // The documented successor of --detect-shared-borders: on 대전's 291,647 parcels every zoom came
        // out 1 to 4% smaller, with no gap over a pixel and no parcel missing at z17 (2026-12-22).
        "--no-simplification-of-shared-nodes".to_owned(),
        "--force".to_owned(),
        "--quiet".to_owned(),
    ]
    .map(OsString::from)
    .into();
    if let Some(detail) = unit.maxzoom_detail {
        args.push(format!("--full-detail={detail}").into());
    }
    if let Some(generalization) = &unit.low_zoom_generalization {
        args.extend(generalization.args().map(OsString::from));
    }
    if let Some(filter) = min_zoom::feature_filter(
        layer,
        columns,
        unit.feature_min_zoom.as_ref(),
        unit.low_zoom_generalization.as_ref(),
    ) {
        args.push("-j".into());
        args.push(filter.into());
    }
    for property in columns {
        args.push("-y".into());
        args.push(property.into());
    }
    args.push("/w/served.geojsons".into());
    args
}

/// Everything besides the rows that decides a baked tile's bytes: the tools by what they call themselves, not by the
/// image they come in, which another build of the same tools names anew.
pub(super) fn bake_inputs(images: &ImageSet, srid: i32, unit: &Unit, columns: &[String]) -> String {
    let tools = (
        &images.gdal.version_banner,
        &images.tippecanoe.version_banner,
    );
    let args = (gdal_args(srid), tippecanoe_args(unit, columns));
    format!("{:?}", (tools, args))
}

/// The fingerprint of an archive baked of the rows in `csv` under `recipe`.
pub(super) fn made_of(csv: &Path, recipe: &str) -> anyhow::Result<String> {
    let mut hash = Sha256::new();
    hash.update(recipe);
    hash.update([0]);
    let mut rows = File::open(csv).with_context(|| format!("{}", csv.display()))?;
    std::io::copy(&mut rows, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}
