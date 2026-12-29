//! The plan, the diff and the fingerprint of a versions table's commit, on `DuckDB` tables.

use std::collections::{BTreeMap, BTreeSet};

use lakehouse_domain::industrial_complex_lakehouse_contracts;
use lakehouse_infrastructure::IcebergSnapshotSummary;

use super::*;

fn snapshot(id: i64, summary: &[(&str, &str)]) -> IcebergSnapshotSummary {
    IcebergSnapshotSummary {
        snapshot_id: id,
        timestamp_ms: None,
        summary: summary
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
    }
}

#[test]
fn the_base_is_the_newest_commit_that_records_the_sequence_past_compactions() -> anyhow::Result<()>
{
    let built = [
        (VERSION_SEQ_PROPERTY, "7"),
        (CODE_VERSION_PROPERTY, "c"),
        (CURRENT_RECORDS_PROPERTY, "3"),
        (FINGERPRINT_PROPERTY, "rows:3;digest_sum:42"),
        (SOURCE_SNAPSHOTS_PROPERTY, r#"{"silver.a":"11"}"#),
        ("total-records", "5"),
    ];
    let history = [
        snapshot(3, &[("operation", "replace"), ("total-records", "5")]),
        snapshot(2, &built),
        snapshot(1, &[(VERSION_SEQ_PROPERTY, "6")]),
    ];
    let found = base(&history)?.context("a base")?;
    assert_eq!((found.snapshot_id, found.version_seq), (2, 7));
    assert_eq!(found.pins, BTreeMap::from([("silver.a".to_owned(), 11)]));
    assert_eq!(found.fingerprint, (3, 42));
    // A new table, or one with no row, starts at nothing.
    assert_eq!(base(&[])?, None);
    assert_eq!(base(&[snapshot(1, &[("total-records", "0")])])?, None);
    // Rows and no sequence: the order cannot be continued.
    assert!(base(&[snapshot(1, &[("total-records", "4")])]).is_err());
    Ok(())
}

#[test]
fn a_run_is_named_by_its_inputs_code_and_edition() -> anyhow::Result<()> {
    let pins = BTreeMap::from([("silver.a".to_owned(), 11_i64), ("silver.b".to_owned(), 12)]);
    let one = run_id(
        lakehouse_domain::TableName::fixture("gold.t_versions"),
        &pins,
        "c",
        "e",
    );
    assert_eq!(
        one,
        run_id(
            lakehouse_domain::TableName::fixture("gold.t_versions"),
            &pins,
            "c",
            "e"
        )
    );
    assert_ne!(
        one,
        run_id(
            lakehouse_domain::TableName::fixture("gold.t_versions"),
            &pins,
            "d",
            "e"
        )
    );
    assert!(one.starts_with("gold-t_versions-") && !one.contains(','));
    assert_eq!(
        pins_property(&pins)?,
        r#"{"silver.a":"11","silver.b":"12"}"#
    );
    Ok(())
}

fn digest(n: u32) -> String {
    format!("{n:015x}{}", "0".repeat(49))
}

#[test]
fn only_changed_keys_are_appended_and_a_key_that_left_gets_a_marker() -> anyhow::Result<()> {
    // The 실거래 versions table took the name of the Gold it replaced: its
    // contract is the one listed, and its content is every column but the two it adds.
    let versions = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == "gold.parcel_real_transaction")
        .context("a by-PNU versions table")?;
    let content: Vec<&'static str> = versions
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| !["version_seq", "row_state"].contains(name))
        .collect();
    let connection = foundation_publisher_silver::duckdb::Connection::open_in_memory()?;
    let columns = content
        .iter()
        .map(|name| {
            let kind = if *name == "transaction_total" {
                "BIGINT"
            } else {
                "VARCHAR"
            };
            format!("{name} {kind}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!("CREATE TABLE built ({columns});"))?;
    let row = |pnu: &str, n: u32| {
        let values = content
            .iter()
            .map(|name| match *name {
                "pnu" | "place_id" => format!("'{pnu}'"),
                "row_digest" => format!("'{}'", digest(n)),
                "transaction_total" => "1".to_owned(),
                "source_snapshot_id" => "'s2'".to_owned(),
                "published_at_utc" => "'t2'".to_owned(),
                _ => "'x'".to_owned(),
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("({values})")
    };
    // The head's current rows: a (1), b (2), c (3). The build: a unchanged, b changed, d new.
    connection.execute_batch(&format!(
        "INSERT INTO built VALUES {}, {}, {};",
        row("9999910100100010000", 1),
        row("9999910100100020000", 9),
        row("9999910100100040000", 4),
    ))?;
    let mut commit = Commit {
        table: lakehouse_domain::TableName::fixture("gold.parcel_real_transaction"),
        versions,
        content_columns: content.clone(),
        head: None,
        base: None,
        version_seq: 1,
        source_snapshot_id: "s2".to_owned(),
        published_at_utc: "t2".to_owned(),
        appended_columns: None,
    };
    // Each parcel here is the place of its number.
    assert_eq!(commit.key()?, ["place_id"]);
    // A first commit: every key is new.
    let first = diff(&connection, &commit, "TRUE")?;
    assert_eq!((first.added, first.changed, first.removed), (3, 0, 0));
    // Its row account: three keys of 시도 99 read, nothing of the head replaced.
    assert_eq!(first.by_group, BTreeMap::from([("99".to_owned(), [3, 0])]));
    assert_eq!(
        first.account(commit.versions).to_json()["groups"],
        serde_json::json!({"99": {"read": 3, "dropped": {}, "replaced": 0}})
    );
    let ((rows, _), current) = after(&connection, &commit, &first)?;
    assert_eq!((rows, current), (3, 3));

    // A later commit over a head whose current rows are a (1), b (2), c (3): `diff` reads the head
    // through the catalog, so the head's rows are put in place here and the same statement runs.
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE current_rows AS SELECT * FROM built WHERE FALSE; \
         INSERT INTO current_rows VALUES {}, {}, {};",
        row("9999910100100010000", 1),
        row("9999910100100020000", 2),
        row("9999910100100030000", 3),
    ))?;
    commit.version_seq = 2;
    commit.base = Some(Base {
        snapshot_id: 1,
        version_seq: 1,
        pins: BTreeMap::new(),
        currents: BTreeMap::new(),
        code_version: "c".to_owned(),
        served_edition: None,
        current_records: 3,
        fingerprint: (3, 1 + 2 + 3),
    });
    connection.execute_batch(&appended_sql(&commit)?)?;
    let changes = connection
        .prepare("SELECT pnu, change, row_state FROM appended ORDER BY pnu")?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        changes,
        [
            ("9999910100100020000".to_owned(), "changed".to_owned(), None),
            (
                "9999910100100030000".to_owned(),
                "removed".to_owned(),
                Some("removed".to_owned())
            ),
            ("9999910100100040000".to_owned(), "added".to_owned(), None),
        ]
    );
    let counted = Diff {
        built: 3,
        added: 1,
        changed: 1,
        removed: 1,
        ended: 0,
        current_in_range: 3,
        by_group: BTreeMap::from([("99".to_owned(), [3, 3])]),
    };
    let ((rows, sum), current) = after(&connection, &commit, &counted)?;
    // a (1) stays, b 2 -> 9, c (3) leaves, d (4) arrives: 1 + 9 + 4.
    assert_eq!((rows, sum, current), (3, 14, 3));
    assert_eq!(fingerprint_text((rows, sum)), "rows:3;digest_sum:14");
    Ok(())
}

/// Of the rows a build no longer holds, those of a merged or closed lot went with it; one of a place that stands was lost.
#[test]
fn a_removed_row_is_ended_only_with_its_place() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE standing AS SELECT * FROM (VALUES ('stands'), ('changes')) AS t(place_id);
         CREATE TABLE appended AS SELECT * FROM (VALUES
             ('merged', 'removed'), ('stands', 'removed'), (NULL, 'removed'), ('changes', 'changed'), ('new', 'added')
         ) AS t(place_id, change);",
    )?;
    assert_eq!(ended(&connection, "standing")?, 1);
    Ok(())
}

