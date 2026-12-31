use serde_json::{json, Value};

use super::gate::Missing;
use super::pmtiles_feature_ids::tests::{archive, tile, written};
use super::*;

fn summary(rows: usize) -> ServedSummary {
    serde_json::from_value(json!({
        "schema_version": SERVED_SUMMARY,
        "handoff_parts": [{"path": "part-00000.jsonl", "rows": rows, "sha256": "0".repeat(64)}],
        "unit": "complex",
        "feature_id_property": "complex_id",
        "geometry_srid": 5186,
        "canonical_iceberg_snapshot_id": "841361364657368625",
        "edits_through_change_seq": 2,
        "served_row_count": rows,
        "status": "ready",
    }))
    .unwrap_or_else(|error| panic!("summary fixture: {error}"))
}

/// Writes `text` as the one part of a fresh parts directory and names it in `summary`, with the
/// row count the summary promises.
pub(crate) fn one_part(
    text: &str,
    summary: &mut ServedSummary,
) -> anyhow::Result<tempfile::TempDir> {
    let directory = tempfile::tempdir()?;
    std::fs::write(directory.path().join("part-00000.jsonl"), text)?;
    summary.handoff_parts = vec![HandoffPart {
        path: "part-00000.jsonl".to_owned(),
        rows: summary.served_row_count,
        sha256: format!("{:x}", Sha256::digest(text.as_bytes())),
    }];
    Ok(directory)
}

fn line(id: &str, code: &str) -> String {
    json!({
        "feature_id": id, "properties": {"official_complex_code": code},
        "geometry_wkb_hex": "0106000000", "geometry_srid": 5186, "origin": "source"
    })
    .to_string()
}

/// Streams `text` as a one-part handoff and returns the GDAL CSV it produced.
fn prepare(
    text: &str,
    summary: &ServedSummary,
) -> anyhow::Result<(String, PreparedHandoff<Vec<u8>>)> {
    let mut summary = summary.clone();
    let directory = one_part(text, &mut summary)?;
    let prepared = prepare_handoff(&summary, directory.path(), Vec::new())?;
    Ok((String::from_utf8(prepared.csv.clone())?, prepared))
}

#[test]
fn the_summary_must_be_a_ready_nonempty_snapshot_of_the_unit() {
    assert!(summary(1).validate("complex").is_ok());
    assert!(summary(1).validate("admin").is_err());
    assert!(
        summary(0).validate("complex").is_err(),
        "an empty snapshot would erase the layer"
    );
    let mut unknown = summary(1);
    unknown.schema_version = "foundation-platform.polygon_served_gold.v9".to_owned();
    assert!(unknown.validate("complex").is_err());
}

#[test]
fn a_complex_handoff_bakes_its_properties_quoted() -> anyhow::Result<()> {
    let text = format!("{}\n\n{}\n", line("a", "SYN\"1"), line("b", "SYN-2"));
    let (csv, prepared) = prepare(&text, &summary(2))?;
    assert_eq!(
        csv,
        "\"complex_id\",\"official_complex_code\",geometry\n\
         \"a\",\"SYN\"\"1\",0106000000\n\
         \"b\",\"SYN-2\",0106000000\n"
    );
    assert_eq!(prepared.columns, ["complex_id", "official_complex_code"]);
    assert_eq!(prepared.ids.len(), 2);
    assert!(prepared.ids.position(id_hash("a")).is_some());
    Ok(())
}

#[test]
fn served_rows_are_read_once_each_and_counted_against_the_summary() -> anyhow::Result<()> {
    let text = format!("{}\n{}\n", line("a", "SYN-1"), line("b", "SYN-2"));
    assert!(
        prepare(&text, &summary(3)).is_err(),
        "a short handoff is refused"
    );
    let repeated = format!("{}\n{}\n", line("a", "SYN-1"), line("a", "SYN-2"));
    let refusal = prepare(&repeated, &summary(2))
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(
        refusal.contains("served twice") && refusal.contains("\"a\""),
        "a repeat is refused and named: {refusal}"
    );
    let wrong_crs = json!({"feature_id": "a", "properties": {"official_complex_code": "x"},
        "geometry_wkb_hex": "01", "geometry_srid": 4326})
    .to_string();
    assert!(prepare(&wrong_crs, &summary(1)).is_err());
    Ok(())
}

