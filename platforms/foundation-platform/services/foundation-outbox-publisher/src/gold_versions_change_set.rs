//! `export-gold-versions-change-set`: the change set a by-PNU bake reflects between two snapshots of
//! a table of appended row versions.
//!
//! The keys that changed between the reflected snapshot and the new one are the keys of the rows
//! whose `version_seq` is above the reflected snapshot's and at most the new one's; each key's
//! newest such row says what it is now: a removal marker is a delete (of a key the reflected
//! snapshot served), anything else an upsert. No two snapshots are compared row by row and no lineage
//! of appends is walked, so a compaction between them changes nothing. It stands in for
//! `by_pnu_panel_delta.py` (Spark) on a lane whose Gold is such a table and writes the same three
//! files: `upserts.txt`, `deletes.txt` and a summary the bake and the publish read
//! (`quality_metrics`, `input`), with its verdict in `verdict`: `delta`, `comparison_gone`
//! (the reflected snapshot is not in `main`'s lineage any more, and no rebuild of the table says
//! why), `not_a_delta` (more than the contract's `max_delta_fraction` changed and nothing moved that
//! explains it) or `explained_full` (one rule, SSOT item 22: the code version, the bake's document
//! schema revision or the input snapshots the two commits record moved; a rebuild is another code's
//! rows). The bake maps the verdict to the delta job's exit codes.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use anyhow::{ensure, Context};
use foundation_publisher_silver::duckdb_parquet_stage::{
    with_contract_columns, DuckDbParquetStage, LakehouseRead,
};
use lakehouse_domain::industrial_complex_lakehouse_contracts;
use lakehouse_infrastructure::{iceberg_rest_catalog::REBUILD_MARK, IcebergSnapshotSummary};
use serde_json::json;

use crate::gold_versions_commit::{
    CODE_VERSION_PROPERTY, CURRENT_RECORDS_PROPERTY, SOURCE_SNAPSHOTS_PROPERTY,
    VERSION_SEQ_PROPERTY,
};
use foundation_shared_kernel::settings;

const PREFIX: &str = "FOUNDATION_PLATFORM_GOLD_VERSIONS_CHANGE_SET_";
/// The summary's job name.
pub(crate) const JOB_NAME: &str = "gold_versions_change_set";
/// The summary schema the delta job writes (`by_pnu_panel_delta.RUN_SUMMARY_SCHEMA_VERSION`).
const SUMMARY_SCHEMA_VERSION: &str = "foundation-platform.spark_run_summary.v1";

fn setting(name: &str) -> anyhow::Result<String> {
    Ok(settings::required(&format!("{PREFIX}{name}"))?)
}

/// The newest commit at or before `snapshot` in `main`'s lineage (`history`, newest first) that
/// records the version sequence: its sequence, its code version and its current rows. `None` when
/// the snapshot is not in the lineage.
pub(crate) fn version_at(
    history: &[IcebergSnapshotSummary],
    snapshot: i64,
) -> anyhow::Result<Option<(i64, Option<String>, Option<u64>)>> {
    let Some(position) = history
        .iter()
        .position(|found| found.snapshot_id == snapshot)
    else {
        return Ok(None);
    };
    for commit in &history[position..] {
        if let Some(sequence) = commit.summary.get(VERSION_SEQ_PROPERTY) {
            let current = commit
                .summary
                .get(CURRENT_RECORDS_PROPERTY)
                .map(|text| text.parse::<u64>())
                .transpose()?;
            return Ok(Some((
                sequence.parse()?,
                commit.summary.get(CODE_VERSION_PROPERTY).cloned(),
                current,
            )));
        }
    }
    Ok(Some((0, None, Some(0))))
}

/// The input snapshots (`foundation.source-iceberg-snapshots`, table -> snapshot) the newest commit at or
/// before `snapshot` that records the version sequence read; `None` when it records none.
pub(crate) fn inputs_at(
    history: &[IcebergSnapshotSummary],
    snapshot: i64,
) -> anyhow::Result<Option<BTreeMap<String, String>>> {
    let Some(position) = history
        .iter()
        .position(|found| found.snapshot_id == snapshot)
    else {
        return Ok(None);
    };
    let Some(commit) = history[position..]
        .iter()
        .find(|commit| commit.summary.contains_key(VERSION_SEQ_PROPERTY))
    else {
        return Ok(None);
    };
    commit
        .summary
        .get(SOURCE_SNAPSHOTS_PROPERTY)
        .map(|text| {
            serde_json::from_str(text)
                .with_context(|| format!("{SOURCE_SNAPSHOTS_PROPERTY} is no table -> snapshot map"))
        })
        .transpose()
}