/// A table kept per place: a parcel whose number moved is the place it was, so it is one changed row and leaves no
/// marker under the old number. The files are laid out by the number all the same, a 시도 each.
#[test]
fn a_place_whose_number_moved_is_one_changed_row_and_leaves_no_marker() -> anyhow::Result<()> {
    let versions = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == "gold.parcel_factory")
        .context("the factories versions table")?;
    let content_columns: Vec<&'static str> = versions
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| !["version_seq", "row_state"].contains(name))
        .collect();
    let columns = table_columns(versions, &content_columns);
    let commit = Commit {
        table: lakehouse_domain::TableName::fixture("gold.parcel_factory"),
        versions,
        content_columns,
        head: None,
        base: None,
        version_seq: 2,
        source_snapshot_id: "s2".to_owned(),
        published_at_utc: "t2".to_owned(),
        appended_columns: None,
    };
    assert_eq!(commit.key()?, ["place_id"]);
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let connection = stage.connection();
    connection.execute_batch(&format!(
        "CREATE TABLE current_rows ({columns}); CREATE TABLE built ({columns});"
    ))?;
    // `b` moved to another 시도 with its whole 동, `c` is as it was, `a` is new.
    for (table, place, pnu, n) in [
        ("current_rows", "b", "9801", 1),
        ("current_rows", "c", "9902", 2),
        ("built", "b", "9903", 3),
        ("built", "c", "9902", 2),
        ("built", "a", "9904", 4),
    ] {
        connection.execute(
            &format!(
                "INSERT INTO {table} (place_id, place_unit, pnu, factories_json, row_digest) \
                 VALUES (?, '9801', ?, '[]', ?)"
            ),
            foundation_publisher_silver::duckdb::params![place, pnu, digest(n)],
        )?;
    }
    connection.execute_batch(&appended_sql(&commit)?)?;
    let read = |sql: &str| -> anyhow::Result<Vec<(String, String, String)>> {
        Ok(connection
            .prepare(sql)?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?)
    };
    let found = |rows: &[(&str, &str, &str)]| -> Vec<(String, String, String)> {
        rows.iter()
            .map(|(place, pnu, what)| ((*place).to_owned(), (*pnu).to_owned(), (*what).to_owned()))
            .collect()
    };
    assert_eq!(
        read("SELECT place_id, pnu, change FROM appended ORDER BY place_id")?,
        found(&[("a", "9904", "added"), ("b", "9903", "changed")])
    );
    let shape = foundation_publisher_core::lakehouse_data_commit::TableShape {
        location: "s3://bucket/gold/parcel_factory".to_owned(),
        fields: versions
            .columns
            .iter()
            .zip(1..)
            .map(
                |(column, id)| foundation_publisher_core::lakehouse_data_commit::TableField {
                    id,
                    name: column.name.to_owned(),
                    required: false,
                    element_id: None,
                },
            )
            .collect(),
    };
    let files = super::stage(&stage, &shape, "run", versions)?;
    let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["run-99"]);
    let path = files[0].local_path.to_string_lossy().replace('\\', "/");
    assert_eq!(
        read(&format!(
            "SELECT place_id, pnu, place_unit FROM read_parquet('{path}')"
        ))?,
        found(&[("b", "9903", "9801"), ("a", "9904", "9801")])
    );
    Ok(())
}