#[test]
fn rows_with_different_property_sets_or_an_id_repeated_as_a_property_are_refused() {
    let other = json!({"feature_id": "b", "properties": {"other": "x"},
        "geometry_wkb_hex": "01", "geometry_srid": 5186})
    .to_string();
    let text = format!("{}\n{other}\n", line("a", "SYN-1"));
    assert!(prepare(&text, &summary(2)).is_err());
    let repeated = json!({"feature_id": "a", "properties": {"complex_id": "a"},
        "geometry_wkb_hex": "01", "geometry_srid": 5186})
    .to_string();
    assert!(prepare(&repeated, &summary(1)).is_err());
}

#[test]
fn the_summary_crs_must_be_one_the_bake_reprojects() {
    let mut bad = summary(1);
    bad.geometry_srid = 3857;
    assert!(bad.validate("complex").is_err());
}

fn parcel_line(id: &str) -> String {
    json!({"feature_id": id, "properties": {}, "geometry_wkb_hex": "0106000000",
        "geometry_srid": 4326, "origin": "source"})
    .to_string()
}

/// A parcels handoff in a fresh parts directory: the given parts, and a summary that names them.
fn parcel_parts(parts: &[(&str, &[&str])]) -> anyhow::Result<(tempfile::TempDir, ServedSummary)> {
    let directory = tempfile::tempdir()?;
    let mut named = Vec::new();
    for (path, ids) in parts {
        let body: String = ids.iter().map(|id| parcel_line(id) + "\n").collect();
        let target = directory.path().join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::File::create(&target)?.write_all(body.as_bytes())?;
        named.push(json!({"path": path, "rows": ids.len(),
            "sha256": format!("{:x}", Sha256::digest(body.as_bytes()))}));
    }
    let rows: usize = parts.iter().map(|(_, ids)| ids.len()).sum();
    let summary = serde_json::from_value(json!({
        "schema_version": SERVED_SUMMARY,
        "unit": "parcels",
        "feature_id_property": "pnu",
        "geometry_srid": 4326,
        "canonical_iceberg_snapshot_id": "1",
        "edits_through_change_seq": 0,
        "served_row_count": rows,
        "status": "ready",
        "output_path": "/parts",
        "handoff_parts": named,
    }))?;
    Ok((directory, summary))
}

#[test]
fn a_handoff_streams_every_part_and_checks_each_against_the_summary() -> anyhow::Result<()> {
    let (directory, summary) = parcel_parts(&[
        ("part-00000.jsonl", &["9999900001", "9999900002"]),
        ("nested/part-00001.jsonl", &["9999900003"]),
        ("part-00002.jsonl", &[]),
    ])?;
    summary.validate("parcels")?;
    let prepared = prepare_handoff(&summary, directory.path(), Vec::new())?;
    assert_eq!(prepared.ids.len(), 3);
    assert_eq!(prepared.columns, ["pnu"]);
    assert!(String::from_utf8(prepared.csv)?.starts_with("\"pnu\",geometry\n\"9999900001\","));
    let repeated = parcel_parts(&[("a.jsonl", &["9999900001"]), ("b.jsonl", &["9999900001"])])?;
    assert!(prepare_handoff(&repeated.1, repeated.0.path(), Vec::new()).is_err());
    Ok(())
}

