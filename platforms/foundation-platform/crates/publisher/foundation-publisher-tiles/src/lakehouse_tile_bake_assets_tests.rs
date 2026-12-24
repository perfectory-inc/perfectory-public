//! The cache's names and the side files the merge reads.

use super::*;

fn csv(dir: &Path, body: &str) -> anyhow::Result<PathBuf> {
    let path = dir.join(format!("{}.csv", Uuid::now_v7()));
    std::fs::write(&path, body)?;
    Ok(path)
}

#[test]
fn a_prefix_names_the_same_archive_while_its_rows_and_recipe_stand_still() -> anyhow::Result<()> {
    let dir = std::env::temp_dir().join(format!("tile-assets-{}", Uuid::now_v7()));
    std::fs::create_dir_all(&dir)?;
    let rows = "id,geometry\n9911,AA\n";
    let first = partition_key("parcels", "99", &csv(&dir, rows)?, "recipe-1")?;
    assert_eq!(
        first,
        partition_key("parcels", "99", &csv(&dir, rows)?, "recipe-1")?
    );
    assert!(first.starts_with("tiles/parcels/partitions/99/") && first.ends_with(".pmtiles"));
    assert_ne!(
        first,
        partition_key("parcels", "99", &csv(&dir, rows)?, "recipe-2")?
    );
    assert_ne!(
        first,
        partition_key(
            "parcels",
            "99",
            &csv(&dir, "id,geometry\n9912,AA\n")?,
            "recipe-1"
        )?
    );
    assert!(partition_key("parcels", "9/", &csv(&dir, rows)?, "recipe-1").is_err());
    assert!(cache_key("../x", "y").is_err());
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn a_merge_is_named_after_the_partitions_it_holds() -> anyhow::Result<()> {
    let part = |prefix: &str, key: &str| Partition {
        prefix: prefix.to_owned(),
        key: key.to_owned(),
        rows: 1,
        baked: false,
        snapshot: "7".to_owned(),
        input_version: "rows:1;digest_sum:1".to_owned(),
    };
    let one = merged_key("parcels", &[part("11", "a"), part("26", "b")])?;
    assert_eq!(
        one,
        merged_key("parcels", &[part("11", "a"), part("26", "b")])?
    );
    assert_ne!(
        one,
        merged_key("parcels", &[part("11", "a"), part("26", "c")])?
    );
    assert_eq!(
        sibling(&one, ".evidence.json").strip_suffix(".evidence.json"),
        one.strip_suffix(".pmtiles")
    );
    Ok(())
}

#[test]
fn the_id_side_file_reads_back_the_ids_it_wrote() -> anyhow::Result<()> {
    let ids = ServedIds::from_hashes(vec![id_hash("9911"), id_hash("9912"), u128::MAX])
        .map_err(|hash| anyhow::anyhow!("{hash}"))?;
    let back = ServedIds::from_hashes(ids_of(&ids_bytes(&ids))?)
        .map_err(|hash| anyhow::anyhow!("{hash}"))?;
    assert_eq!(back.digest(), ids.digest());
    assert!(ids_of(&[0_u8; 15]).is_err());
    Ok(())
}

fn prefix(prefix: &str, rows: usize, snapshot: &str, through: u64) -> (Partition, ServedSummary) {
    let summary = serde_json::from_value(serde_json::json!({
        "schema_version": SERVED_SUMMARY,
        "unit": "parcels",
        "feature_id_property": "pnu",
        "geometry_srid": 4326,
        "canonical_iceberg_snapshot_id": snapshot,
        "edits_through_change_seq": through,
        "served_row_count": rows,
        "status": "ready",
        "source_snapshot_id": "edition-1",
        "handoff_parts": [{"path": "part-00000.jsonl", "rows": rows, "sha256": "a".repeat(64)}],
    }))
    .expect("a served summary");
    let partition = Partition {
        prefix: prefix.to_owned(),
        key: format!("tiles/parcels/partitions/{prefix}/x.pmtiles"),
        rows,
        baked: true,
        snapshot: snapshot.to_owned(),
        input_version: format!("rows:{rows};digest_sum:{through}"),
    };
    (partition, summary)
}

fn whole(unit: &str, prefixes: Vec<(Partition, ServedSummary)>) -> anyhow::Result<ServedSummary> {
    let (partitions, summaries): (Vec<_>, Vec<_>) = prefixes.into_iter().unzip();
    unit_summary(unit, &partitions, summaries, "9")
}

#[test]
fn the_unit_summary_holds_every_prefix_of_one_snapshot() -> anyhow::Result<()> {
    let one = whole(
        "parcels",
        vec![prefix("99", 3, "7", 4), prefix("98", 2, "7", 9)],
    )?;
    assert_eq!(one.served_row_count, 5);
    assert_eq!(one.canonical_iceberg_snapshot_id, "9");
    assert_eq!(one.edits_through_change_seq, 9);
    let paths: Vec<_> = one
        .handoff_parts
        .iter()
        .map(|part| part.path.clone())
        .collect();
    assert_eq!(paths, ["99/part-00000.jsonl", "98/part-00000.jsonl"]);
    // Each prefix is read at the snapshot its archive was baked from (a prefix the head did not
    // change keeps its archive); the release names the head.
    let mixed = whole(
        "parcels",
        vec![prefix("99", 3, "7", 4), prefix("98", 2, "8", 4)],
    )?;
    assert_eq!(mixed.canonical_iceberg_snapshot_id, "9");
    assert_eq!(mixed.served_row_count, 5);
    assert!(whole("admin", vec![prefix("99", 3, "7", 4)]).is_err());
    let (mut lying, summary) = prefix("99", 3, "7", 4);
    lying.rows = 4;
    assert!(whole("parcels", vec![(lying, summary)]).is_err());
    let (mut other, summary) = prefix("99", 3, "7", 4);
    other.snapshot = "8".to_owned();
    assert!(whole("parcels", vec![(other, summary)]).is_err());
    assert!(whole("parcels", vec![]).is_err());
    let (bad, _) = prefix("99", 3, "../7", 4);
    assert!(summary_key(&bad).is_err());
    Ok(())
}

#[test]
fn layer_prefixes_make_a_unit_summary_of_every_part_and_no_silver_snapshot() -> anyhow::Result<()> {
    let layer = |code: &str, rows: usize| -> anyhow::Result<(Partition, ServedSummary)> {
        let summary = serde_json::from_value(serde_json::json!({
            "schema_version": SERVED_SUMMARY,
            "handoff_parts": [{"path": "part-00000.jsonl", "rows": rows, "sha256": "b".repeat(64)}],
            "unit": "zoning",
            "feature_id_property": "zone_id",
            "geometry_srid": 4326,
            "canonical_iceberg_snapshot_id": "7",
            "edits_through_change_seq": 0,
            "served_row_count": rows,
            "status": "ready",
        }))?;
        let partition = Partition {
            prefix: code.to_owned(),
            key: format!("tiles/zoning/partitions/{code}/x.pmtiles"),
            rows,
            baked: true,
            snapshot: "7".to_owned(),
            input_version: format!("rows:{rows};digest_sum:1"),
        };
        Ok((partition, summary))
    };
    let one = whole("zoning", vec![layer("D124", 3)?, layer("D126", 2)?])?;
    assert_eq!(one.served_row_count, 5);
    assert_eq!(one.canonical_iceberg_snapshot_id, "9");
    let paths: Vec<_> = one
        .handoff_parts
        .iter()
        .map(|part| part.path.as_str())
        .collect();
    assert_eq!(paths, ["D124/part-00000.jsonl", "D126/part-00000.jsonl"]);
    assert!(one.bound_silver_snapshot().is_none());
    // A layer that names a Silver snapshot is refused: only the parcels bake binds one.
    let (parcel, mut named) = prefix("D127", 1, "7", 0);
    named.unit = "zoning".to_owned();
    named.feature_id_property = "zone_id".to_owned();
    assert!(whole("zoning", vec![layer("D124", 3)?, (parcel, named)]).is_err());
    Ok(())
}

#[test]
fn a_merge_takes_only_every_prefix_of_the_head_at_the_head_s_version() {
    let (eleven, _) = prefix("11", 3, "7", 4);
    let (twelve, _) = prefix("12", 2, "7", 9);
    let head = |versions: &[(&str, String)]| Head {
        snapshot: "9".to_owned(),
        versions: versions
            .iter()
            .map(|(prefix, version)| ((*prefix).to_owned(), version.clone()))
            .collect(),
    };
    let current = head(&[
        ("11", eleven.input_version.clone()),
        ("12", twelve.input_version.clone()),
    ]);
    assert_eq!(behind(&current, &[eleven.clone(), twelve.clone()]), None);
    let moved = head(&[
        ("11", "rows:4;digest_sum:1".to_owned()),
        ("12", twelve.input_version.clone()),
    ]);
    assert!(behind(&moved, &[eleven.clone(), twelve.clone()])
        .is_some_and(|why| why.starts_with("11: baked at")));
    let missing = head(&[
        ("11", eleven.input_version.clone()),
        ("12", twelve.input_version.clone()),
    ]);
    assert!(
        behind(&missing, std::slice::from_ref(&eleven)).is_some_and(|why| why == "12: not baked")
    );
    let gone = head(&[("11", eleven.input_version.clone())]);
    assert!(behind(&gone, &[eleven, twelve])
        .is_some_and(|why| why.contains("12: the head holds no row")));
}

/// One handoff per unit and the archive name it is given.
fn names() -> anyhow::Result<Vec<String>> {
    let units: [(&str, &str, i32, (u8, u8), &[&str]); 4] = [
        ("admin", "admin_code", 5186, (6, 16), &["level", "name"]),
        (
            "complex",
            "complex_id",
            5186,
            (6, 16),
            &["official_complex_code"],
        ),
        ("parcels", "pnu", 5186, (13, 16), &["jimok"]),
        (
            "zoning",
            "zone_id",
            4326,
            (10, 17),
            &["layer_code", "layer_name", "zone_code", "zone_name"],
        ),
    ];
    let mut names = Vec::new();
    for (unit, id, srid, (min, max), properties) in units {
        let dir = std::env::temp_dir().join(format!("tile-names-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&dir)?;
        let mut text = String::new();
        for row in 0..3 {
            let values: BTreeMap<&str, String> = properties
                .iter()
                .map(|name| (*name, format!("합성 \"{name}\", {row}")))
                .collect();
            let line = serde_json::json!({
                "feature_id": format!("9999{row}"), "properties": values,
                "geometry_wkb_hex": format!("010600000{row}"), "geometry_srid": srid,
                "origin": "source"
            });
            text.push_str(&line.to_string());
            text.push('\n');
        }
        std::fs::write(dir.join("part-00000.jsonl"), &text)?;
        let summary: ServedSummary = serde_json::from_value(serde_json::json!({
            "schema_version": SERVED_SUMMARY,
            "handoff_parts": [{"path": "part-00000.jsonl", "rows": 3,
                "sha256": format!("{:x}", Sha256::digest(text.as_bytes()))}],
            "unit": unit, "feature_id_property": id, "geometry_srid": srid,
            "canonical_iceberg_snapshot_id": "1", "edits_through_change_seq": 0,
            "served_row_count": 3, "status": "ready",
        }))?;
        let prepared = prepare_handoff(&summary, &dir, Vec::new())?;
        let (config, contract) = with_contract(config(unit)?)?;
        let layer = ServedLayer {
            source_layer: unit.to_owned(),
            feature_id_property: id.to_owned(),
            tile_min_zoom: min,
            tile_max_zoom: config.tile_max_zoom.unwrap_or(max),
            render_max_zoom: 22,
            properties: prepared.columns.clone(),
        };
        let inputs = bake_inputs(&contract.images, srid, &layer, &prepared.columns, &config);
        let csv = csv(&dir, std::str::from_utf8(&prepared.csv)?)?;
        names.push(partition_key(unit, "99", &csv, &inputs)?);
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(names)
}

fn config(unit: &str) -> anyhow::Result<Config> {
    Ok(Config {
        unit_key: unit.to_owned(),
        served_handoff: PathBuf::new(),
        work_root: PathBuf::new(),
        public_tiles_base_url: String::new(),
        operator_staff_id: StaffId::new(Uuid::now_v7()),
        build_idempotency_key: String::new(),
        promote_idempotency_key: String::new(),
        tool_timeout: Duration::from_secs(1),
        edit_store: None,
        maxzoom_detail: None,
        feature_min_zoom: None,
        low_zoom_generalization: None,
        tile_bytes_budget: None,
        tile_max_zoom: None,
    })
}

#[test]
fn the_names_of_the_four_units() -> anyhow::Result<()> {
    assert_eq!(
        names()?,
        [
            "tiles/admin/partitions/99/1f79bf42f217cd464ea1174f12453fea285ea5fca36ea02cdaac633d4f3323ff.pmtiles",
            "tiles/complex/partitions/99/01c30ad8b7246d40eaae7d3107f6b7f7c1b8712a959b2c48fc71edfb82990b71.pmtiles",
            "tiles/parcels/partitions/99/5c87ff922e91b20355bb1393fa92c1851d56915bf2f513c98913348af4a69297.pmtiles",
            "tiles/zoning/partitions/99/2d14a979bd4c44a19abf6a4bafe4c45936872c314cc9fdd63934319d6a94fd15.pmtiles",
        ]
    );
    Ok(())
}