/// Which inputs moved between two commits that both record theirs: the same code over moved inputs is
/// the source changing, an explanation; the same code over the same inputs with changed rows is drift
/// (W129, coordinator 2026-12-16). `None` when either records none or none moved.
pub(crate) fn inputs_moved(
    before: Option<&BTreeMap<String, String>>,
    after: Option<&BTreeMap<String, String>>,
) -> Option<String> {
    let (before, after) = (before?, after?);
    let moved: Vec<String> = after
        .iter()
        .filter(|(table, snapshot)| before.get(*table) != Some(*snapshot))
        .map(|(table, snapshot)| {
            format!(
                "{table} {}->{snapshot}",
                before.get(table).map_or("-", String::as_str)
            )
        })
        .chain(
            before
                .keys()
                .filter(|table| !after.contains_key(*table))
                .map(|table| format!("{table} read no more")),
        )
        .collect();
    (!moved.is_empty()).then(|| format!("the inputs moved: {}", moved.join(", ")))
}

/// The one rule over the bound (SSOT item 22): a Gold's rows follow from its
/// code version, the bake's document schema revision and its input snapshots, so a change set over the bound is
/// explained exactly when one of the three moved; all three the same and the rows changed is drift.
const RULE: [&str; 3] = ["code_version", "document_schema", "input_snapshots"];

/// What the verdict is, from the counts and whether a record explains them.
pub(crate) fn verdict(
    changes: u64,
    current_total: u64,
    max_delta_fraction: f64,
    explained: bool,
) -> &'static str {
    #[allow(clippy::cast_precision_loss)]
    let over = changes as f64 > current_total as f64 * max_delta_fraction;
    if current_total == 0 || over {
        if !explained {
            "not_a_delta"
        } else {
            "explained_full"
        }
    } else {
        "delta"
    }
}

/// The verdict when `main`'s lineage (`history`, newest first) does not hold the reflected snapshot, and what explains it:
/// a rebuild of the table starts a lineage of its own, whose rows are all of another build.
fn without_baseline(
    history: &[IcebergSnapshotSummary],
) -> (&'static str, BTreeMap<&'static str, String>) {
    let rebuilt = history
        .last()
        .and_then(|first| first.summary.get(REBUILD_MARK));
    rebuilt.map_or_else(
        || ("comparison_gone", BTreeMap::new()),
        |id| {
            let why = format!("the table was built again ({id})");
            ("explained_full", BTreeMap::from([("code_version", why)]))
        },
    )
}

/// The SQL of the pack key of `table`'s row, a document's for a table a lane bakes: its place (the 동 it was born
/// under, then its id) and the column the lane suffixes its keys with (the unit price lane's building id). A table no
/// lane bakes documents of is the numbers of the `places` index, each its own key. The table's row key must be exactly
/// that: a key the packs do not carry could not be patched.
///
/// # Errors
/// Any other row key.
fn document_key(table: &str, key: &[&str]) -> anyhow::Result<String> {
    let lane = foundation_publisher_core::by_pnu_gateway_contract::ByPnuLane::all()?
        .into_iter()
        .find(|lane| lane.gold().table_name == table);
    let suffix = lane
        .and_then(|lane| lane.pack_lane())
        .and_then(|lane| lane.key_suffix.as_ref())
        .map(|suffix| suffix.column);
    match (lane, key, suffix) {
        (Some(_), ["place_id"], None) => Ok("place_unit || place_id".to_owned()),
        (Some(_), ["place_id", column], Some(suffix)) if *column == suffix => {
            Ok(format!("place_unit || place_id || {column}"))
        }
        (None, ["pnu"], _) => Ok("pnu".to_owned()),
        _ => anyhow::bail!(
            "{table}'s key is {key:?} and the lane baking it suffixes its document keys with \
             {suffix:?}: the change set names pack keys"
        ),
    }
}

fn write_list(path: &Path, keys: &BTreeSet<String>) -> anyhow::Result<()> {
    let mut text = String::new();
    for key in keys {
        text.push_str(key);
        text.push('\n');
    }
    std::fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))
}