#[test]
fn a_part_with_the_wrong_sha256_or_row_count_is_refused() -> anyhow::Result<()> {
    let (directory, mut summary) =
        parcel_parts(&[("part-00000.jsonl", &["9999900001", "9999900002"])])?;
    let Some(part) = summary.handoff_parts.first_mut() else {
        bail!("fixture has a part");
    };
    let truth = part.sha256.clone();
    part.sha256 = "0".repeat(64);
    let refusal = prepare_handoff(&summary, directory.path(), Vec::new())
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(refusal.contains("hashes to"), "wrong sha256: {refusal}");

    let (directory, mut summary) =
        parcel_parts(&[("part-00000.jsonl", &["9999900001", "9999900002"])])?;
    summary.handoff_parts[0].rows = 3;
    summary.handoff_parts[0].sha256 = truth;
    summary.served_row_count = 3;
    summary.validate("parcels")?;
    assert!(prepare_handoff(&summary, directory.path(), Vec::new()).is_err());
    Ok(())
}

#[test]
fn a_summary_names_safe_distinct_parts_that_add_up() -> anyhow::Result<()> {
    let check = |edit: &dyn Fn(&mut ServedSummary)| -> anyhow::Result<bool> {
        let (_directory, mut summary) = parcel_parts(&[("part-00000.jsonl", &["9999900001"])])?;
        edit(&mut summary);
        Ok(summary.validate("parcels").is_ok())
    };
    assert!(check(&|_| {})?);
    for escape in ["../outside.jsonl", "/etc/parts.jsonl", "./part.jsonl", ""] {
        assert!(
            !check(&|summary| summary.handoff_parts[0].path = escape.to_owned())?,
            "{escape:?} is refused"
        );
    }
    assert!(!check(&|summary| {
        summary.handoff_parts[0].sha256 = summary.handoff_parts[0].sha256.to_uppercase();
    })?);
    assert!(!check(&|summary| summary.served_row_count = 2)?);
    assert!(!check(&|summary| summary.handoff_parts = Vec::new())?);
    assert!(!check(&|summary| {
        let first = summary.handoff_parts[0].clone();
        summary.handoff_parts.push(first);
        summary.served_row_count = 2;
    })?);
    Ok(())
}

/// What the contract says of `unit`.
fn unit(unit: &str) -> anyhow::Result<Unit> {
    BakeContract::parse(CONTRACT_JSON)?.unit(unit)
}

/// A layer of the fixtures: of these zooms, drawn to 22, with the properties of a complex.
fn layer_of(source_layer: &str, id: &str, (min, max): (u8, u8)) -> ServedLayer {
    serde_json::from_value(json!({
        "dataset": "map_synthetic", "source_layer": source_layer, "feature_id_property": id,
        "tile_min_zoom": min, "tile_max_zoom": max, "render_min_zoom": min, "render_max_zoom": 22,
        "feature_filter_properties": {},
    }))
    .unwrap_or_else(|error| panic!("layer fixture: {error}"))
}

/// The header check over an empty archive the crate writes with these zooms, tile type and tile
/// compression.
fn check_header(
    (min, max): (u8, u8),
    tile_type: pmtiles::TileType,
    compression: pmtiles::Compression,
) -> anyhow::Result<()> {
    let mut out = std::io::Cursor::new(Vec::new());
    pmtiles::PmTilesWriter::new(tile_type)
        .precompressed(compression)
        .min_zoom(min)
        .max_zoom(max)
        .create(&mut out)?
        .finalize()?;
    let reader = pmtiles::PmTilesReader::try_from_source(bytes::Bytes::from(out.into_inner()))?;
    gate::check_pmtiles_header(
        reader.get_header(),
        &layer_of("complex", "complex_id", (6, 16)),
    )
}

#[test]
fn the_archive_header_must_be_mvt_over_the_layer_zooms() {
    use pmtiles::{Compression, TileType};
    assert!(check_header((6, 16), TileType::Mvt, Compression::Gzip).is_ok());
    assert!(check_header((6, 16), TileType::Mvt, Compression::None).is_ok());
    assert!(check_header((6, 14), TileType::Mvt, Compression::Gzip).is_err());
    assert!(
        check_header((6, 16), TileType::Png, Compression::Gzip).is_err(),
        "not MVT"
    );
    assert!(check_header((6, 16), TileType::Mvt, Compression::Zstd).is_err());
}

