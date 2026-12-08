use serde_json::json;

use super::pmtiles_feature_ids::tests::{archive, tile, written};
use super::*;
use std::io::Write as _;

fn summary(rows: usize) -> ServedSummary {
    serde_json::from_value(json!({
        "schema_version": SERVED_SUMMARY_V1,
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

#[test]
fn a_v1_summary_carrying_a_source_snapshot_binds_no_silver_source() -> anyhow::Result<()> {
    // The admin served-Gold job writes a v1 summary with `source_snapshot_id` as an extra field.
    let admin: ServedSummary = serde_json::from_value(json!({
        "schema_version": SERVED_SUMMARY_V1,
        "unit": "admin",
        "feature_id_property": "unit_id",
        "geometry_srid": 4326,
        "canonical_iceberg_snapshot_id": "841361364657368625",
        "edits_through_change_seq": 0,
        "served_row_count": 1,
        "status": "ready",
        "source_snapshot_id": "synthetic-admin-snapshot",
    }))?;
    admin.validate("admin")?;
    assert_eq!(admin.bound_silver_snapshot(), None);
    // Without a verdict in the environment this must not fail: a v1 bake needs none.
    assert!(crate::lakehouse_bake_verdict::silver_source(admin.bound_silver_snapshot())?.is_none());
    Ok(())
}

fn line(id: &str, code: &str) -> String {
    json!({
        "feature_id": id, "properties": {"official_complex_code": code},
        "geometry_wkb_hex": "0106000000", "geometry_srid": 5186, "origin": "source"
    })
    .to_string()
}

/// Streams `text` as a v1 handoff file and returns the GDAL CSV it produced.
fn prepare(
    text: &str,
    summary: &ServedSummary,
) -> anyhow::Result<(String, PreparedHandoff<Vec<u8>>)> {
    let file = written(text.as_bytes())?;
    let prepared = prepare_handoff(summary, file.path(), Vec::new())?;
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
fn a_v1_complex_handoff_still_bakes_as_before() -> anyhow::Result<()> {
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

/// A v2 handoff in a fresh parts directory: the given parts, and a summary that names them.
fn v2(parts: &[(&str, &[&str])]) -> anyhow::Result<(tempfile::TempDir, ServedSummary)> {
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
        "schema_version": SERVED_SUMMARY_V2,
        "unit": "parcels",
        "feature_id_property": "pnu",
        "geometry_srid": 4326,
        "canonical_iceberg_snapshot_id": "1",
        "source_snapshot_id": "2",
        "edits_through_change_seq": 0,
        "served_row_count": rows,
        "status": "ready",
        "output_path": "/parts",
        "handoff_parts": named,
    }))?;
    Ok((directory, summary))
}

#[test]
fn a_v2_handoff_streams_every_part_and_checks_each_against_the_summary() -> anyhow::Result<()> {
    let (directory, summary) = v2(&[
        ("part-00000.jsonl", &["9999900001", "9999900002"]),
        ("nested/part-00001.jsonl", &["9999900003"]),
        ("part-00002.jsonl", &[]),
    ])?;
    summary.validate("parcels")?;
    let prepared = prepare_handoff(&summary, directory.path(), Vec::new())?;
    assert_eq!(prepared.ids.len(), 3);
    assert_eq!(prepared.columns, ["pnu"]);
    assert!(String::from_utf8(prepared.csv)?.starts_with("\"pnu\",geometry\n\"9999900001\","));
    assert!(handoff_bytes(&summary, directory.path())? > 0);
    let repeated = v2(&[("a.jsonl", &["9999900001"]), ("b.jsonl", &["9999900001"])])?;
    assert!(prepare_handoff(&repeated.1, repeated.0.path(), Vec::new()).is_err());
    Ok(())
}

#[test]
fn a_part_with_the_wrong_sha256_or_row_count_is_refused() -> anyhow::Result<()> {
    let (directory, mut summary) = v2(&[("part-00000.jsonl", &["9999900001", "9999900002"])])?;
    let parts = summary.handoff_parts.as_mut().map(|parts| &mut parts[0]);
    let Some(part) = parts else {
        bail!("fixture has a part");
    };
    let truth = part.sha256.clone();
    part.sha256 = "0".repeat(64);
    let refusal = prepare_handoff(&summary, directory.path(), Vec::new())
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(refusal.contains("hashes to"), "wrong sha256: {refusal}");

    let (directory, mut summary) = v2(&[("part-00000.jsonl", &["9999900001", "9999900002"])])?;
    if let Some(parts) = summary.handoff_parts.as_mut() {
        parts[0].rows = 3;
        parts[0].sha256 = truth;
    }
    summary.served_row_count = 3;
    summary.validate("parcels")?;
    assert!(prepare_handoff(&summary, directory.path(), Vec::new()).is_err());
    Ok(())
}

#[test]
fn a_v2_summary_names_safe_distinct_parts_that_add_up() -> anyhow::Result<()> {
    let check = |edit: &dyn Fn(&mut ServedSummary)| -> anyhow::Result<bool> {
        let (_directory, mut summary) = v2(&[("part-00000.jsonl", &["9999900001"])])?;
        edit(&mut summary);
        Ok(summary.validate("parcels").is_ok())
    };
    assert!(check(&|_| {})?);
    for escape in ["../outside.jsonl", "/etc/parts.jsonl", "./part.jsonl", ""] {
        assert!(
            !check(&|summary| {
                if let Some(parts) = summary.handoff_parts.as_mut() {
                    parts[0].path = escape.to_owned();
                }
            })?,
            "{escape:?} is refused"
        );
    }
    assert!(!check(&|summary| {
        if let Some(parts) = summary.handoff_parts.as_mut() {
            parts[0].sha256 = parts[0].sha256.to_uppercase();
        }
    })?);
    assert!(!check(&|summary| summary.served_row_count = 2)?);
    assert!(!check(&|summary| summary.source_snapshot_id = None)?);
    assert!(!check(&|summary| summary.handoff_parts = Some(Vec::new()))?);
    assert!(!check(&|summary| {
        if let Some(parts) = summary.handoff_parts.as_mut() {
            parts.push(parts[0].clone());
        }
        summary.served_row_count = 2;
    })?);
    let mut v1_with_parts = summary(1);
    v1_with_parts.handoff_parts = Some(Vec::new());
    assert!(v1_with_parts.validate("complex").is_err());
    Ok(())
}

fn complex_layer() -> ServedLayer {
    ServedLayer {
        source_layer: "complex".to_owned(),
        feature_id_property: "complex_id".to_owned(),
        tile_min_zoom: 6,
        tile_max_zoom: 16,
        render_max_zoom: 22,
        properties: vec!["complex_id".to_owned(), "official_complex_code".to_owned()],
    }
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
    check_pmtiles_header(reader.get_header(), &complex_layer())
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
    ServedLayer {
        source_layer: "parcel".to_owned(),
        feature_id_property: "pnu".to_owned(),
        tile_min_zoom: min,
        tile_max_zoom: max,
        render_max_zoom: 22,
        properties: vec!["pnu".to_owned()],
    }
}

fn served(ids: &[&str]) -> ServedIds {
    ServedIds::from_hashes(ids.iter().map(|id| id_hash(id)).collect())
        .unwrap_or_else(|_| panic!("distinct fixture ids"))
}

/// The gate with every missing id unexplained, as a geometry the map can draw would be.
fn gate(archive_bytes: &[u8], layer: &ServedLayer, ids: &[&str]) -> anyhow::Result<String> {
    gate_classified(archive_bytes, layer, ids, &[]).map(|gate| gate.digest)
}

/// The gate with the missing ids among `subpixel` classified sub-pixel (ADR-0262).
fn gate_classified(
    archive_bytes: &[u8],
    layer: &ServedLayer,
    ids: &[&str],
    subpixel: &[&str],
) -> anyhow::Result<IdGate> {
    let file = written(archive_bytes)?;
    let columns = ["pnu".to_owned(), "kind".to_owned()];
    gate_archive(
        file.path(),
        layer,
        &columns,
        &served(ids),
        |missing| {
            let mut out = Missing::default();
            for id in ids.iter().filter(|id| missing.contains(&id_hash(id))) {
                if subpixel.contains(id) {
                    out.subpixel.push((*id).to_owned());
                } else {
                    out.unexplained.push((*id).to_owned());
                }
            }
            Ok(out)
        },
        &mut |_, _| Ok(()),
    )
}

#[test]
fn the_id_gate_hands_every_maxzoom_tile_and_id_to_the_sample_collector() -> anyhow::Result<()> {
    let file = written(&two_zoom_archive(1, 2))?;
    let columns = ["pnu".to_owned(), "kind".to_owned()];
    let mut seen = Vec::new();
    gate_archive(
        file.path(),
        &parcel_layer(1, 2),
        &columns,
        &served(&["9999900001", "9999900002", "9999900003"]),
        |_| Ok(Missing::default()),
        &mut |tile, id| {
            seen.push((tile, id.to_owned()));
            Ok(())
        },
    )?;
    assert_eq!(
        seen,
        [
            (5, "9999900001".to_owned()),
            (5, "9999900002".to_owned()),
            (9, "9999900002".to_owned()),
            (9, "9999900003".to_owned())
        ]
    );
    Ok(())
}

#[test]
fn an_active_release_baked_from_the_lakehouse_skips_the_first_release_gate() {
    let skipped = tile_equivalence::skipped(ActiveOrigin::LakehouseBake);
    assert!(skipped
        .as_ref()
        .and_then(|value| value.get("skipped"))
        .is_some());
    assert!(tile_equivalence::skipped(ActiveOrigin::OtherOven).is_none());
}

#[test]
fn a_bake_whose_gate_could_not_match_ids_is_refused_before_it_bakes() -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    let generalized = contract.low_zoom_generalization.get("zoning");
    assert!(generalized.is_some(), "zoning is generalized below maxzoom");
    let active = Some("gold/vector-tiles/releases/zoning-synthetic.pmtiles");
    let refusal = ensure_comparable("zoning", active, generalized)
        .expect_err("another oven's release cannot be compared with a generalized archive");
    assert!(refusal.to_string().contains("nothing was baked"));
    // Nothing to compare (a lakehouse-baked active release), or every zoom keeps its id.
    ensure_comparable("zoning", None, generalized)?;
    ensure_comparable("parcels", active, None)?;
    Ok(())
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
    let digest = gate(
        &two_zoom_archive(1, 2),
        &parcel_layer(1, 2),
        &["9999900001", "9999900002", "9999900003"],
    )?;
    assert_eq!(digest.len(), 64);
    assert_eq!(
        digest,
        served(&["9999900003", "9999900001", "9999900002"]).digest()
    );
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
    // ADR-0262: 9999900004 and 9999900005 are not in the archive.
    let ids = [
        "9999900001",
        "9999900002",
        "9999900003",
        "9999900004",
        "9999900005",
    ];
    let gate = gate_classified(
        &two_zoom_archive(1, 2),
        &parcel_layer(1, 2),
        &ids,
        &["9999900004", "9999900005"],
    )?;
    assert_eq!(gate.subpixel, ["9999900004", "9999900005"]);
    assert_eq!(gate.digest, served(&ids).digest());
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
    // A one-row v1 handoff whose polygon is 0.3 px wide at zoom 22 next to one 3 px wide.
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
    let mut handoff = tempfile::NamedTempFile::new()?;
    for line in &lines {
        writeln!(handoff, "{line}")?;
    }
    let summary = summary(2);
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
fn the_join_run_of_parcels_is_bounded_after_its_partition_budget_and_refused_before_it(
) -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    // Root ADR-0576: the run that only joins keeps the unit's limit, not the one-tool bound that
    // stopped the first join run at 3,600 s (2026-11-20).
    let join = contract.tile_join_run_budget_seconds["parcels"];
    assert!(join > contract.partition_run_budget_seconds["parcels"]);
    assert!(join < 115 * 60, "inside the job's 115-minute limit");
    for (unit, bad) in [("parcels", json!(4200)), ("zoning", json!(6300))] {
        let mut value: Value = serde_json::from_str(CONTRACT_JSON)?;
        value["tile_join_run_budget_seconds"][unit] = bad;
        assert!(BakeContract::parse(&value.to_string()).is_err(), "{unit}");
    }
    Ok(())
}

#[test]
fn the_contract_bakes_parcels_at_maxzoom_detail_13_and_refuses_another_range() -> anyhow::Result<()>
{
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    // Root ADR-0492: cut to z17 at detail 13, the archive's unit is mapbox-gl's 8192-unit extent and
    // one pixel at zoom 22; the ground precision of z16 at 14 (parcels, complex) and of z14 at 16
    // (zoning, which lost 642 zones wider than a pixel at the default 12 from 2026-11-03 to 11-07).
    for unit in ["parcels", "complex", "zoning"] {
        assert_eq!(contract.maxzoom_detail.get(unit), Some(&13), "{unit}");
        assert_eq!(contract.tile_max_zoom.get(unit), Some(&17), "{unit}");
    }
    let args: Vec<String> = tippecanoe_args(
        &parcel_layer(14, 16),
        &["pnu".to_owned()],
        Some(14),
        None,
        None,
    )
    .into_iter()
    .map(|arg| arg.to_string_lossy().into_owned())
    .collect();
    assert!(args.contains(&"--full-detail=14".to_owned()), "{args:?}");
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

#[test]
fn free_work_disk_below_the_minimum_is_refused() {
    let disk = WorkDisk {
        min_free_bytes: 1_000,
        min_free_bytes_per_handoff_byte: 8,
    };
    assert!(
        ensure_work_disk(1_000, 10, &disk).is_ok(),
        "the floor rules a small handoff"
    );
    assert!(ensure_work_disk(999, 10, &disk).is_err());
    assert!(ensure_work_disk(8_000, 1_000, &disk).is_ok());
    assert!(
        ensure_work_disk(7_999, 1_000, &disk).is_err(),
        "a large handoff needs its multiple"
    );
    assert!(ensure_work_disk(u64::MAX - 1, u64::MAX, &disk).is_err());
}

#[cfg(unix)]
#[test]
fn free_bytes_measures_the_filesystem_of_a_path() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    assert!(free_bytes(directory.path())? > 0);
    assert!(free_bytes(&directory.path().join("absent")).is_err());
    Ok(())
}

#[test]
fn one_run_of_a_unit_holds_its_work_root_at_a_time() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let held = lock_unit(root.path(), "parcels")?;
    assert!(
        lock_unit(root.path(), "parcels").is_err(),
        "a second run of the unit is refused while the first holds the lock"
    );
    let _zoning = lock_unit(root.path(), "zoning")?;
    drop(held);
    let _again = lock_unit(root.path(), "parcels")?;
    Ok(())
}

#[test]
fn a_run_removes_only_the_work_directories_earlier_runs_of_its_unit_left() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stale = root.path().join(format!("parcels-{}", Uuid::now_v7()));
    std::fs::create_dir_all(stale.join("tmp"))?;
    std::fs::write(stale.join("served.csv"), b"12345")?;
    std::fs::write(stale.join("tmp").join("tippecanoe"), b"678")?;
    let other_unit = root.path().join(format!("zoning-{}", Uuid::now_v7()));
    std::fs::create_dir(&other_unit)?;
    let caches = [
        "parcels-partitions",
        "parcels-feature-index",
        "parcels-not-a-run",
    ];
    for cache in caches {
        std::fs::create_dir(root.path().join(cache))?;
    }
    let file_named_like_a_run = root.path().join(format!("parcels-{}", Uuid::now_v7()));
    std::fs::write(&file_named_like_a_run, b"")?;
    let _lock = lock_unit(root.path(), "parcels")?;
    assert_eq!(
        remove_stale_work(root.path(), "parcels")?,
        vec![(stale.clone(), 8)]
    );
    assert!(!stale.exists());
    assert!(
        other_unit.is_dir(),
        "another unit's directory is its own runs' to remove"
    );
    assert!(file_named_like_a_run.is_file());
    for cache in caches {
        assert!(
            root.path().join(cache).is_dir(),
            "{cache} is not a run's directory"
        );
    }
    assert!(root.path().join("parcels.lock").is_file());
    assert!(remove_stale_work(root.path(), "parcels")?.is_empty());
    Ok(())
}