/// Writes the change set between the two snapshots the environment names.
#[allow(clippy::too_many_lines)]
pub(crate) async fn run() -> anyhow::Result<()> {
    let table = setting("TABLE")?;
    let baseline: i64 = setting("BASELINE_SNAPSHOT_ID")?
        .parse()
        .context("the baseline is an Iceberg snapshot id")?;
    let current: i64 = setting("CURRENT_SNAPSHOT_ID")?
        .parse()
        .context("the current snapshot is an Iceberg snapshot id")?;
    let max_delta_fraction: f64 = setting("MAX_DELTA_FRACTION")?.parse()?;
    ensure!(
        max_delta_fraction.is_finite() && max_delta_fraction > 0.0,
        "max_delta_fraction must be positive"
    );
    let revision = settings::one(&format!("{PREFIX}DOCUMENT_SCHEMA_REVISION"))?.unwrap_or_default();
    let (upserts_path, deletes_path, summary_path) = (
        setting("UPSERTS")?,
        setting("DELETES")?,
        setting("SUMMARY")?,
    );
    let contract = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))?;
    let latest = contract
        .current_row_latest()
        .with_context(|| format!("{table} is no table of appended row versions"))?;
    let key = document_key(&table, latest.key)?;
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let history = catalog
        .load_main_snapshot_history(
            foundation_publisher_core::lakehouse_catalog::contract_table(&table)?,
        )
        .await?
        .with_context(|| format!("{table} does not exist"))?;
    let input = json!({
        "unit": table, "baseline_snapshot_id": baseline.to_string(),
        "current_snapshot_id": current.to_string(), "max_delta_fraction": max_delta_fraction,
        "document_schema_revision": revision,
    });
    let write = |summary: &serde_json::Value| -> anyhow::Result<()> {
        std::fs::write(&summary_path, serde_json::to_vec_pretty(summary)?)
            .with_context(|| format!("cannot write {summary_path}"))
    };
    let Some((before, before_code, _)) = version_at(&history, baseline)? else {
        let (verdict, explained) = without_baseline(&history);
        write(&json!({
            "schema_version": SUMMARY_SCHEMA_VERSION, "job_name": JOB_NAME, "contract": table,
            "verdict": verdict, "explained_by": explained, "input": input,
        }))?;
        println!("{JOB_NAME} {verdict}: {table} main no longer holds snapshot {baseline}");
        return Ok(());
    };
    let (after, after_code, after_rows) = version_at(&history, current)?
        .with_context(|| format!("{table} main does not hold snapshot {current}"))?;
    ensure!(
        after >= before,
        "{table} snapshot {current} is at version {after}, before the reflected {before}"
    );
    let current_total = after_rows.with_context(|| {
        format!("{table}'s commit of version {after} records no {CURRENT_RECORDS_PROPERTY}")
    })?;

    let (mut upserts, mut deletes) = (BTreeSet::new(), BTreeSet::new());
    if after > before {
        let work = Path::new(&summary_path)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let stage = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
        let connection = stage.connection();
        let removal = latest
            .removal_column
            .context("a table of appended row versions names its removal column")?;
        let order = latest.newest_first.join(" DESC, ");
        let source = |at: i64| {
            foundation_publisher_silver::duckdb_parquet_stage::table_at(
                &table,
                lakehouse_infrastructure::SnapshotPin::tagged(
                    at,
                    lakehouse_infrastructure::reader_tag!("served-"),
                ),
            )
        };
        let partition = latest.key.join(", ");
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE moved AS SELECT k, {removal} = 'removed' AS removed FROM ( \
               SELECT {key} AS k, {removal}, row_number() OVER (PARTITION BY {partition} ORDER BY {order} DESC) AS newest \
               FROM {} WHERE version_seq > {before} AND version_seq <= {after}) WHERE newest = 1;",
            source(current)?
        ))?;
        // A key that came and went between the two is no delete: the reflected snapshot never
        // served it.
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE served_before AS SELECT {key} AS k FROM ({});",
            latest.current_rows_sql(
                &with_contract_columns(connection, contract, &source(baseline)?)?,
                latest.key,
                &format!("{key} IN (SELECT k FROM moved)")
            )
        ))?;
        let keys = |sql: &str| -> anyhow::Result<BTreeSet<String>> {
            connection
                .prepare(sql)?
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<_, _>>()
                .context("DuckDB failed to read the changed keys")
        };
        upserts = keys("SELECT k FROM moved WHERE NOT coalesce(removed, FALSE)")?;
        deletes = keys(
            "SELECT k FROM moved WHERE coalesce(removed, FALSE) AND k IN (SELECT k FROM served_before)",
        )?;
        let new_count: i64 = connection.query_row(
            "SELECT count(*) FROM moved WHERE NOT coalesce(removed, FALSE) \
             AND k NOT IN (SELECT k FROM served_before)",
            [],
            |row| row.get(0),
        )?;
        drop(stage);
        let moved = if before_code == after_code {
            inputs_moved(
                inputs_at(&history, baseline)?.as_ref(),
                inputs_at(&history, current)?.as_ref(),
            )
        } else {
            None
        };
        return finish(
            &table,
            &input,
            (&upserts, &deletes, u64::try_from(new_count)?),
            current_total,
            max_delta_fraction,
            ((before_code != after_code, moved), &revision),
            (&upserts_path, &deletes_path, &summary_path),
        );
    }
    finish(
        &table,
        &input,
        (&upserts, &deletes, 0),
        current_total,
        max_delta_fraction,
        ((before_code != after_code, None), &revision),
        (&upserts_path, &deletes_path, &summary_path),
    )
}