/// The pmtiles fixture tiles carry `pnu` and `kind` in layer `parcel`; zoom 2 is tile ids 5..21.
fn parcel_layer(min: u8, max: u8) -> ServedLayer {
    layer_of("parcel", "pnu", (min, max))
}

fn served(ids: &[&str]) -> ServedIds {
    ServedIds::from_hashes(ids.iter().map(|id| id_hash(id)).collect())
        .unwrap_or_else(|_| panic!("distinct fixture ids"))
}

/// The gate with every missing id unexplained, as a geometry the map can draw would be.
fn gate(archive_bytes: &[u8], layer: &ServedLayer, ids: &[&str]) -> anyhow::Result<Vec<String>> {
    gate_classified(archive_bytes, layer, ids, &[])
}

/// The gate with the missing ids among `subpixel` classified sub-pixel.
fn gate_classified(
    archive_bytes: &[u8],
    layer: &ServedLayer,
    ids: &[&str],
    subpixel: &[&str],
) -> anyhow::Result<Vec<String>> {
    let file = written(archive_bytes)?;
    let columns = ["pnu".to_owned(), "kind".to_owned()];
    gate_archive(file.path(), layer, &columns, &served(ids), |missing| {
        let mut out = Missing::default();
        for id in ids.iter().filter(|id| missing.contains(&id_hash(id))) {
            if subpixel.contains(id) {
                out.subpixel.push((*id).to_owned());
            } else {
                out.unexplained.push((*id).to_owned());
            }
        }
        Ok(out)
    })
}

fn two_zoom_archive(min: u8, max: u8) -> Vec<u8> {
    archive(
        min,
        max,
        &[
            (1, tile("parcel", &["9999900009"])),
            (5, tile("parcel", &["9999900001", "9999900002"])),
            (9, tile("parcel", &["9999900002", "9999900003"])),
        ],
    )
}

#[test]
fn the_gate_passes_when_maxzoom_carries_exactly_the_served_ids() -> anyhow::Result<()> {
    let missing = gate(
        &two_zoom_archive(1, 2),
        &parcel_layer(1, 2),
        &["9999900001", "9999900002", "9999900003"],
    )?;
    assert!(missing.is_empty());
    Ok(())
}

#[test]
fn a_served_id_missing_from_maxzoom_is_refused_and_named() {
    let refusal = gate(
        &two_zoom_archive(1, 2),
        &parcel_layer(1, 2),
        &["9999900001", "9999900002", "9999900003", "9999900004"],
    )
    .err()
    .map(|error| error.to_string())
    .unwrap_or_default();
    assert!(
        refusal.contains("miss 1 of the 4") && refusal.contains("9999900004"),
        "{refusal}"
    );
}

#[test]
fn an_extra_id_at_maxzoom_is_refused_and_named() {
    // 9999900009 is only at zoom 1, so it is not extra; 9999900003 is extra at zoom 2.
    let refusal = gate(
        &two_zoom_archive(1, 2),
        &parcel_layer(1, 2),
        &["9999900001", "9999900002"],
    )
    .err()
    .map(|error| error.to_string())
    .unwrap_or_default();
    assert!(
        refusal.contains("carry 1 feature") && refusal.contains("9999900003"),
        "{refusal}"
    );
}

#[test]
fn a_missing_id_is_allowed_only_when_its_geometry_is_subpixel_and_is_listed() -> anyhow::Result<()>
{
    // 9999900004 and 9999900005 are not in the archive.
    let ids = [
        "9999900001",
        "9999900002",
        "9999900003",
        "9999900004",
        "9999900005",
    ];
    let missing = gate_classified(
        &two_zoom_archive(1, 2),
        &parcel_layer(1, 2),
        &ids,
        &["9999900004", "9999900005"],
    )?;
    assert_eq!(missing, ["9999900004", "9999900005"]);
    let refusal = gate_classified(
        &two_zoom_archive(1, 2),
        &parcel_layer(1, 2),
        &ids,
        &["9999900004"],
    )
    .err()
    .map(|error| error.to_string())
    .unwrap_or_default();
    assert!(
        refusal.contains("1 sub-pixel")
            && refusal.contains("1 that are not")
            && refusal.contains("9999900005"),
        "one drawable miss refuses the whole archive: {refusal}"
    );
    Ok(())
}