#[test]
fn the_contract_caps_every_container_and_the_runs_pass_the_caps() -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    for image in [&contract.images.gdal, &contract.images.tippecanoe] {
        let args = run_args(Path::new("/work"), image, None);
        let at = args
            .iter()
            .position(|arg| arg == "--memory")
            .context("--memory")?;
        assert_eq!(args[at + 1], OsString::from(&image.memory_limit));
        let swap = args
            .iter()
            .position(|arg| arg == "--memory-swap")
            .context("--memory-swap")?;
        assert_eq!(args[swap + 1], OsString::from(&image.memory_limit));
        assert_eq!(args.last(), Some(&OsString::from(&image.image)));
    }
    assert!(contract.work_disk.min_free_bytes > 0);
    Ok(())
}

#[test]
fn a_job_project_labels_every_tool_container_for_its_cleanup() -> anyhow::Result<()> {
    use foundation_publisher_core::compose_labels::{ONEOFF_LABEL, PROJECT_LABEL};
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    let project = format!("foundation-parcel-tile-bake-{}", "a".repeat(32));
    for image in [&contract.images.gdal, &contract.images.tippecanoe] {
        let args = run_args(Path::new("/work"), image, Some(&project));
        let labels: Vec<&OsString> = args
            .windows(2)
            .filter(|pair| pair[0] == "--label")
            .map(|pair| &pair[1])
            .collect();
        assert_eq!(
            labels,
            [
                &OsString::from(format!("{PROJECT_LABEL}={project}")),
                &OsString::from(ONEOFF_LABEL)
            ]
        );
        assert_eq!(args.last(), Some(&OsString::from(&image.image)));
        assert!(!run_args(Path::new("/work"), image, None).contains(&OsString::from("--label")));
    }
    assert_eq!(container_project(Some(project.clone()))?, Some(project));
    assert_eq!(container_project(None)?, None);
    for bad in ["", "Foundation", "-x", "a b", "a;b"] {
        assert!(container_project(Some(bad.to_owned())).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn the_release_tippecanoe_image_replaces_the_hand_built_tag() -> anyhow::Result<()> {
    let image = format!("sha256:{}", "a".repeat(64));
    let contract =
        BakeContract::parse(CONTRACT_JSON)?.with_release_tippecanoe(Some(image.clone()))?;
    let args = run_args(Path::new("/work"), &contract.images.tippecanoe, None);
    assert_eq!(args.last(), Some(&OsString::from(&image)));
    let unchanged = BakeContract::parse(CONTRACT_JSON)?.with_release_tippecanoe(None)?;
    assert_eq!(
        unchanged.images.tippecanoe.image,
        "foundation-tippecanoe:2.79.0-local"
    );
    for bad in [
        "foundation-tippecanoe:latest".to_owned(),
        format!("sha256:{}", "A".repeat(64)),
        format!("sha256:{}", "a".repeat(63)),
        format!("other@sha256:{}", "a".repeat(64)),
    ] {
        assert!(
            BakeContract::parse(CONTRACT_JSON)?
                .with_release_tippecanoe(Some(bad.clone()))
                .is_err(),
            "{bad:?} is refused"
        );
    }
    Ok(())
}

#[test]
fn a_container_profile_without_a_memory_cap_is_refused() -> anyhow::Result<()> {
    let mut contract: Value = serde_json::from_str(CONTRACT_JSON)?;
    if let Some(gdal) = contract
        .pointer_mut("/images/gdal")
        .and_then(Value::as_object_mut)
    {
        gdal.remove("memory_limit");
    }
    assert!(BakeContract::parse(&contract.to_string()).is_err());
    for bad in ["lots", "0g", "8", "8gb", "-1g", ""] {
        let mut contract: Value = serde_json::from_str(CONTRACT_JSON)?;
        if let Some(tippecanoe) = contract
            .pointer_mut("/images/tippecanoe")
            .and_then(Value::as_object_mut)
        {
            tippecanoe.insert("memory_limit".to_owned(), json!(bad));
        }
        assert!(
            BakeContract::parse(&contract.to_string()).is_err(),
            "{bad:?} is refused"
        );
    }
    let mut no_disk: Value = serde_json::from_str(CONTRACT_JSON)?;
    if let Some(object) = no_disk.as_object_mut() {
        object.remove("work_disk");
    }
    assert!(BakeContract::parse(&no_disk.to_string()).is_err());
    Ok(())
}

#[test]
fn tippecanoe_keeps_the_measured_flags_and_adds_only_temp_and_parallel_read() {
    let args: Vec<String> = tippecanoe_args(
        &complex_layer(),
        &complex_layer().properties,
        None,
        None,
        None,
    )
    .into_iter()
    .map(|arg| arg.to_string_lossy().into_owned())
    .collect();
    assert_eq!(
        args,
        [
            "-o",
            "/w/unit.pmtiles",
            "-t",
            "/w/tmp",
            "-P",
            "-l",
            "complex",
            "-Z",
            "6",
            "-z",
            "16",
            "--no-feature-limit",
            "--no-tile-size-limit",
            "--no-tiny-polygon-reduction",
            "--detect-shared-borders",
            "--force",
            "--quiet",
            "-y",
            "complex_id",
            "-y",
            "official_complex_code",
            "/w/served.geojsons",
        ]
    );
}

#[test]
fn only_one_spelling_makes_a_rehearsal_and_a_misspelt_one_is_refused() -> anyhow::Result<()> {
    // ADR-0253: a rehearsal stops before the catalog; a typo must not silently bake and promote.
    assert!(!rehearsal_flag(None)?);
    assert!(!rehearsal_flag(Some("0".to_owned()))?);
    assert!(rehearsal_flag(Some("1".to_owned()))?);
    for wrong in ["true", "yes", "2", "on"] {
        assert!(rehearsal_flag(Some(wrong.to_owned())).is_err(), "{wrong}");
    }
    Ok(())
}

#[test]
fn the_contract_bakes_parcels_one_archive_per_sido_and_other_units_whole() -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    // The PNU's first two digits are its 시도.
    assert_eq!(
        contract.partition_by_feature_id_prefix.get("parcels"),
        Some(&2)
    );
    assert_eq!(contract.partition_by_feature_id_prefix.get("complex"), None);
    for bad in [0, 11] {
        let mut value: Value = serde_json::from_str(CONTRACT_JSON)?;
        value["partition_by_feature_id_prefix"]["parcels"] = json!(bad);
        assert!(BakeContract::parse(&value.to_string()).is_err(), "{bad}");
    }
    Ok(())
}

/// The synthetic PNUs share the reserved 99999 range, so every one is in 시도 "99"; the tests split
/// them at six characters ("999990" and "999991") to have two partitions.
const SYNTHETIC_PREFIX_CHARS: usize = 6;

fn partitioned(
    parts: &[(&str, &[&str])],
    csv_dir: &Path,
) -> anyhow::Result<(PreparedHandoff<PartitionedCsv>, Vec<CsvPart>)> {
    let (handoff, summary) = v2(parts)?;
    std::fs::create_dir_all(csv_dir)?;
    let mut prepared = prepare_handoff(
        &summary,
        handoff.path(),
        PartitionedCsv::new(csv_dir.to_path_buf(), SYNTHETIC_PREFIX_CHARS),
    )?;
    let csv = std::mem::replace(
        &mut prepared.csv,
        PartitionedCsv::new(csv_dir.to_path_buf(), SYNTHETIC_PREFIX_CHARS),
    );
    Ok((prepared, csv.finish()?))
}

#[test]
fn a_partitioned_handoff_writes_one_csv_per_prefix_each_with_the_header() -> anyhow::Result<()> {
    let work = tempfile::tempdir()?;
    let (prepared, parts) = partitioned(
        &[(
            "part-0.jsonl",
            &[
                "9999900101100010000",
                "9999910101100010000",
                "9999900101100020000",
            ],
        )],
        &work.path().join("csv"),
    )?;
    assert_eq!(prepared.ids.len(), 3);
    let prefixes: Vec<&str> = parts.iter().map(|part| part.prefix.as_str()).collect();
    assert_eq!(prefixes, ["999990", "999991"]);
    assert_eq!(
        parts.iter().map(|part| part.rows).collect::<Vec<_>>(),
        [2, 1]
    );
    for part in &parts {
        let text = std::fs::read_to_string(&part.csv)?;
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("\"pnu\",geometry"));
        assert!(
            lines.all(|line| line.starts_with(&format!("\"{}", part.prefix))),
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn a_partitions_content_ignores_row_order_and_changes_with_any_row() -> anyhow::Result<()> {
    let work = tempfile::tempdir()?;
    let (_, first) = partitioned(
        &[
            ("a.jsonl", &["9999900101100010000"]),
            ("b.jsonl", &["9999900101100020000", "9999910101100010000"]),
        ],
        &work.path().join("first"),
    )?;
    let (_, reordered) = partitioned(
        &[(
            "c.jsonl",
            &[
                "9999910101100010000",
                "9999900101100020000",
                "9999900101100010000",
            ],
        )],
        &work.path().join("reordered"),
    )?;
    let (_, changed) = partitioned(
        &[(
            "c.jsonl",
            &[
                "9999910101100030000",
                "9999900101100020000",
                "9999900101100010000",
            ],
        )],
        &work.path().join("changed"),
    )?;
    let contents = |parts: &[CsvPart]| -> Vec<String> {
        parts.iter().map(|part| part.content.clone()).collect()
    };
    assert_eq!(contents(&first), contents(&reordered));
    assert_eq!(contents(&first)[0], contents(&changed)[0]);
    assert_ne!(contents(&first)[1], contents(&changed)[1]);
    Ok(())
}

/// Bakes `parts` with a stub that copies the partition's CSV as its archive, and returns which
/// partitions it baked.
async fn stub_bake(
    work: &Path,
    root: &Path,
    parts: Vec<CsvPart>,
    inputs: &str,
) -> anyhow::Result<(Vec<(String, PathBuf, bool)>, Vec<String>)> {
    let mut baked = Vec::new();
    let archives = bake_partitions(work, root, parts, inputs, |dir: PathBuf| {
        baked.push(
            dir.file_name()
                .map(|name| name.to_string_lossy().into_owned()),
        );
        async move {
            ensure!(dir.join("tmp").is_dir(), "tippecanoe's -t directory exists");
            std::fs::copy(dir.join("served.csv"), dir.join("unit.pmtiles"))?;
            Ok(())
        }
    })
    .await?;
    Ok((archives, baked.into_iter().flatten().collect()))
}

#[tokio::test]
async fn only_a_changed_partition_is_rebaked_and_an_unchanged_archive_is_left_untouched(
) -> anyhow::Result<()> {
    let work = tempfile::tempdir()?;
    let root = work.path().join("parcels-partitions");
    let (_, edition_1) = partitioned(
        &[("p.jsonl", &["9999900101100010000", "9999910101100010000"])],
        &work.path().join("csv-1"),
    )?;
    let (first, baked) = stub_bake(work.path(), &root, edition_1, "inputs").await?;
    assert_eq!(baked, ["partition-999990", "partition-999991"]);
    assert!(first
        .iter()
        .all(|(_, archive, baked)| *baked && archive.is_file()));
    let unchanged = &first[0].1;
    let (bytes, modified) = (
        std::fs::read(unchanged)?,
        std::fs::metadata(unchanged)?.modified()?,
    );

    // The next edition changes one parcel of 999991 only.
    let (_, edition_2) = partitioned(
        &[("p.jsonl", &["9999900101100010000", "9999910101100020000"])],
        &work.path().join("csv-2"),
    )?;
    let (second, baked) = stub_bake(work.path(), &root, edition_2, "inputs").await?;
    assert_eq!(baked, ["partition-999991"]);
    assert_eq!(second[0], ("999990".to_owned(), unchanged.clone(), false));
    assert_eq!(std::fs::read(unchanged)?, bytes);
    assert_eq!(std::fs::metadata(unchanged)?.modified()?, modified);
    assert!(second[1].2 && second[1].1 != first[1].1);
    // Append-only: the earlier edition's 999991 archive stays beside the new one.
    assert!(first[1].1.is_file() && second[1].1.is_file());
    assert!(std::fs::read_to_string(&second[1].1)?.contains("9999910101100020000"));
    // A reused partition's CSV is dropped, and no partition directory is left behind.
    assert!(!work.path().join("csv-2").join("999990.csv").exists());
    assert!(!work.path().join("partition-999991").exists());

    // Another bake input (tippecanoe version, flags, CRS) rebakes every partition.
    let (_, edition_3) = partitioned(
        &[("p.jsonl", &["9999900101100010000", "9999910101100020000"])],
        &work.path().join("csv-3"),
    )?;
    let (_, baked) = stub_bake(work.path(), &root, edition_3, "other inputs").await?;
    assert_eq!(baked, ["partition-999990", "partition-999991"]);
    Ok(())
}

#[test]
fn the_contract_registers_zoning_partitioned_by_its_layer_code() -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    let zoning = contract
        .units_born_from_a_lakehouse_bake
        .get("zoning")
        .context("the contract lets the first bake register zoning (root ADR-0374)")?;
    // `D032` of `D032:<area number>`: each layer is its own archive (root ADR-0373, ADR-0316).
    assert_eq!(
        contract.partition_by_feature_id_prefix.get("zoning"),
        Some(&"D032".len())
    );
    let layer = zoning.served_layer();
    assert_eq!(
        layer.properties,
        [
            "zone_id",
            "layer_code",
            "layer_name",
            "zone_code",
            "zone_name"
        ]
    );
    assert_eq!((layer.tile_min_zoom, layer.tile_max_zoom), (10, 17));
    let mut value: Value = serde_json::from_str(CONTRACT_JSON)?;
    value["units_born_from_a_lakehouse_bake"]["zoning"]["feature_filter_properties"] =
        json!(["zone_name", "layer_code"]);
    assert!(BakeContract::parse(&value.to_string()).is_err(), "unsorted");
    let mut value: Value = serde_json::from_str(CONTRACT_JSON)?;
    value["units_born_from_a_lakehouse_bake"]["zoning"]["source_record_source"] =
        json!("silver.land_use_zone_area");
    assert!(
        BakeContract::parse(&value.to_string()).is_err(),
        "no lakehouse: prefix"
    );
    Ok(())
}

fn args_of(unit: &str, layer: &ServedLayer, contract: &BakeContract) -> Vec<String> {
    tippecanoe_args(
        layer,
        &layer.properties,
        contract.maxzoom_detail.get(unit).copied(),
        contract.feature_min_zoom.get(unit),
        contract.low_zoom_generalization.get(unit),
    )
    .into_iter()
    .map(|arg| arg.to_string_lossy().into_owned())
    .collect()
}

#[test]
fn zoning_starts_the_urban_facility_layers_at_z11_by_a_zoom_filter() -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    let layer = contract.units_born_from_a_lakehouse_bake["zoning"].served_layer();
    let args: Vec<String> = tippecanoe_args(
        &layer,
        &layer.properties,
        None,
        contract.feature_min_zoom.get("zoning"),
        None,
    )
    .into_iter()
    .map(|arg| arg.to_string_lossy().into_owned())
    .collect();
    let at = args
        .iter()
        .position(|arg| arg == "-j")
        .context("zoning bakes with a feature filter (root ADR-0375 §3)")?;
    let filter: Value = serde_json::from_str(&args[at + 1])?;
    let codes: Vec<Value> = (142..=148).map(|code| json!(format!("D{code}"))).collect();
    let mut not_in = vec![json!("!in"), json!("layer_code")];
    not_in.extend(codes);
    // Every other layer, default 10, is the layer's minzoom: no clause of its own.
    assert_eq!(
        filter,
        json!({"zoning": ["all", ["any", not_in, [">=", "$zoom", 11]]]})
    );
    // The filter is part of the bake inputs: an index made without it is not this bake's.
    let mut without = contract.feature_min_zoom.clone();
    without.remove("zoning");
    assert_ne!(
        args,
        tippecanoe_args(&layer, &layer.properties, None, without.get("zoning"), None)
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn only_zoning_has_a_feature_filter_and_other_units_bake_as_before() -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    assert_eq!(
        contract.feature_min_zoom.keys().collect::<Vec<_>>(),
        ["zoning"]
    );
    for (unit, layer) in [
        ("parcels", parcel_layer(14, 16)),
        ("complex", complex_layer()),
        ("admin", complex_layer()),
    ] {
        let args = args_of(unit, &layer, &contract);
        assert!(!args.contains(&"-j".to_owned()), "{unit}: {args:?}");
        let expected: Vec<String> = tippecanoe_args(
            &layer,
            &layer.properties,
            contract.maxzoom_detail.get(unit).copied(),
            None,
            None,
        )
        .into_iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
        assert_eq!(args, expected);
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
    let min_zoom: FeatureMinZoom = serde_json::from_value(
        json!({"property": "layer_code", "min_zoom": {"D998": 10}, "default": 12}),
    )?;
    let layer = BakeContract::parse(CONTRACT_JSON)?.units_born_from_a_lakehouse_bake["zoning"]
        .served_layer();
    assert_eq!(
        serde_json::from_str::<Value>(
            &min_zoom::feature_filter(&layer, &layer.properties, Some(&min_zoom), None)
                .context("a filter")?
        )?,
        json!({"zoning": ["all", ["any", ["in", "layer_code", "D998"], [">=", "$zoom", 12]]]})
    );
    Ok(())
}

/// Synthetic zones of two reserved layers (D998, D999), never a real area number.
fn zoning_partitions(ids: &[&str], csv_dir: &Path) -> anyhow::Result<Vec<CsvPart>> {
    let (handoff, summary) = v2(&[("part-00000.jsonl", ids)])?;
    std::fs::create_dir_all(csv_dir)?;
    let prepared = prepare_handoff(
        &summary,
        handoff.path(),
        PartitionedCsv::new(csv_dir.to_path_buf(), "D999".len()),
    )?;
    prepared.csv.finish()
}

#[tokio::test]
async fn a_changed_zone_rebakes_only_its_layers_archive() -> anyhow::Result<()> {
    let work = tempfile::tempdir()?;
    let root = work.path().join("zoning-partitions");
    let month_1 = zoning_partitions(
        &["D998:SYN-0001", "D999:SYN-0001", "D999:SYN-0002"],
        &work.path().join("csv-1"),
    )?;
    let (first, baked) = stub_bake(work.path(), &root, month_1, "inputs").await?;
    assert_eq!(baked, ["partition-D998", "partition-D999"]);
    // The next month adds one D999 zone; D998 is untouched.
    let month_2 = zoning_partitions(
        &[
            "D998:SYN-0001",
            "D999:SYN-0001",
            "D999:SYN-0002",
            "D999:SYN-0003",
        ],
        &work.path().join("csv-2"),
    )?;
    let (second, baked) = stub_bake(work.path(), &root, month_2, "inputs").await?;
    assert_eq!(baked, ["partition-D999"]);
    assert_eq!(second[0], ("D998".to_owned(), first[0].1.clone(), false));
    Ok(())
}

#[test]
fn zoning_keeps_only_its_drawn_properties_and_merges_them_below_maxzoom() -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    let layer = contract.units_born_from_a_lakehouse_bake["zoning"].served_layer();
    let args = args_of("zoning", &layer, &contract);
    for flag in [
        "--simplification=4",
        "--simplification-at-maximum-zoom=1",
        "--coalesce",
        "--reorder",
    ] {
        assert!(args.contains(&flag.to_owned()), "{flag}: {args:?}");
    }
    let at = args
        .iter()
        .position(|arg| arg == "-j")
        .context("a -j filter")?;
    let filter: Value = serde_json::from_str(&args[at + 1])?;
    let clauses = filter["zoning"].as_array().context("an all clause")?;
    // The urban facility clause of root ADR-0375 §3 is still first.
    assert_eq!(clauses[0], json!("all"));
    assert_eq!(clauses[1][0], json!("any"));
    let dropped: Vec<&Value> = clauses[2..].iter().map(|clause| &clause[1]).collect();
    let expected: Vec<Value> = layer
        .properties
        .iter()
        .filter(|property| !["layer_code", "zone_code"].contains(&property.as_str()))
        .map(|property| json!(property))
        .collect();
    assert_eq!(dropped, expected.iter().collect::<Vec<_>>());
    assert!(expected.contains(&json!(layer.feature_id_property)));
    for clause in &clauses[2..] {
        assert_eq!(clause[0], json!("attribute-filter"));
        assert_eq!(clause[2], json!([">=", "$zoom", layer.tile_max_zoom]));
    }
    // Every other unit bakes without it.
    assert_eq!(
        contract.low_zoom_generalization.keys().collect::<Vec<_>>(),
        ["zoning"]
    );
    Ok(())
}

#[test]
fn a_generalization_that_keeps_the_id_or_an_unknown_property_is_refused() -> anyhow::Result<()> {
    for (path, bad) in [
        (
            "/low_zoom_generalization/zoning/properties",
            json!(["layer_code", "zone_id"]),
        ),
        (
            "/low_zoom_generalization/zoning/properties",
            json!(["sigungu_code"]),
        ),
        ("/low_zoom_generalization/zoning/properties", json!([])),
        ("/low_zoom_generalization/zoning/simplification", json!(0)),
        ("/low_zoom_generalization/zoning/simplification", json!(11)),
        ("/tile_bytes_budget/zoning", json!(0)),
    ] {
        let mut value: Value = serde_json::from_str(CONTRACT_JSON)?;
        *value.pointer_mut(path).context("contract path")? = bad.clone();
        assert!(
            BakeContract::parse(&value.to_string()).is_err(),
            "{path} = {bad}"
        );
    }
    Ok(())
}

#[test]
fn the_tile_bytes_gate_names_the_largest_tile_of_each_zoom_and_refuses_over_budget(
) -> anyhow::Result<()> {
    let small = tile("parcels", &["9999900001"]);
    let large = tile("parcels", &["9999900001", "9999900002", "9999900003"]);
    let file = written(&archive(
        1,
        2,
        &[
            (pmtiles_feature_ids::tile_id(1, 0, 0)?, small.clone()),
            (pmtiles_feature_ids::tile_id(2, 0, 0)?, small.clone()),
            (pmtiles_feature_ids::tile_id(2, 1, 0)?, large.clone()),
        ],
    ))?;
    let largest = gate::tile_bytes_gate(file.path(), None)?;
    assert_eq!(
        largest,
        [
            (
                1,
                (small.len() as u64, pmtiles_feature_ids::tile_id(1, 0, 0)?)
            ),
            (
                2,
                (large.len() as u64, pmtiles_feature_ids::tile_id(2, 1, 0)?)
            ),
        ]
        .into()
    );
    assert!(gate::tile_bytes_gate(file.path(), Some(large.len() as u64)).is_ok());
    let refused = gate::tile_bytes_gate(file.path(), Some(large.len() as u64 - 1))
        .err()
        .context("one byte under the largest tile is refused")?;
    assert!(refused.to_string().contains("(2, 1, 0)"), "{refused}");
    Ok(())
}

#[test]
fn a_maxzoom_unit_is_at_most_a_pixel_at_render_max_zoom() -> anyhow::Result<()> {
    // Root ADR-0485: complex, z16 tiles drawn to 22 at the default 12, was 4 px a unit at zoom 22.
    let complex = complex_layer();
    assert!(ensure_maxzoom_detail_reaches_render_max_zoom(&complex, None).is_err());
    ensure_maxzoom_detail_reaches_render_max_zoom(&complex, Some(14))?;
    ensure_maxzoom_detail_reaches_render_max_zoom(&parcel_layer(14, 16), Some(14))?;
    assert!(
        ensure_maxzoom_detail_reaches_render_max_zoom(&parcel_layer(14, 16), Some(13)).is_err()
    );
    let mut admin = complex_layer();
    admin.render_max_zoom = admin.tile_max_zoom;
    ensure_maxzoom_detail_reaches_render_max_zoom(&admin, None)?;
    // Every unit the contract names bakes under the rule with its contract zoom and detail.
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    let zoning = contract.units_born_from_a_lakehouse_bake["zoning"].served_layer();
    for (unit, mut layer) in [
        ("zoning", zoning),
        ("complex", complex),
        ("parcels", parcel_layer(14, 16)),
    ] {
        if let Some(zoom) = contract.tile_max_zoom.get(unit) {
            layer.tile_max_zoom = *zoom;
        }
        ensure_maxzoom_detail_reaches_render_max_zoom(
            &layer,
            contract.maxzoom_detail.get(unit).copied(),
        )?;
    }
    Ok(())
}

#[test]
fn a_contract_maxzoom_is_a_web_mercator_zoom_and_agrees_with_the_unit_it_bears(
) -> anyhow::Result<()> {
    for bad in [0, 23] {
        let mut value: Value = serde_json::from_str(CONTRACT_JSON)?;
        value["tile_max_zoom"]["parcels"] = json!(bad);
        assert!(BakeContract::parse(&value.to_string()).is_err(), "z{bad}");
    }
    // A born unit's first release is cut where its birth says; a second number would disagree.
    let mut value: Value = serde_json::from_str(CONTRACT_JSON)?;
    value["tile_max_zoom"]["zoning"] = json!(16);
    assert!(BakeContract::parse(&value.to_string()).is_err());
    Ok(())
}

#[tokio::test]
async fn a_run_past_its_budget_defers_the_partitions_left_and_the_next_run_bakes_only_those(
) -> anyhow::Result<()> {
    // Root ADR-0493: the national parcel bake (2026-10-13: GDAL 60 min and tippecanoe 109 min) does
    // not fit one 115-minute run; a run stops between partitions and the next one continues.
    let work = tempfile::tempdir()?;
    let root = work.path().join("parcels-partitions");
    let (_, parts) = partitioned(
        &[("p.jsonl", &["9999900101100010000", "9999910101100010000"])],
        &work.path().join("csv"),
    )?;
    let copy = |dir: PathBuf| async move {
        std::fs::copy(dir.join("served.csv"), dir.join("unit.pmtiles"))?;
        Ok(())
    };
    let past = std::time::Instant::now();
    let deferred = warm_partitions(work.path(), &root, &parts, "inputs", past, copy).await?;
    assert_eq!(
        deferred,
        Warmed::Deferred {
            baked: vec![],
            remaining: vec!["999990".to_owned(), "999991".to_owned()]
        }
    );
    // One partition already in the cache from an earlier run: only the other is baked.
    let first = partition_archive(&root, &parts[0], "inputs");
    std::fs::create_dir_all(first.parent().context("archive dir")?)?;
    std::fs::write(&first, b"earlier run")?;
    let later = std::time::Instant::now() + Duration::from_secs(3600);
    assert_eq!(
        warm_partitions(work.path(), &root, &parts, "inputs", later, copy).await?,
        Warmed::All
    );
    assert_eq!(std::fs::read(&first)?, b"earlier run");
    assert!(partition_archive(&root, &parts[1], "inputs").is_file());
    // The CSVs stay for the bake that joins the cached archives.
    assert!(parts.iter().all(|part| part.csv.is_file()));
    let (_, baked) = stub_bake(work.path(), &root, parts, "inputs").await?;
    assert!(baked.is_empty(), "{baked:?}");
    Ok(())
}

#[test]
fn the_joined_archive_is_named_by_the_partition_archives_it_joins_in_any_order() {
    // Root ADR-0576: a run finds the join an earlier run left for the same partitions, and a
    // partition baked anew (another archive name) gives another joined archive.
    let root = Path::new("/w/parcels-partitions");
    let one = ("11".to_owned(), root.join("11").join("aa.pmtiles"));
    let two = ("26".to_owned(), root.join("26").join("bb.pmtiles"));
    let joined = joined_archive(root, &[one.clone(), two.clone()]);
    assert_eq!(joined.parent(), Some(root.join("joined").as_path()));
    assert_eq!(joined, joined_archive(root, &[two.clone(), one.clone()]));
    let rebaked = ("26".to_owned(), root.join("26").join("cc.pmtiles"));
    assert_ne!(joined, joined_archive(root, &[one, rebaked]));
}

#[test]
fn the_join_left_for_the_next_run_reads_back_as_written() -> anyhow::Result<()> {
    let work = tempfile::tempdir()?;
    let root = work.path().join("parcels-partitions");
    assert_eq!(JoinNext::read(&root)?, None);
    let next = JoinNext {
        gold_snapshot: "99999".to_owned(),
        archives: vec![("11".to_owned(), root.join("11").join("aa.pmtiles"))],
    };
    next.write(&root)?;
    assert_eq!(JoinNext::read(&root)?, Some(next));
    Ok(())
}

/// W135: the AWS tiles task runs the installed tools on the work directory's own paths; the host
/// keeps its `docker run`, GDAL's program as the image's command and tippecanoe as its entry point.
#[test]
fn the_tools_run_in_their_containers_or_installed_on_the_work_directory() -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    let work = Path::new("/work/run");
    let args: Vec<OsString> = ["-o", "/w/unit.pmtiles", "-l", "/w", "/w/served.geojsons"]
        .map(OsString::from)
        .into();
    let (program, argv) = tool_command(
        ToolPlace::Installed,
        Tool::Tippecanoe,
        work,
        &contract.images.tippecanoe,
        None,
        &args,
    );
    assert_eq!(program, "tippecanoe");
    assert_eq!(
        argv,
        [
            OsString::from("-o"),
            work.join("unit.pmtiles").into_os_string(),
            OsString::from("-l"),
            OsString::from("/w"),
            work.join("served.geojsons").into_os_string(),
        ]
    );
    let (program, argv) = tool_command(
        ToolPlace::Installed,
        Tool::Ogr2ogr,
        work,
        &contract.images.gdal,
        None,
        &["--version".into()],
    );
    assert_eq!(
        (program, argv),
        ("ogr2ogr".into(), vec!["--version".into()])
    );

    let (program, argv) = tool_command(
        ToolPlace::Container,
        Tool::Ogr2ogr,
        work,
        &contract.images.gdal,
        None,
        &["--version".into()],
    );
    assert_eq!(program, "docker");
    let image = OsString::from(&contract.images.gdal.image);
    assert_eq!(
        argv[argv.len() - 3..],
        [image, "ogr2ogr".into(), "--version".into()]
    );
    let (_, argv) = tool_command(
        ToolPlace::Container,
        Tool::Tippecanoe,
        work,
        &contract.images.tippecanoe,
        None,
        &args,
    );
    assert_eq!(
        argv[argv.len() - 6..],
        [
            OsString::from(&contract.images.tippecanoe.image),
            "-o".into(),
            "/w/unit.pmtiles".into(),
            "-l".into(),
            "/w".into(),
            "/w/served.geojsons".into(),
        ]
    );

    assert_eq!(tool_place(None)?, ToolPlace::Container);
    assert_eq!(tool_place(Some("container".into()))?, ToolPlace::Container);
    assert_eq!(tool_place(Some("installed".into()))?, ToolPlace::Installed);
    for bad in ["", "docker", "Installed"] {
        assert!(tool_place(Some(bad.to_owned())).is_err(), "{bad}");
    }
    Ok(())
}

/// W135: both pinned tools carry the banner the bake checks before it runs them.
#[test]
fn both_tools_have_a_version_banner_the_bake_checks() -> anyhow::Result<()> {
    let contract = BakeContract::parse(CONTRACT_JSON)?;
    let said = |text: &str| std::process::Output {
        status: std::process::ExitStatus::default(),
        stdout: text.as_bytes().to_vec(),
        stderr: Vec::new(),
    };
    let gdal = contract.images.gdal.version_banner.as_deref();
    ensure_banner("ogr2ogr", &said("GDAL 3.10.2, released 2025/02/11\n"), gdal)?;
    assert!(ensure_banner("ogr2ogr", &said("GDAL 3.11.0, released 2025/05/09\n"), gdal).is_err());
    let tippecanoe = contract.images.tippecanoe.version_banner.as_deref();
    ensure_banner("tippecanoe", &said("tippecanoe v2.79.0\n"), tippecanoe)?;
    assert!(ensure_banner("tippecanoe", &said("tippecanoe v2.80.0\n"), None).is_err());
    Ok(())
}