fn finish(
    table: &str,
    input: &serde_json::Value,
    (upserts, deletes, new_count): (&BTreeSet<String>, &BTreeSet<String>, u64),
    current_total: u64,
    max_delta_fraction: f64,
    ((code_moved, inputs), revision): ((bool, Option<String>), &str),
    (upserts_path, deletes_path, summary_path): (&str, &str, &str),
) -> anyhow::Result<()> {
    let (upsert_count, delete_count) =
        (u64::try_from(upserts.len())?, u64::try_from(deletes.len())?);
    // The one rule (`RULE`): name -> why for each of the three that moved, the shape the bake reads.
    let mut explained = BTreeMap::new();
    if code_moved {
        explained.insert(
            "code_version",
            "the code version moved between the two snapshots".to_owned(),
        );
    }
    if let Some(inputs) = inputs {
        explained.insert("input_snapshots", inputs);
    }
    if !revision.is_empty() {
        explained.insert(
            "document_schema",
            format!("the document schema revision {revision}"),
        );
    }
    let verdict = verdict(
        upsert_count + delete_count,
        current_total,
        max_delta_fraction,
        !explained.is_empty(),
    );
    write_list(Path::new(upserts_path), upserts)?;
    write_list(Path::new(deletes_path), deletes)?;
    let changed = upsert_count - new_count;
    let summary = json!({
        "schema_version": SUMMARY_SCHEMA_VERSION, "job_name": JOB_NAME, "contract": table,
        "verdict": verdict, "row_count": upsert_count,
        "counts": {"changed": changed, "new": new_count, "deleted": delete_count,
                   "same": current_total.saturating_sub(changed + new_count)},
        "explained_by": explained, "explanations_checked": RULE,
        "quality_metrics": {
            "changed_count": changed, "new_count": new_count, "deleted_count": delete_count,
            "unchanged_count": current_total.saturating_sub(changed + new_count),
            "current_total": current_total, "upsert_count": upsert_count, "delete_count": delete_count,
            "change_source": "version_seq",
        },
        "input": input,
    });
    std::fs::write(summary_path, serde_json::to_vec_pretty(&summary)?)
        .with_context(|| format!("cannot write {summary_path}"))?;
    println!(
        "{JOB_NAME} {verdict}: {table} upserts={upsert_count} (new {new_count}) deletes={delete_count} \
         of {current_total} current rows"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn snapshot(id: i64, summary: &[(&str, &str)]) -> IcebergSnapshotSummary {
        IcebergSnapshotSummary {
            snapshot_id: id,
            timestamp_ms: None,
            summary: summary
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect::<BTreeMap<_, _>>(),
        }
    }

    #[test]
    fn a_snapshot_s_version_is_the_newest_commit_at_or_before_it_past_compactions(
    ) -> anyhow::Result<()> {
        let history = [
            snapshot(4, &[("operation", "replace")]),
            snapshot(
                3,
                &[(VERSION_SEQ_PROPERTY, "2"), (CURRENT_RECORDS_PROPERTY, "9")],
            ),
            snapshot(2, &[("operation", "replace")]),
            snapshot(
                1,
                &[(VERSION_SEQ_PROPERTY, "1"), (CODE_VERSION_PROPERTY, "c")],
            ),
        ];
        assert_eq!(version_at(&history, 4)?, Some((2, None, Some(9))));
        assert_eq!(
            version_at(&history, 2)?,
            Some((1, Some("c".to_owned()), None))
        );
        assert_eq!(
            version_at(&history, 7)?,
            None,
            "a snapshot main no longer holds"
        );
        Ok(())
    }

    #[test]
    fn a_rebuild_of_the_table_explains_a_reflected_snapshot_main_does_not_hold() {
        let built = |first: &[(&str, &str)]| {
            [
                snapshot(3, &[(VERSION_SEQ_PROPERTY, "1")]),
                snapshot(2, first),
            ]
        };
        let (verdict, explained) = without_baseline(&built(&[(REBUILD_MARK, "place-in-key")]));
        assert_eq!(verdict, "explained_full");
        assert!(explained["code_version"].contains("place-in-key"));
        // Expired, or of another catalog: nothing says what changed.
        for lost in [&built(&[("operation", "append")])[..], &[]] {
            assert_eq!(without_baseline(lost).0, "comparison_gone");
        }
    }

    #[test]
    fn the_same_code_over_moved_inputs_is_the_source_changing_and_over_the_same_inputs_drift(
    ) -> anyhow::Result<()> {
        // W129, coordinator 2026-12-16: the public auction Gold, 1,659 of 3,569 keys after its nine
        // Silver inputs moved, was refused five times as not_a_delta.
        let inputs = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(table, snapshot)| ((*table).to_owned(), (*snapshot).to_owned()))
                .collect()
        };
        let (before, after) = (
            inputs(&[("silver.a", "1"), ("silver.b", "2")]),
            inputs(&[("silver.a", "1"), ("silver.b", "3")]),
        );
        assert_eq!(
            inputs_moved(Some(&before), Some(&after)).as_deref(),
            Some("the inputs moved: silver.b 2->3")
        );
        assert_eq!(inputs_moved(Some(&before), Some(&before)), None);
        assert_eq!(
            inputs_moved(None, Some(&after)),
            None,
            "a commit that records none"
        );
        let history = [
            snapshot(
                3,
                &[
                    (VERSION_SEQ_PROPERTY, "2"),
                    (SOURCE_SNAPSHOTS_PROPERTY, r#"{"silver.b":"3"}"#),
                ],
            ),
            snapshot(2, &[("operation", "replace")]),
            snapshot(
                1,
                &[
                    (VERSION_SEQ_PROPERTY, "1"),
                    (SOURCE_SNAPSHOTS_PROPERTY, r#"{"silver.b":"2"}"#),
                ],
            ),
        ];
        assert_eq!(inputs_at(&history, 2)?, Some(inputs(&[("silver.b", "2")])));
        assert_eq!(inputs_at(&history, 3)?, Some(inputs(&[("silver.b", "3")])));

        let dir = tempfile::tempdir()?;
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let (upserts_path, deletes_path, summary_path) = (path("u"), path("d"), path("s"));
        let upserts: BTreeSet<String> = (0..60).map(|key| format!("{key:019}")).collect();
        let verdict_of = |moved: Option<String>| -> anyhow::Result<serde_json::Value> {
            finish(
                "gold.parcel_public_auction",
                &json!({}),
                (&upserts, &BTreeSet::new(), 0),
                100,
                0.5,
                ((false, moved), ""),
                (&upserts_path, &deletes_path, &summary_path),
            )?;
            Ok(serde_json::from_slice(&std::fs::read(&summary_path)?)?)
        };
        let moved = verdict_of(inputs_moved(Some(&before), Some(&after)))?;
        assert_eq!(moved["verdict"], "explained_full", "{moved}");
        assert!(moved["explained_by"]["input_snapshots"]
            .as_str()
            .is_some_and(|why| why.contains("silver.b 2->3")));
        assert_eq!(
            verdict_of(None)?["verdict"],
            "not_a_delta",
            "same code, same inputs"
        );
        Ok(())
    }

    #[test]
    fn a_change_set_names_the_keys_the_packs_carry() -> anyhow::Result<()> {
        const PLACE: &str = "place_unit || place_id";
        let price = format!("{PLACE} || building_id");
        for (table, key, wanted) in [
            ("gold.parcel_factory", &["place_id"][..], Some(PLACE)),
            (
                "gold.unit_official_price",
                &["place_id", "building_id"],
                Some(price.as_str()),
            ),
            // The numbers of the `places` index, which no lane bakes documents of.
            ("gold.place_number", &["pnu"], Some("pnu")),
            ("gold.unit_official_price", &["place_id"], None),
            ("gold.parcel_factory", &["place_id", "building_id"], None),
            ("gold.parcel_factory", &["pnu"], None),
        ] {
            let named = document_key(table, key).ok();
            assert_eq!(named.as_deref(), wanted, "{table} {key:?}");
        }
        Ok(())
    }

    #[test]
    fn a_change_over_the_bound_is_full_only_when_a_record_explains_it() {
        assert_eq!(verdict(5, 100, 0.1, false), "delta");
        assert_eq!(verdict(50, 100, 0.1, false), "not_a_delta");
        assert_eq!(verdict(50, 100, 0.1, true), "explained_full");
        assert_eq!(
            verdict(0, 0, 0.1, false),
            "not_a_delta",
            "an empty table is no delta"
        );
    }
}