#[test]
fn the_real_handoff_reader_classifies_a_missing_rows_geometry() -> anyhow::Result<()> {
    // A handoff whose polygon is 0.3 px wide at zoom 22 next to one 3 px wide.
    let degree = 360.0 / (256.0 * f64::from(1_u32 << 22));
    let wkb = |height: f64| {
        let ring = [
            (10.0, 0.001),
            (10.0 + 500.0 * degree, 0.001),
            (10.0 + 500.0 * degree, 0.001 + height * degree),
            (10.0, 0.001 + height * degree),
            (10.0, 0.001),
        ];
        let mut out = vec![1_u8];
        out.extend(3_u32.to_le_bytes());
        out.extend(1_u32.to_le_bytes());
        out.extend(5_u32.to_le_bytes());
        for (x, y) in ring {
            out.extend(x.to_le_bytes());
            out.extend(y.to_le_bytes());
        }
        out.iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let lines = [
        json!({"feature_id": "9999900001", "properties": {}, "geometry_wkb_hex": wkb(0.3), "geometry_srid": 4326}),
        json!({"feature_id": "9999900002", "properties": {}, "geometry_wkb_hex": wkb(3.0), "geometry_srid": 4326}),
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    let mut summary = summary(2);
    let handoff = one_part(&text, &mut summary)?;
    let missing = [id_hash("9999900001"), id_hash("9999900002")];
    let classified = classify_missing(&summary, handoff.path(), &missing, 22)?;
    assert_eq!(classified.subpixel, ["9999900001"]);
    assert_eq!(classified.unexplained, ["9999900002"]);
    // At zoom 24 the sliver is 1.2 px wide: drawable, so unexplained.
    let deeper = classify_missing(&summary, handoff.path(), &missing, 24)?;
    assert!(deeper.subpixel.is_empty());
    Ok(())
}

#[test]
fn the_contract_bakes_parcels_at_maxzoom_detail_13_and_refuses_another_range() -> anyhow::Result<()>
{
    // Cut to z17 at detail 13, the archive's unit is mapbox-gl's 8192-unit extent and
    // one pixel at zoom 22; the ground precision of z16 at 14 (parcels, complex) and of z14 at 16
    // (zoning, which lost 642 zones wider than a pixel at the default 12 from 2026-11-03 to 11-07).
    for name in ["parcels", "complex", "zoning"] {
        let unit = unit(name)?;
        assert_eq!(unit.maxzoom_detail, Some(13), "{name}");
        assert_eq!(unit.layer.drawn.tile_max_zoom, 17, "{name}");
    }
    let args = args_of(&unit("parcels")?, &["pnu"]);
    assert!(args.contains(&"--full-detail=13".to_owned()), "{args:?}");
    for bad in [11, 17] {
        let mut value: Value = serde_json::from_str(CONTRACT_JSON)?;
        value["maxzoom_detail"]["parcels"] = json!(bad);
        assert!(BakeContract::parse(&value.to_string()).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn an_archive_whose_header_zooms_differ_from_the_layer_is_refused() {
    let ids = ["9999900001", "9999900002", "9999900003"];
    assert!(gate(&two_zoom_archive(1, 3), &parcel_layer(1, 2), &ids).is_err());
    assert!(gate(&two_zoom_archive(0, 2), &parcel_layer(1, 2), &ids).is_err());
}

/// tippecanoe's arguments for a unit whose rows carry `columns`.
fn args_of(unit: &Unit, columns: &[&str]) -> Vec<String> {
    let columns: Vec<String> = columns.iter().map(|name| (*name).to_owned()).collect();
    tippecanoe_args(unit, &columns)
        .into_iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

/// The `-j` filter among `args`.
fn filter_of(args: &[String]) -> anyhow::Result<Value> {
    let at = args.iter().position(|arg| arg == "-j");
    Ok(serde_json::from_str(
        &args[at.context("a feature filter")? + 1],
    )?)
}

const ZONING: [&str; 5] = [
    "zone_id",
    "layer_code",
    "layer_name",
    "zone_code",
    "zone_name",
];

#[test]
fn tippecanoe_keeps_the_measured_flags_and_adds_only_temp_and_parallel_read() -> anyhow::Result<()>
{
    // admin has neither a detail nor a filter of its own.
    let columns = ["administrative_unit_id", "canonical_code", "scope_kind"];
    assert_eq!(
        args_of(&unit("admin")?, &columns),
        [
            "-o",
            "/w/unit.pmtiles",
            "-t",
            "/w/tmp",
            "-P",
            "-l",
            "admin",
            "-Z",
            "5",
            "-z",
            "16",
            "--no-feature-limit",
            "--no-tile-size-limit",
            "--no-tiny-polygon-reduction",
            "--no-simplification-of-shared-nodes",
            "--force",
            "--quiet",
            "-y",
            "administrative_unit_id",
            "-y",
            "canonical_code",
            "-y",
            "scope_kind",
            "/w/served.geojsons",
        ]
    );
    Ok(())
}

#[test]
fn zoning_starts_its_densest_layers_at_z11_by_a_zoom_filter() -> anyhow::Result<()> {
    let mut zoning = unit("zoning")?;
    zoning.low_zoom_generalization = None;
    let args = args_of(&zoning, &ZONING);
    let codes = std::iter::once(54)
        .chain(142..=148)
        .map(|code| json!(format!("D{code:03}")));
    let mut not_in = vec![json!("!in"), json!("layer_code")];
    not_in.extend(codes);
    // Every other layer, default 10, is the layer's minzoom: no clause of its own.
    assert_eq!(
        filter_of(&args)?,
        json!({"zoning": ["all", ["any", not_in, [">=", "$zoom", 11]]]})
    );
    zoning.feature_min_zoom = None;
    assert!(!args_of(&zoning, &ZONING).contains(&"-j".to_owned()));
    for name in ["parcels", "complex", "admin"] {
        let args = args_of(&unit(name)?, &["id"]);
        assert!(!args.contains(&"-j".to_owned()), "{name}: {args:?}");
    }
    Ok(())
}

#[test]
fn a_feature_min_zoom_outside_the_layer_or_on_another_property_is_refused() -> anyhow::Result<()> {
    for (path, bad) in [
        ("/feature_min_zoom/zoning/min_zoom/D142", json!(18)),
        ("/feature_min_zoom/zoning/default", json!(9)),
        ("/feature_min_zoom/zoning/property", json!("sigungu_code")),
    ] {
        let mut value: Value = serde_json::from_str(CONTRACT_JSON)?;
        *value.pointer_mut(path).context("contract path")? = bad.clone();
        assert!(
            BakeContract::parse(&value.to_string()).is_err(),
            "{path} = {bad}"
        );
    }
    // A default past the minzoom passes every listed value and the rest only from that zoom.
    let mut zoning = unit("zoning")?;
    zoning.low_zoom_generalization = None;
    zoning.feature_min_zoom = serde_json::from_value(
        json!({"property": "layer_code", "min_zoom": {"D998": 10}, "default": 12}),
    )?;
    assert_eq!(
        filter_of(&args_of(&zoning, &ZONING))?,
        json!({"zoning": ["all", ["any", ["in", "layer_code", "D998"], [">=", "$zoom", 12]]]})
    );
    Ok(())
}

#[test]
fn zoning_keeps_only_its_drawn_properties_and_merges_them_below_maxzoom() -> anyhow::Result<()> {
    let args = args_of(&unit("zoning")?, &ZONING);
    for flag in [
        "--simplification=4",
        "--simplification-at-maximum-zoom=1",
        "--coalesce",
        "--reorder",
    ] {
        assert!(args.contains(&flag.to_owned()), "{flag}: {args:?}");
    }
    let filter = filter_of(&args)?;
    let clauses = filter["zoning"].as_array().context("an all clause")?;
    // The urban facility clause is still first.
    assert_eq!(clauses[0], json!("all"));
    assert_eq!(clauses[1][0], json!("any"));
    let deep: Vec<Value> = ["zone_id", "layer_name", "zone_name"]
        .map(|property| json!(["attribute-filter", property, [">=", "$zoom", 17]]))
        .into();
    assert_eq!(clauses[2..], deep);
    Ok(())
}

#[test]
fn a_contract_that_does_not_fit_together_is_refused() -> anyhow::Result<()> {
    let kept = "/low_zoom_generalization/zoning/properties";
    let simplified = "/low_zoom_generalization/zoning/simplification";
    for (path, bad) in [
        (kept, json!([])),
        (kept, json!(["layer_code", "zone_id"])),
        (kept, json!(["sigungu_code"])),
        (simplified, json!(0)),
        (simplified, json!(11)),
        ("/maps/map_zoning/most_tile_bytes", json!(0)),
        // A tile above the squares' zoom lies in none of them.
        ("/maps/map_zoning/zoom", json!(11)),
        ("/layers/parcels/dataset", json!("map_of_nothing")),
        ("/layers/parcels/tile_max_zoom", json!(23)),
        ("/layers/parcels/tile_min_zoom", json!(18)),
        ("/layers/parcels/render_max_zoom", json!(23)),
        // One unit of its deepest tiles would be two pixels where it is drawn deepest.
        ("/layers/complex/tile_max_zoom", json!(16)),
    ] {
        let mut value: Value = serde_json::from_str(CONTRACT_JSON)?;
        *value.pointer_mut(path).context("contract path")? = bad.clone();
        assert!(
            BakeContract::parse(&value.to_string()).is_err(),
            "{path} = {bad}"
        );
    }
    assert!(unit("roads").is_err());
    Ok(())
}

#[test]
fn a_maxzoom_unit_is_at_most_a_pixel_at_render_max_zoom() -> anyhow::Result<()> {
    // z16 tiles drawn to 22 at the default 12 are 4 px a unit at zoom 22.
    let layer = parcel_layer(14, 16);
    assert!(ensure_maxzoom_detail_reaches_render_max_zoom(&layer, None).is_err());
    assert!(ensure_maxzoom_detail_reaches_render_max_zoom(&layer, Some(13)).is_err());
    ensure_maxzoom_detail_reaches_render_max_zoom(&layer, Some(14))
}

#[test]
fn an_archive_is_made_of_its_rows_and_its_recipe() -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    let (parcels, columns) = (contract.unit("parcels")?, ["pnu".to_owned()]);
    let recipe = bake_inputs(&contract.images, 4326, &parcels, &columns);
    let mut finer = parcels.clone();
    finer.maxzoom_detail = Some(14);
    let mut newer = BakeContract::parse(CONTRACT_JSON)?.images;
    newer.gdal.version_banner.push_str("-next");
    let rows = written(b"id,geometry\n9911,AA\n")?;
    let of = |rows: &tempfile::NamedTempFile, recipe: &str| recipe::made_of(rows.path(), recipe);
    let first = of(&rows, &recipe)?;
    assert_eq!(first, of(&written(b"id,geometry\n9911,AA\n")?, &recipe)?);
    assert_ne!(first, of(&written(b"id,geometry\n9912,AA\n")?, &recipe)?);
    for other in [
        bake_inputs(&contract.images, 5186, &parcels, &columns),
        bake_inputs(&contract.images, 4326, &finer, &columns),
        bake_inputs(&newer, 4326, &parcels, &columns),
    ] {
        assert_ne!(first, of(&rows, &other)?, "{other}");
    }
    Ok(())
}