/// A Gold outside the by-PNU lanes (the steward queue): a key of two columns and the `row_digest`
/// its versions table adds, which the producer computes over the content but the stamps, so a row
/// that differs only in its stamp is not appended again.
#[test]
fn a_table_outside_the_lanes_appends_by_its_digest_and_its_whole_key() -> anyhow::Result<()> {
    let versions = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == "gold.lineage_review_queue")
        .context("the steward queue's versions table")?;
    let content: Vec<&'static str> = versions
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| !["version_seq", "row_state"].contains(name))
        .collect();
    assert!(content.contains(&"row_digest"));
    let row = |unit: &str, subject: &str, id: &str, status: &str, digest: &str, day: u32| {
        format!(
            "('{unit}', '{subject}', '{id}', '{status}', '[]', 'e', NULL, NULL, \
             TIMESTAMPTZ '2099-01-0{day} 00:00:00+00', '{digest}')"
        )
    };
    let connection = foundation_publisher_silver::duckdb::Connection::open_in_memory()?;
    connection.execute_batch(&format!(
        "CREATE TABLE built (unit VARCHAR, subject_code VARCHAR, item_id VARCHAR, status VARCHAR, \
           candidates_json VARCHAR, evidence_etag VARCHAR, from_snapshot_id VARCHAR, \
           to_snapshot_id VARCHAR, published_at_utc TIMESTAMPTZ, row_digest VARCHAR); \
         CREATE TABLE current_rows AS SELECT * FROM built WHERE FALSE; \
         INSERT INTO current_rows VALUES {}, {}, {}; \
         INSERT INTO built VALUES {}, {}, {};",
        row("parcel", "9999910100100010000", "i1", "pending", "d1", 1),
        row("parcel", "9999910100100020000", "i2", "pending", "d2", 1),
        row(
            "place_reference",
            "9999910100100010000",
            "i3",
            "steward",
            "d3",
            1
        ),
        // i1 differs only in its stamp: the same digest.
        row("parcel", "9999910100100010000", "i1", "pending", "d1", 2),
        row(
            "parcel",
            "9999910100100020000",
            "i2",
            "needs_review",
            "d9",
            2
        ),
        row(
            "place_reference",
            "9999910100100020000",
            "i4",
            "steward",
            "d4",
            2
        ),
    ))?;
    let commit = Commit {
        table: lakehouse_domain::GOLD_LINEAGE_REVIEW_QUEUE.table_name,
        versions,
        content_columns: content,
        head: Some(1),
        base: None,
        version_seq: 2,
        source_snapshot_id: "s2".to_owned(),
        published_at_utc: "2099-01-02T00:00:00Z".to_owned(),
        appended_columns: None,
    };
    assert_eq!(commit.key()?, ["unit", "subject_code"]);
    connection.execute_batch(&appended_sql(&commit)?)?;
    let changes = connection
        .prepare(
            "SELECT unit, subject_code, change, CAST(published_at_utc AS VARCHAR) FROM appended \
             ORDER BY unit, subject_code",
        )?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    // i1 is not appended; the same PNU under another unit is another key.
    assert_eq!(changes.len(), 3);
    let (changed, removed, added) = (&changes[0], &changes[1], &changes[2]);
    assert_eq!(
        (changed.1.as_str(), changed.2.as_str()),
        ("9999910100100020000", "changed")
    );
    assert_eq!(
        (removed.0.as_str(), removed.1.as_str(), removed.2.as_str()),
        ("place_reference", "9999910100100010000", "removed")
    );
    assert_eq!(
        (added.0.as_str(), added.1.as_str(), added.2.as_str()),
        ("place_reference", "9999910100100020000", "added")
    );
    // The removal marker carries this commit's stamp as the column's type.
    assert!(removed.3.starts_with("2099-01-02"));
    Ok(())
}

#[test]
fn a_partition_splits_files_by_the_sido_of_the_pnu_or_by_its_identity_column() {
    assert_eq!(
        partition_expression("truncate(2, pnu)").ok().as_deref(),
        Some("substr(pnu, 1, 2)")
    );
    assert_eq!(partition_expression("unit").ok().as_deref(), Some("unit"));
    assert!(partition_expression("bucket(4, item_id)").is_err());
}

fn build_tag(snapshot_id: i64) -> lakehouse_infrastructure::IcebergSnapshotRef {
    lakehouse_infrastructure::IcebergSnapshotRef {
        snapshot_id,
        kind: "tag".to_owned(),
    }
}

#[test]
fn a_lane_serving_the_replaced_table_shadows_its_build_tags_inputs() -> anyhow::Result<()> {
    let history = [
        snapshot(9, &[("operation", "replace")]),
        snapshot(
            8,
            &[
                (
                    SOURCE_SNAPSHOTS_PROPERTY,
                    r#"{"silver.a":"11","silver.b":"12"}"#,
                ),
                (SERVED_EDITION_PROPERTY, "vworld-202611"),
            ],
        ),
    ];
    let found = shadow(
        "gold.parcel_energy_use",
        "gold.parcel_energy",
        Some(&build_tag(8)),
        &history,
    )?
    .context("a shadow")?;
    assert_eq!(found.replaced, "gold.parcel_energy");
    assert_eq!(found.build, 8);
    assert_eq!(
        found.pins,
        BTreeMap::from([("silver.a".to_owned(), 11), ("silver.b".to_owned(), 12)])
    );
    assert_eq!(found.served_edition.as_deref(), Some("vworld-202611"));
    Ok(())
}

#[test]
fn a_lane_serving_its_versions_table_has_no_shadow() -> anyhow::Result<()> {
    assert_eq!(
        shadow(
            "gold.parcel_energy_use",
            "gold.parcel_energy_use",
            None,
            &[]
        )?,
        None
    );
    Ok(())
}

