//! What decides a baked tile's bytes besides its rows: GDAL's and tippecanoe's arguments and the
//! versions they run in. An archive on R2 is named after its rows and this recipe, and a merge takes
//! only archives of one recipe. This file is part of the tile lanes' prefix shape
//! (`tile_lane.PARTITION_SHAPE`), so a release that changes an argument bakes every prefix again.

use std::ffi::OsString;

use sha2::{Digest as _, Sha256};

use super::{
    min_zoom::{self, FeatureMinZoom, LowZoomGeneralization},
    Config, ImageSet, ServedLayer,
};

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
pub fn tippecanoe_args(
    layer: &ServedLayer,
    columns: &[String],
    maxzoom_detail: Option<u8>,
    feature_min_zoom: Option<&FeatureMinZoom>,
    low_zoom_generalization: Option<&LowZoomGeneralization>,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-o".to_owned(),
        "/w/unit.pmtiles".to_owned(),
        "-t".to_owned(),
        "/w/tmp".to_owned(),
        "-P".to_owned(),
        "-l".to_owned(),
        layer.source_layer.clone(),
        "-Z".to_owned(),
        layer.tile_min_zoom.to_string(),
        "-z".to_owned(),
        layer.tile_max_zoom.to_string(),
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
    if let Some(detail) = maxzoom_detail {
        args.push(format!("--full-detail={detail}").into());
    }
    if let Some(generalization) = low_zoom_generalization {
        args.extend(generalization.args().map(OsString::from));
    }
    if let Some(filter) =
        min_zoom::feature_filter(layer, columns, feature_min_zoom, low_zoom_generalization)
    {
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

/// Everything besides the rows that decides a baked tile's bytes: the tippecanoe
/// version, not the release's image ID, which every release build changes while the pinned source
/// commit (and so the bytes it bakes) stays the same.
pub(super) fn bake_inputs(
    images: &ImageSet,
    srid: i32,
    layer: &ServedLayer,
    columns: &[String],
    config: &Config,
) -> String {
    let args = tippecanoe_args(
        layer,
        columns,
        config.maxzoom_detail,
        config.feature_min_zoom.as_ref(),
        config.low_zoom_generalization.as_ref(),
    );
    let banner = &images.tippecanoe.version_banner;
    format!("{:?}", (&images.gdal.image, banner, gdal_args(srid), args))
}

/// The recipe a release records (`vector_tile_release.bake_inputs_sha256`): the SHA-256 of
/// `bake_inputs`, the digest the feature indexes are already named by.
pub(super) fn recipe_digest(inputs: &str) -> String {
    format!("{:x}", Sha256::digest(inputs.as_bytes()))
}
