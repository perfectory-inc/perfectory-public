use super::*;

/// A table whose releases the Silver refresh compares, and one a lane of its own appends whole.
const EXPORTED: &str = "title: t\nrow: r\nabsent: []\ncovers: {since: s, file: day, every: e}\nkey: [pk]\ncommand: \
    export-a-silver-handoff\nversions:\n  latest: {newest_first: [valid_from, ingested_at_utc], removal: row_state}\nloads: \
    {run: source_snapshot_id}\nreads:\n  unit: {bronze: hubgokr__unit}\ncolumns:\n  pk: {meaning: m, required: true}\n  \
    valid_from: {type: timestamp, meaning: m}\n  source_snapshot_id: {required: true}\n  ingested_at_utc: {type: \
    timestamp}\n  row_state: {}\nrun: {}\n";
const APPENDED: &str = "title: t\nrow: r\nabsent: []\ncovers: {since: s, file: day, every: e}\nkey: [pnu]\ncommand: \
    run-a-load\nversions:\n  edition: {column: source_snapshot_id, newest_first: [ingested_at_utc], read: newest}\nloads: \
    {object: source_record_id}\npnu_from: f\nreads:\n  lots: {bronze: vworldkr__lot}\ncolumns:\n  pnu: {meaning: m, \
    required: true}\n  geometry_wkb: {type: binary, meaning: m}\n  geometry_checksum_sha256: {}\n  source_record_id: {}\n  \
    source_snapshot_id: {}\n  ingested_at_utc: {type: timestamp}\nrun: {job: a_load}\n";

/// What a folder makes: its lane, what the refresh reads of it, and its table's constant.
#[derive(Debug)]
struct Made {
    lane: Option<(String, Value)>,
    document: Value,
    constant: String,
}

fn made(definition: &str) -> anyhow::Result<Made> {
    let definition = Definition::read(definition)?;
    let loaded = Loaded::of("silver/a_table", &definition)?;
    Ok(Made {
        lane: loaded.lane(),
        document: loaded.source_document(),
        constant: loaded.constant(),
    })
}

#[test]
fn an_export_is_a_lane_of_the_refresh_which_reads_what_its_folder_says() -> anyhow::Result<()> {
    let Made {
        lane,
        document,
        constant,
    } = made(EXPORTED)?;
    let (job, lane) = lane.context("a lane")?;
    assert_eq!(job, "silver_refresh_a_table");
    assert_eq!(lane["command"], "run-silver-refresh");
    assert_eq!(lane["environment"], json!({"LANE": "a-table"}));
    let refresh = json!({
        "lane": "a-table", "table": "silver.a_table", "export": "export-a-silver-handoff",
        "roles": {"unit": "hubgokr__unit"}, "compare": {"bucket_prefix_length": 2},
    });
    assert_eq!(
        document,
        json!({"schema_version": 1, "silver_refresh": refresh})
    );
    for said in [
        r#"key: &["pk"]"#,
        r#"removal_column: Some("row_state")"#,
        "keep_ties: true",
        r#"LakehouseLoadUnit::Run { column: "source_snapshot_id" }"#,
    ] {
        assert!(constant.contains(said), "{said}\n{constant}");
    }

    let whole =
        "{called: units, job: units, compared_by: 3, rows_per_part: 9, keeps: true, disk_max: 8G}";
    let Made { lane, document, .. } = made(&EXPORTED.replace("run: {}", &format!("run: {whole}")))?;
    let (job, lane) = lane.context("a lane")?;
    assert_eq!(
        (job.as_str(), &lane["role"]),
        ("units", &json!("silver-units"))
    );
    assert_eq!(document["handoff_prefix"], "work/hubgokr__unit");
    assert_eq!(document["silver_refresh"]["export_chunk_rows"], 9);
    assert_eq!(
        document["silver_refresh"]["compare"]["bucket_prefix_length"],
        3
    );
    Ok(())
}

#[test]
fn a_release_of_a_file_a_region_is_whole_when_each_of_them_is_there() -> anyhow::Result<()> {
    let by_region = APPENDED
        .replace("run-a-load", "export-a-silver-handoff")
        .replace("job: a_load", "same_within_metres: 0.1")
        .replace(
            "{bronze: vworldkr__lot}",
            "{bronze: vworldkr__lot, member: 'AL_D{region}_00_{vintage}.shp', regions: ['032', '036'], pending: ['036']}",
        );
    let Made { lane, document, .. } = made(&by_region)?;
    assert_eq!(lane.context("a lane")?.1["editions"], true);
    assert_eq!(document["handoff_prefix"], "work/vworldkr__lot");
    let refresh = &document["silver_refresh"];
    assert_eq!(
        refresh["member_name"],
        r"^AL_D(?P<region>[0-9]{3})_00_(?P<vintage>[0-9]{8})\.shp$"
    );
    assert_eq!(
        refresh["completeness"],
        json!({"load_granularity": "listed", "regions": ["032", "036"]})
    );
    assert_eq!(refresh["compare"]["geometry_tolerance"]["metres"], 0.1);
    assert!(refresh.get("roles").is_none());
    assert!(made(&by_region.replace("'036'], p", "'36'], p")).is_err());
    assert!(made(&by_region.replace("pending: ['036']", "pending: ['054']")).is_err());
    Ok(())
}