#[test]
fn a_shadow_refuses_what_it_cannot_compare_with() {
    let pinned = [snapshot(
        8,
        &[(SOURCE_SNAPSHOTS_PROPERTY, r#"{"silver.a":"11"}"#)],
    )];
    let unpinned = [snapshot(8, &[("operation", "append")])];
    for (served, tag, history, says) in [
        ("gold.y", Some(build_tag(8)), &pinned[..], "neither"),
        (
            "gold.parcel_energy",
            None,
            &pinned[..],
            "no foundation-gold-build tag",
        ),
        (
            "gold.parcel_energy",
            Some(build_tag(7)),
            &pinned[..],
            "not in its main lineage",
        ),
        (
            "gold.parcel_energy",
            Some(build_tag(8)),
            &unpinned[..],
            "records no",
        ),
    ] {
        let error = shadow("gold.parcel_energy_use", served, tag.as_ref(), history)
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(error.contains(says), "{served} {tag:?}: {error}");
    }
}

/// The steward queue's Spark jobs record their pins under their own properties and tag no build:
/// the shadow is the replaced table's head, each input at the newest snapshot its history records,
/// and an input it never named at its head.
fn coverage(counts: &[(&str, u64)]) -> Coverage {
    counts
        .iter()
        .map(|(region, present)| (("x_json".to_owned(), (*region).to_owned()), *present))
        .collect()
}

const BOUND: CoverageBound = CoverageBound {
    max_drop_fraction: 0.05,
    noise_sigmas: 4.0,
};

#[test]
fn a_build_that_empties_one_sido_is_refused_though_the_whole_holds() {
    let served = coverage(&[("11", 50_000), ("26", 2_000)]);
    let built = coverage(&[("11", 50_000), ("26", 1_000)]);
    let found = coverage_breaches(&served, &built, BOUND);
    assert_eq!(
        found,
        vec!["x_json in 시도 26: 2000 -> 1000 PNUs".to_owned()]
    );
}

#[test]
fn a_small_sido_is_held_to_its_own_noise_not_skipped() {
    // 900 PNUs: 4 sqrt(900) = 120 may go by chance, a 시도 emptied may not.
    let served = coverage(&[("11", 50_000), ("36", 900)]);
    let drifted = coverage(&[("11", 50_000), ("36", 800)]);
    assert!(coverage_breaches(&served, &drifted, BOUND).is_empty());
    let emptied = coverage(&[("11", 50_000), ("36", 0)]);
    assert_eq!(
        coverage_breaches(&served, &emptied, BOUND),
        vec!["x_json in 시도 36: 900 -> 0 PNUs".to_owned()]
    );
    // A partial run of a few PNUs may lose them all: 10 is within 4 sqrt(10).
    let few = coverage(&[("36", 10)]);
    assert!(coverage_breaches(&few, &coverage(&[]), BOUND).is_empty());
}

/// The same commit as `only_changed_keys_are_appended_and_a_key_that_left_gets_a_marker`, diffed in
/// two ranges and added up: the rows to append and the fingerprint after are the whole diff's.
#[test]
fn a_build_diffed_range_by_range_appends_and_counts_what_one_diff_does() -> anyhow::Result<()> {
    // The 실거래 versions table took the name of the Gold it replaced: its
    // contract is the one listed, and its content is every column but the two it adds.
    let versions = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == "gold.parcel_real_transaction")
        .context("a by-PNU versions table")?;
    let content: Vec<&'static str> = versions
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| !["version_seq", "row_state"].contains(name))
        .collect();
    let connection = foundation_publisher_silver::duckdb::Connection::open_in_memory()?;
    let columns = content
        .iter()
        .map(|name| {
            let kind = if *name == "transaction_total" {
                "BIGINT"
            } else {
                "VARCHAR"
            };
            format!("{name} {kind}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let row = |pnu: &str, n: u32| {
        let values = content
            .iter()
            .map(|name| match *name {
                "pnu" | "place_id" => format!("'{pnu}'"),
                "row_digest" => format!("'{}'", digest(n)),
                "transaction_total" => "1".to_owned(),
                "source_snapshot_id" => "'s2'".to_owned(),
                "published_at_utc" => "'t2'".to_owned(),
                _ => "'x'".to_owned(),
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("({values})")
    };
    let commit = Commit {
        table: lakehouse_domain::TableName::fixture("gold.parcel_real_transaction"),
        versions,
        content_columns: content.clone(),
        head: Some(1),
        base: Some(Base {
            snapshot_id: 1,
            version_seq: 1,
            pins: BTreeMap::new(),
            currents: BTreeMap::new(),
            code_version: "c".to_owned(),
            served_edition: None,
            current_records: 3,
            fingerprint: (3, 1 + 2 + 3),
        }),
        version_seq: 2,
        source_snapshot_id: "s2".to_owned(),
        published_at_utc: "t2".to_owned(),
        appended_columns: None,
    };
    // Range one: a unchanged (1), b changed (2 -> 9). Range two: c left (3), d new (4).
    let ranges = [
        (
            vec![row("9999910100100010000", 1), row("9999910100100020000", 9)],
            vec![row("9999910100100010000", 1), row("9999910100100020000", 2)],
        ),
        (
            vec![row("9999910100100040000", 4)],
            vec![row("9999910100100030000", 3)],
        ),
    ];
    let mut changes = Vec::new();
    let mut summed_digests = Digests::default();
    for (built, current) in &ranges {
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE built ({columns}); INSERT INTO built VALUES {};              CREATE OR REPLACE TABLE current_rows AS SELECT * FROM built WHERE FALSE;              INSERT INTO current_rows VALUES {};",
            built.join(", "),
            current.join(", "),
        ))?;
        // `diff` reads the head through the catalog; here its rows are in place and the same
        // statement runs, then the range's digests are summed and its appended rows kept.
        connection.execute_batch(&appended_sql(&commit)?)?;
        summed_digests += digests(&connection, &commit)?;
        changes.extend(
            connection
                .prepare("SELECT pnu, change FROM appended ORDER BY pnu")?
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?,
        );
    }
    assert_eq!(
        changes,
        [
            ("9999910100100020000".to_owned(), "changed".to_owned()),
            ("9999910100100030000".to_owned(), "removed".to_owned()),
            ("9999910100100040000".to_owned(), "added".to_owned()),
        ]
    );
    let mut summed = Diff {
        built: 2,
        added: 0,
        changed: 1,
        removed: 0,
        ended: 0,
        current_in_range: 2,
        by_group: BTreeMap::from([("99".to_owned(), [2, 2])]),
    };
    summed += Diff {
        built: 1,
        added: 1,
        changed: 0,
        removed: 1,
        ended: 0,
        current_in_range: 1,
        by_group: BTreeMap::from([("99".to_owned(), [1, 1])]),
    };
    assert_eq!(
        summed.by_group,
        BTreeMap::from([("99".to_owned(), [3, 3])]),
        "the ranges' accounts add up"
    );
    let ((rows, sum), current) = after_digests(&commit, &summed, summed_digests)?;
    assert_eq!(
        (rows, sum, current),
        (3, 14, 3),
        "the whole diff's fingerprint"
    );
    Ok(())
}

fn built_from(snapshot: i64, code: &str) -> BuiltFrom {
    BuiltFrom {
        pins: BTreeMap::from([("silver.a".to_owned(), snapshot)]),
        code_version: code.to_owned(),
        served_edition: "synthetic__parcel-209906".to_owned(),
        editions: BTreeMap::new(),
    }
}

#[test]
fn the_head_says_what_every_sido_was_built_from() -> anyhow::Result<()> {
    // A table with no commit, and one whose commits were of the whole table, record no 시도.
    assert_eq!(PartitionStates::of(&[])?, PartitionStates::default());
    let whole = snapshot(1, &[(VERSION_SEQ_PROPERTY, "1")]);
    assert_eq!(
        PartitionStates::of(std::slice::from_ref(&whole))?,
        PartitionStates::default()
    );

    // Two 시도 built at one version name it once; a 시도 built again leaves the other where it was.
    let (old, new) = (built_from(11, "c"), built_from(12, "c"));
    let (old_version, new_version) = (data_version(&old), data_version(&new));
    let mut states = PartitionStates::default();
    states.record("11", &old_version, &old, 5, Some(50));
    states.record("41", &old_version, &old, 7, None);
    assert_eq!(states.versions.len(), 1);
    states.record("11", &new_version, &new, 6, Some(61));
    assert_eq!(states.built_from("11"), Some(&new));
    assert_eq!(states.built_from("41"), Some(&old));
    assert_eq!(states.sidos["11"].current_records, 6);
    // A 시도's own fingerprint is kept as text and read back as the number; one never told stays unknown.
    assert_eq!(states.sidos["11"].digest_sum()?, Some(61));
    assert_eq!(states.sidos["41"].digest_sum()?, None);
    assert_eq!(states.built_from("48"), None);
    // The version no 시도 names any more is dropped.
    states.record("41", &new_version, &new, 7, None);
    assert_eq!(
        states.versions.keys().collect::<Vec<_>>(),
        [&new_version],
        "the old version outlived its last 시도"
    );

    // The newest commit that records the sequence carries them, past a compaction.
    let text = states.property()?;
    let history = [
        snapshot(3, &[("operation", "replace")]),
        snapshot(
            2,
            &[
                (VERSION_SEQ_PROPERTY, "2"),
                (PARTITION_STATE_PROPERTY, text.as_str()),
            ],
        ),
        whole,
    ];
    assert_eq!(PartitionStates::of(&history)?, states);
    let broken = snapshot(
        4,
        &[
            (VERSION_SEQ_PROPERTY, "3"),
            (PARTITION_STATE_PROPERTY, "[]"),
        ],
    );
    assert!(PartitionStates::of(&[broken]).is_err());
    Ok(())
}

#[test]
fn a_sido_is_built_from_what_moved_only_when_it_stands_where_the_base_commit_does() {
    let (behind, at) = (built_from(11, "c"), built_from(12, "c"));
    let mut states = PartitionStates::default();
    states.record("11", &data_version(&at), &at, 5, None);
    states.record("41", &data_version(&behind), &behind, 7, None);
    let base = Base {
        snapshot_id: 2,
        version_seq: 2,
        pins: at.pins.clone(),
        currents: BTreeMap::new(),
        code_version: at.code_version.clone(),
        served_edition: Some(at.served_edition),
        current_records: 12,
        fingerprint: (12, 0),
    };
    assert!(base.speaks_for(&states, "11"));
    // One a run that died left behind, and one no run built yet: each is built whole.
    assert!(!base.speaks_for(&states, "41"));
    assert!(!base.speaks_for(&states, "48"));
}

#[test]
fn a_table_is_finished_only_when_every_sido_owed_stands_at_the_version() -> anyhow::Result<()> {
    let from = built_from(11, "c");
    let version = data_version(&from);
    let mut states = PartitionStates {
        owed: ["11", "41", "50"].map(str::to_owned).into(),
        ..PartitionStates::default()
    };
    // A run that died after its first 시도: the others are owed still.
    states.record("11", &version, &from, 5, None);
    assert!(
        !states.finished_at(&version),
        "a run that stopped part way was taken for done"
    );
    states.record("41", &version, &from, 7, None);
    states.record("50", &version, &from, 3, None);
    assert!(states.finished_at(&version));
    assert!(!states.finished_at(&data_version(&built_from(12, "c"))));
    // The owed 시도 are kept with the states.
    let text = states.property()?;
    let history = [snapshot(
        2,
        &[
            (VERSION_SEQ_PROPERTY, "2"),
            (PARTITION_STATE_PROPERTY, text.as_str()),
        ],
    )];
    assert_eq!(PartitionStates::of(&history)?, states);

    // States written before the owed 시도 were kept name none: only reading the inputs tells.
    let mut older = states.clone();
    older.owed.clear();
    assert!(!older.property()?.contains("owed"));
    assert!(!older.finished_at(&version));
    Ok(())
}

#[test]
fn a_version_moves_with_a_pin_the_code_or_the_edition() {
    let from = built_from(11, "c");
    let version = data_version(&from);
    assert_eq!(version.len(), 32);
    assert_eq!(version, data_version(&built_from(11, "c")));
    assert_ne!(version, data_version(&built_from(12, "c")));
    assert_ne!(version, data_version(&built_from(11, "d")));
    let mut edition = built_from(11, "c");
    edition.served_edition = "synthetic__parcel-209907".to_owned();
    assert_ne!(version, data_version(&edition));
}

#[test]
fn a_renumbered_place_whose_document_differs_only_in_its_reissued_fields_is_counted_apart(
) -> anyhow::Result<()> {
    // 광주·전남's provider re-issued every row of a renumbered 동·리 with its new release's dates.
    let versions = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == "gold.parcel_ownership")
        .context("the ownership versions table")?;
    let content: Vec<&'static str> = versions
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| !["version_seq", "row_state"].contains(name))
        .collect();
    // The tables take the contract's columns, so a column it gains needs no change here.
    let columns = table_columns(versions, &content);
    let commit = Commit {
        table: lakehouse_domain::TableName::fixture("gold.parcel_ownership"),
        versions,
        content_columns: content,
        head: None,
        base: None,
        version_seq: 2,
        source_snapshot_id: "s2".to_owned(),
        published_at_utc: "t2".to_owned(),
        appended_columns: None,
    };
    let connection = foundation_publisher_silver::duckdb::Connection::open_in_memory()?;
    let document = |owners: &str, month: &str| {
        format!(
            r#"{{"owners":[{{"co_owner_serial_no":"{owners}"}}],"unit_owner_total":0,"unit_owner_kinds":[],"latest_changed_on":"20200101","base_year_month":"{month}","data_reference_date":"{month}01"}}"#
        )
    };
    connection.execute_batch(&format!(
        "CREATE TABLE current_rows ({columns}); \
         CREATE TABLE appended ({columns}, version_seq BIGINT, row_state VARCHAR, change VARCHAR);"
    ))?;
    let old = document("1", "202609");
    for (place, pnu) in [
        ("P-DATES", "9999930100100010000"),
        ("P-OWNER", "9999930100100020000"),
        ("P-TOTAL", "9999930100100030000"),
        ("P-STAYS", "9999920100100010000"),
    ] {
        connection.execute(
            "INSERT INTO current_rows (place_id, pnu, ownership_json, owner_total, row_digest, source_snapshot_id, \
             published_at_utc) VALUES (?, ?, ?, 1, 'd', 's1', 't1')",
            foundation_publisher_silver::duckdb::params![place, pnu, old],
        )?;
    }
    for (place, pnu, json, total, change) in [
        // The dates alone: re-issued.
        (
            "P-DATES",
            "9999910100100010000",
            document("1", "202610"),
            1,
            "changed",
        ),
        // An owner too: counted.
        (
            "P-OWNER",
            "9999910100100020000",
            document("2", "202610"),
            1,
            "changed",
        ),
        // The dates and another column: counted.
        (
            "P-TOTAL",
            "9999910100100030000",
            document("1", "202610"),
            2,
            "changed",
        ),
        // Its number stays: not this measure's.
        (
            "P-STAYS",
            "9999920100100010000",
            document("1", "202610"),
            1,
            "changed",
        ),
        // New to the table: not changed.
        (
            "P-NEW",
            "9999910100100040000",
            document("1", "202610"),
            1,
            "added",
        ),
    ] {
        connection.execute(
            "INSERT INTO appended (place_id, pnu, ownership_json, owner_total, row_digest, source_snapshot_id, \
             published_at_utc, version_seq, change) VALUES (?, ?, ?, ?, 'e', 's2', 't2', 2, ?)",
            foundation_publisher_silver::duckdb::params![place, pnu, json, total, change],
        )?;
    }
    let found = renumbered(
        &connection,
        &commit,
        "ownership_json",
        &["base_year_month", "data_reference_date"],
    )?
    .context("the kind declares re-issued fields")?;
    assert_eq!((found.changed, found.reissued), (3, 1));
    assert_eq!(
        found.columns,
        BTreeMap::from([
            ("owner_total".to_owned(), 1),
            ("ownership_json.base_year_month".to_owned(), 3),
            ("ownership_json.data_reference_date".to_owned(), 3),
            ("ownership_json.owners".to_owned(), 1),
        ])
    );
    // A kind that declares none is not measured.
    assert_eq!(
        renumbered(&connection, &commit, "ownership_json", &[])?,
        None
    );
    Ok(())
}

/// `names` of the contract `versions` as table columns, typed as the contract types them.
fn table_columns(versions: &lakehouse_domain::LakehouseTableContract, names: &[&str]) -> String {
    versions
        .columns
        .iter()
        .filter(|column| names.contains(&column.name))
        .map(|column| {
            let sql_type = if column.logical_type == "long" {
                "BIGINT"
            } else {
                "VARCHAR"
            };
            format!("{} {sql_type}", column.name)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[test]
fn a_moved_input_whose_base_pin_was_expired_is_lost_and_only_that_one() {
    // W129 2026-12-10: the land table no longer held the 실거래 build's pin; the code table moved
    // and still held its own, and the deal table did not move at all.
    let base = Base {
        snapshot_id: 1,
        version_seq: 1,
        pins: BTreeMap::from([
            ("silver.land".to_owned(), 796),
            ("silver.codes".to_owned(), 10),
            ("silver.deals".to_owned(), 20),
        ]),
        currents: BTreeMap::new(),
        code_version: "c".to_owned(),
        served_edition: None,
        current_records: 3,
        fingerprint: (3, 6),
    };
    let pins = BTreeMap::from([
        ("silver.land".to_owned(), 3573),
        ("silver.codes".to_owned(), 11),
        ("silver.deals".to_owned(), 20),
        ("silver.new".to_owned(), 5),
    ]);
    let moved = moved(&base, &pins);
    let held = BTreeMap::from([
        ("silver.land".to_owned(), BTreeSet::from([3573])),
        ("silver.codes".to_owned(), BTreeSet::from([10, 11])),
    ]);
    assert_eq!(
        lost(&base, &moved, &BTreeMap::new(), &held),
        BTreeMap::from([("silver.land".to_owned(), 796)])
    );
    // An input the base never pinned has no base side to lose.
    assert!(!lost(&base, &moved, &BTreeMap::new(), &held).contains_key("silver.new"));
}

#[test]
fn a_moved_input_with_a_current_table_is_lost_without_the_one_its_base_read() {
    // The base side of an input that keeps a current table is read there only.
    let mut base = Base {
        snapshot_id: 1,
        version_seq: 1,
        pins: BTreeMap::from([("silver.land".to_owned(), 796)]),
        currents: BTreeMap::new(),
        code_version: "c".to_owned(),
        served_edition: None,
        current_records: 3,
        fingerprint: (3, 6),
    };
    let moved = BTreeSet::from(["silver.land".to_owned()]);
    let currents = BTreeMap::from([("silver.land".to_owned(), "silver.land__current".to_owned())]);
    let held = BTreeMap::from([
        ("silver.land".to_owned(), BTreeSet::from([796, 800])),
        ("silver.land__current".to_owned(), BTreeSet::from([41])),
    ]);
    // A base from before the current tables recorded none.
    assert_eq!(
        lost(&base, &moved, &currents, &held),
        BTreeMap::from([("silver.land".to_owned(), 796)])
    );
    base.currents.insert("silver.land__current".to_owned(), 40);
    assert_eq!(
        lost(&base, &moved, &currents, &held),
        BTreeMap::from([("silver.land".to_owned(), 796)]),
        "the current table no longer holds the snapshot the base read"
    );
    base.currents.insert("silver.land__current".to_owned(), 41);
    assert!(lost(&base, &moved, &currents, &held).is_empty());
}

#[test]
fn a_partition_past_the_file_size_is_staged_as_consecutive_key_ranges_each_sorted(
) -> anyhow::Result<()> {
    // W129 2026-12-11: one file a 시도 sorted by its key ran DuckDB out of memory on 서울's 실거래
    // documents. A 시도 whose rows pass the size is staged a key range a file; each file is sorted
    // by the key and the files follow one another. Synthetic PNUs.
    let versions = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == "gold.parcel_ownership")
        .context("the ownership versions table")?;
    let shape = foundation_publisher_core::lakehouse_data_commit::TableShape {
        location: "s3://bucket/gold/parcel_ownership".to_owned(),
        fields: versions
            .columns
            .iter()
            .zip(1..)
            .map(
                |(column, id)| foundation_publisher_core::lakehouse_data_commit::TableField {
                    id,
                    name: column.name.to_owned(),
                    required: false,
                    element_id: None,
                },
            )
            .collect(),
    };
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let connection = stage.connection();
    let every: Vec<&'static str> = versions.columns.iter().map(|column| column.name).collect();
    connection.execute_batch(&format!(
        "CREATE TABLE appended ({}, change VARCHAR)",
        table_columns(versions, &every)
    ))?;
    // Forty keys of 시도 99 inserted out of order, and two short keys of 시도 98 (only the
    // reserved 99999 range may look like a PNU in a public fixture).
    let keys: Vec<String> = (0..40)
        .map(|at| format!("99999101001{:04}0000", (at * 17) % 40))
        .chain(["9801".to_owned(), "9802".to_owned()])
        .collect();
    for pnu in &keys {
        connection.execute(
            "INSERT INTO appended (pnu, ownership_json, owner_total, row_digest, source_snapshot_id, \
             published_at_utc, version_seq, change) VALUES (?, repeat('x', 100), 1, 'd', 's', 't', 2, 'added')",
            foundation_publisher_silver::duckdb::params![pnu],
        )?;
    }
    let read = |file: &StagedFile| -> anyhow::Result<Vec<String>> {
        let path = file.local_path.to_string_lossy().replace('\\', "/");
        Ok(connection
            .prepare(&format!("SELECT pnu FROM read_parquet('{path}')"))?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?)
    };
    // A row is 124 bytes of column text: at most eight keys a range of 1,000.
    let files = stage_in_ranges(&stage, &shape, "run", versions, 1_000)?;
    let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(
        names[0], "run-98",
        "a 시도 that fits keeps its one file and its name"
    );
    assert!(names.len() > 3, "{names:?}");
    let mut sido = Vec::new();
    for (at, file) in files[1..].iter().enumerate() {
        assert_eq!(file.name, format!("run-99-{at:04}"));
        let rows = read(file)?;
        assert!(
            !rows.is_empty() && rows.len() <= 8,
            "{}: {rows:?}",
            file.name
        );
        assert!(
            rows.windows(2).all(|pair| pair[0] < pair[1]),
            "{}: {rows:?}",
            file.name
        );
        sido.extend(rows);
    }
    let mut expected: Vec<String> = keys[..40].to_vec();
    expected.sort();
    assert_eq!(
        sido, expected,
        "every key once, in key order across the files"
    );
    // Rows within the size stage as before: one file a 시도.
    let whole = stage_in_ranges(&stage, &shape, "again", versions, STAGED_FILE_BYTES)?;
    let names: Vec<&str> = whole.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["again-98", "again-99"]);
    assert_eq!(read(&whole[1])?, expected);
    // A file with another number of rows than counted for it is refused.
    let short = "SELECT * EXCLUDE (change) FROM appended WHERE pnu < '99'";
    let Err(refused) = stage.write_counted(&shape, short, "short", 3) else {
        anyhow::bail!("two rows are not three");
    };
    assert!(
        refused.to_string().contains("holds 2 rows, not the 3"),
        "{refused}"
    );
    Ok(())
}

/// The place-id run of 2026-12-26: `DuckDB` answered the keys out of order, so a range between two
/// cuts held no row and its neighbours held rows twice.
#[test]
fn keys_out_of_order_or_twice_are_not_cut_into_ranges() -> anyhow::Result<()> {
    let sizes = |values: &[&str]| -> Vec<KeySize> {
        values
            .iter()
            .map(|value| KeySize {
                value: Some((*value).to_owned()),
                bytes: 10,
                rows: 2,
            })
            .collect()
    };
    let ranges = cut(sizes(&["a", "b", "c"]), "key", 20)?;
    assert_eq!(
        ranges,
        [
            KeyRange {
                filter: " AND key < 'c'".to_owned(),
                rows: 4
            },
            KeyRange {
                filter: " AND key >= 'c'".to_owned(),
                rows: 2
            },
        ]
    );
    for values in [["b", "a", "c"], ["a", "c", "b"], ["a", "a", "b"]] {
        let Err(refused) = cut(sizes(&values), "key", 20) else {
            anyhow::bail!("{values:?} do not grow");
        };
        assert!(refused.to_string().contains("out of order"), "{refused}");
    }
    Ok(())
}

/// A column worked out for the appended rows alone: a parcel that stands keeps its value, one the
/// head does not hold gets one though nothing of it moved, and one under another rule is worked out
/// again without its digest moving.
#[test]
fn a_column_of_the_appended_rows_is_worked_out_for_them_alone() -> anyhow::Result<()> {
    let versions = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == "gold.parcel_marker")
        .context("the marker points' versions table")?;
    let connection = foundation_publisher_silver::duckdb::Connection::open_in_memory()?;
    let columns = "place_id VARCHAR, marker_lon DOUBLE, marker_rule VARCHAR, row_digest VARCHAR";
    connection.execute_batch(&format!(
        "CREATE TABLE built ({columns}, size DOUBLE); \
         INSERT INTO built VALUES ('a', NULL, 'r2', '01', 1), ('b', NULL, 'r2', '02', 2), \
           ('c', NULL, 'r2', '03', 3), ('d', NULL, 'r2', '04', 4); \
         CREATE TABLE current_rows ({columns}); \
         INSERT INTO current_rows VALUES ('a', 7, 'r2', '01'), ('b', 7, 'r1', '02'), \
           ('c', 7, 'r2', '99');"
    ))?;
    let commit = Commit {
        table: versions.table_name,
        versions,
        content_columns: vec!["place_id", "marker_lon", "marker_rule", "row_digest"],
        head: Some(1),
        base: None,
        version_seq: 2,
        source_snapshot_id: "s2".to_owned(),
        published_at_utc: "t2".to_owned(),
        appended_columns: Some(AppendedColumns {
            rule: "marker_rule",
            values: &[("marker_lon", "b.size * 10")],
        }),
    };
    connection.execute_batch(&appended_sql(&commit)?)?;
    let appended = connection
        .prepare("SELECT place_id, change, marker_lon, row_digest FROM appended ORDER BY place_id")?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, f64>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let row = |place: &str, change: &str, value: f64, digest: &str| {
        (
            place.to_owned(),
            change.to_owned(),
            value,
            digest.to_owned(),
        )
    };
    assert_eq!(
        appended,
        [
            row("b", "changed", 20.0, "02"),
            row("c", "changed", 30.0, "03"),
            row("d", "added", 40.0, "04"),
        ]
    );
    Ok(())
}