#[test]
fn a_zip_of_the_nation_is_whole_by_the_sido_of_the_code_list_and_its_changes_are_another_source(
) -> anyhow::Result<()> {
    let nation = APPENDED
        .replace("run-a-load", "export-a-silver-handoff")
        .replace("job: a_load", "called: lots")
        .replace(
            "{bronze: vworldkr__lot}",
            "{bronze: vworldkr__lot, member: 'lot_{sido}.txt'}",
        )
        .replace(
            "reads:\n",
            "reads:\n  changes: {bronze: vworldkr__lot_daily}\n",
        );
    let Made { lane, document, .. } = made(&nation)?;
    assert_eq!(lane.context("a lane")?.1["editions"], true);
    assert_eq!(document["handoff_prefix"], "work/vworldkr__lot_lots");
    let refresh = &document["silver_refresh"];
    assert_eq!(refresh["source"], "vworldkr__lot");
    assert_eq!(refresh["changes_source"], "vworldkr__lot_daily");
    assert_eq!(refresh["member_name"], r"^lot_[a-z]+\.txt$");
    assert_eq!(
        refresh["completeness"],
        json!({"load_granularity": "national", "count": 1, "regions_from": "silver.legal_dong_code"})
    );
    for (from, to) in [
        ("lot_{sido}.txt'", "lot_{sido}.txt', regions: ['11']"),
        ("lot_{sido}.txt", "lot.txt"),
        ("changes:", "other:"),
        (
            "vworldkr__lot_daily}",
            "vworldkr__lot_daily, member: 'day_{sido}.txt'}",
        ),
    ] {
        assert!(nation.contains(from), "{from}");
        assert!(made(&nation.replace(from, to)).is_err(), "{to}");
    }
    Ok(())
}

#[test]
fn a_command_of_its_own_is_given_what_it_reads_and_nothing_to_write() -> anyhow::Result<()> {
    let whole = APPENDED
        .replace("run: {job: a_load}", "run: {job: a_load, called: lots, size: small, after_whole: a_collect}")
        .replace("reads:\n", "contracts: {rules: config/rules.json}\nreads:\n  kept: {control: lots/accepted}\n  codes: \
            {table: silver.code, head_only: true}\n");
    let Made { lane, constant, .. } = made(&whole)?;
    let (job, lane) = lane.context("a lane")?;
    assert_eq!(
        (job.as_str(), &lane["role"]),
        ("a_load", &json!("silver-lots"))
    );
    assert_eq!(
        (&lane["command"], &lane["size"]),
        (&json!("run-a-load"), &json!("small"))
    );
    assert_eq!(
        lane["read_prefixes"],
        json!(["bronze/source=vworldkr__lot/", "control/lots/accepted/"])
    );
    assert_eq!(lane["write_prefixes"], json!([]));
    assert_eq!(
        lane["platform_files"],
        json!({"RULES": "config/rules.json"})
    );
    assert_eq!(lane["after_whole"]["collector"], "a_collect");
    assert!(
        constant.contains("LakehouseEditionRead::Newest"),
        "{constant}"
    );

    // A table another's run makes is no lane; its rows may be what happened, which none replaces.
    let editions =
        "\n  edition: {column: source_snapshot_id, newest_first: [ingested_at_utc], read: newest}";
    let other = APPENDED
        .replace("{job: a_load}", "{with: another_table}")
        .replace(editions, " events");
    let Made { lane, constant, .. } = made(&other)?;
    assert!(lane.is_none());
    assert!(
        constant.contains("LakehouseRowVersions::Events"),
        "{constant}"
    );
    Ok(())
}

#[test]
fn a_folder_that_leaves_its_rows_or_its_lane_unsaid_is_refused() {
    for (definition, from, to) in [
        (EXPORTED, "versions:\n  latest: {newest_first: [valid_from, ingested_at_utc], removal: row_state}\n", ""),
        (EXPORTED, "loads: {run: source_snapshot_id}\n", ""),
        (EXPORTED, "{run: source_snapshot_id}", "{run: source_snapshot_id, object: pk}"),
        (EXPORTED, "{run: source_snapshot_id}", "{run: elsewhere}"),
        (EXPORTED, "removal: row_state", "removal: elsewhere"),
        (EXPORTED, "pk: {meaning: m,", "pk: {"),
        (EXPORTED, "pk: {meaning: m,", "pk: {from: 0, meaning: m,"),
        (EXPORTED, "{bronze: hubgokr__unit}", "{table: silver.unit}"),
        (EXPORTED, "{bronze: hubgokr__unit}", "{bronze: hubgokr__unit, head_only: true}"),
        (EXPORTED, "{bronze: hubgokr__unit}", "{bronze: hubgokr__unit, columns: [pk]}"),
        (EXPORTED, "run: {}", "run: {size: small}"),
        (EXPORTED, "run: {}", "run: {same_within_metres: 0.1}"),
        (EXPORTED, "run: {}\n", ""),
        (EXPORTED, "export-a", "load-a"),
        (EXPORTED, "loads:", "partition: [elsewhere]\nloads:"),
        (EXPORTED, "loads:", "partition: [\"bucket(16, elsewhere)\"]\nloads:"),
        (EXPORTED, "loads:", "partition: [bucket(16, pk)]\nloads:"),
        // A number that is a parcel's says how, and only such a one.
        (EXPORTED, "loads:", "pnu_from: f\nloads:"),
        (APPENDED, "pnu_from: f\n", ""),
        (APPENDED, "{job: a_load}", "{}"),
        (APPENDED, "{job: a_load}", "{job: a_load, each_day: true}"),
        (APPENDED, "{job: a_load}", "{job: a_load, compared_by: 2}"),
        (APPENDED, "{job: a_load}", "{job: a_load, with: another_table}"),
    ] {
        assert!(definition.contains(from), "{from}");
        let changed = definition.replacen(from, to, 1);
        assert!(made(&changed).is_err(), "{changed}");
    }
}