/// A 시도's commit is held to the share of keys it changes, but a document that moved on to a later reference period is
/// not counted: a yearly price changes every document at once, in one commit or over several. One that lost a period is.
#[test]
fn a_later_reference_period_is_no_unexplained_change() -> anyhow::Result<()> {
    use crate::gold_versions_support::{judge, Verdict};

    let versions = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(
        "gold.building_profile",
    )
    .context("the building versions table")?;
    let content = vec!["place_id", "buildings_json", "unlinked_units_json"];
    let commit = Commit {
        table: versions.table_name,
        versions,
        content_columns: content.clone(),
        head: None,
        base: None,
        version_seq: 2,
        source_snapshot_id: "s2".to_owned(),
        published_at_utc: "t2".to_owned(),
        appended_columns: None,
    };
    let columns = table_columns(versions, &content);
    let dated = |date: &str, price: u32| {
        format!(
            r#"[{{"units":[{{"official_price_history":[{{"base_date":"{date}","price_won":{price}}},{{"base_date":"20970101","price_won":1}}]}}]}}]"#
        )
    };
    let monthly = |year: u32, month: u32| {
        format!(r#"{{"base_year":{year},"base_month":{month},"price_per_m2":1}}"#)
    };
    let newest_alone =
        r#"[{"units":[{"official_price_history":[{"base_date":"20990101","price_won":2}]}]}]"#;
    let undated = |price: u32| format!(r#"[{{"price_won":{price}}}]"#);
    let (old, new) = (dated("20980101", 1), dated("20990101", 2));
    let same = |before: String, after: String| vec![(before, after); 4];
    let fourth = |others: (&String, &String), last: (&String, &String)| {
        let mut rows = vec![(others.0.clone(), others.1.clone()); 3];
        rows.push((last.0.clone(), last.1.clone()));
        rows
    };
    // Four parcels: each one's document before and after, and whether the commit is let through.
    let cases = [
        (
            "every one got the new date",
            same(old.clone(), new.clone()),
            true,
        ),
        (
            "the price moved alone",
            same(old.clone(), dated("20980101", 2)),
            false,
        ),
        (
            "the fourth is not out yet",
            fourth((&old, &new), (&old, &old)),
            true,
        ),
        (
            "the fourth's turn",
            fourth((&new, &new), (&old, &new)),
            true,
        ),
        (
            "the new date came and the history shrank",
            same(old.clone(), newest_alone.to_owned()),
            false,
        ),
        (
            "no document has a period",
            same(undated(1), undated(2)),
            false,
        ),
        (
            "a year and a month",
            same(monthly(2098, 7), monthly(2099, 1)),
            true,
        ),
        (
            "a month went back",
            same(monthly(2099, 10), monthly(2099, 9)),
            false,
        ),
    ];
    for (name, rows, admitted) in &cases {
        // The second document counts as the first does: the units no building holds are there.
        for second in [false, true] {
            let connection = foundation_publisher_silver::duckdb::Connection::open_in_memory()?;
            connection.execute_batch(&format!(
                "CREATE TABLE current_rows ({columns}); CREATE TABLE appended ({columns}, change VARCHAR);"
            ))?;
            let mut changed = 0;
            for (lot, (before, after)) in rows.iter().enumerate() {
                let place = format!("place-{lot}");
                let put = |table: &str, document: &str| {
                    let (first, other) = if second {
                        ("[]", document)
                    } else {
                        (document, "[]")
                    };
                    connection.execute(
                        &format!("INSERT INTO {table} BY NAME SELECT ? AS place_id, ? AS buildings_json, ? AS unlinked_units_json"),
                        foundation_publisher_silver::duckdb::params![place, first, other],
                    )
                };
                put("current_rows", before)?;
                if before != after {
                    changed += 1;
                    put("appended", after)?;
                }
            }
            connection.execute_batch("UPDATE appended SET change = 'changed';")?;
            let verdict = judge(
                "gold.building_profile",
                Some("99"),
                (4, 4, changed),
                0.01,
                None,
                || Ok(None),
                || advanced(&connection, &commit),
            )?;
            assert_eq!(
                verdict == Verdict::Admitted(None),
                *admitted,
                "{name}: {verdict:?}"
            );
        }
    }
    Ok(())
}
