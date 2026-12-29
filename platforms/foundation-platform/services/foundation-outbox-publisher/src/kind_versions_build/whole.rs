//! A whole-table lane of the shared versions build (revision 2026-11-26): one
//! partition, keyed by the versions table's current-row key.
//!
//! The run is the shared one without the 시도: the same plan ([`plan`]: the inputs' pins, a shadow's
//! replaced build, the base commit), the stage's one-pass build into `built`, the shared diff over the
//! whole table, the shared result checks and bounds, one file and one commit, the build's tags. Its
//! rehearsal stops at the diff and says which columns it moves.

use std::{path::Path, time::Instant};

use anyhow::ensure;
use foundation_publisher_core::code_change;
use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    process_memory,
    whole_table_stage::WholeTableStage,
};
use serde_json::{json, Value};

use super::{
    checks::{declared, run_result_checks},
    content_columns,
    explained::Explanations,
    plan, whole_table_bounds, KindBuild, Opened, Plan,
};
use crate::{
    gold_versions_commit::{self as versions, Commit},
    gold_versions_support::{contract, held, max_row_loss_fraction_of, write_summary},
};
use foundation_shared_kernel::settings;

/// The label a whole-table lane's checks report as their part: the table is one.
const WHOLE: &str = "national";

/// Builds and appends `kind`'s changed keys, the table built whole by `stage`.
#[allow(clippy::too_many_lines)] // the run in its order: plan, build, diff, check, commit, report
pub(super) async fn run(
    kind: &KindBuild,
    stage: &'static (dyn WholeTableStage + Sync),
) -> anyhow::Result<()> {
    let table = foundation_publisher_core::lakehouse_catalog::contract_table(kind.table)?;
    let started = Instant::now();
    let summary_path = settings::required(super::SUMMARY_ENV)?;
    let published_at_utc = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let versions_contract = contract(table.as_str())?;
    let content_columns = content_columns(versions_contract);
    let Plan {
        rehearsal,
        catalog,
        committer,
        created,
        opened:
            Opened {
                base,
                head,
                pins,
                edition,
                shadow,
                currents,
                ..
            },
    } = plan(kind).await?;
    let shadow_build = shadow
        .as_ref()
        .map(|shadow| json!({"table": shadow.replaced, "build": shadow.build}));
    let code = crate::gold_versions_commit::code_version()?;
    if let (Some(base), false) = (&base, rehearsal) {
        versions::pin(&catalog, table, base.snapshot_id, &base.pins).await?;
    }
    let moved = base
        .as_ref()
        .map_or_else(std::collections::BTreeSet::new, |base| {
            versions::moved(base, &pins)
        });
    if let (Some(committer), true) = (
        &committer,
        base.as_ref().is_some_and(|base| {
            moved.is_empty() && !code_change::moved(Some(&base.code_version), &code)
        }),
    ) {
        // A run whose commit stood but whose current table did not follow it: this one brings it.
        committer.follow_current_of(versions_contract).await?;
        write_summary(
            &summary_path,
            &json!({
                "job": kind.job, "engine": "duckdb", "table": table, "outcome": "unchanged",
                "pins": pins, "shadow_of": shadow_build,
                "seconds": started.elapsed().as_secs_f64(),
            }),
        )?;
        println!("gold-versions {table} nothing to do: its inputs and code are the base commit's");
        return Ok(());
    }
    // A versioned input is read through its current table only: one not standing
    // at the input's pin holds the run before it reads anything.
    let currents = match currents {
        Ok(currents) => currents,
        Err(why) => {
            let committer = committer.as_ref();
            return held(committer, &[table], &summary_path, kind.job, table, &why).await;
        }
    };
    let declared = declared(kind)?;
    let max_loss = max_row_loss_fraction_of(kind.replaced)?;

    // Compute: the whole table in one pass.
    // Asked before the DuckDB session opens: the session is not `Send` across an await.
    let built_before = base
        .iter()
        .map(|base| (base.code_version.as_str(), &base.pins));
    let explanations = Explanations::read(&catalog, (&code, &pins), built_before).await?;
    let shape = match &committer {
        Some(committer) => Some(committer.table_shape(table).await?),
        None => None,
    };
    let work = Path::new(&summary_path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let duck = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    // The open checked the disk the job declares.
    let memory_limit = duck.memory_limit_bytes()?;
    let connection = duck.connection();
    // The stage reads each current table under its own name (`whole_table_stage::current_input`); the
    // build's identity (run id, tags, data version) stays the inputs' pins.
    let reads = pins.clone().into_iter().chain(currents.clone()).collect();
    let built = stage.build(connection, &reads, &published_at_utc)?;
    let version_seq = base.as_ref().map_or(1, |base| base.version_seq + 1);
    let commit = Commit {
        table,
        versions: versions_contract,
        content_columns,
        head,
        base: base.clone(),
        version_seq,
        source_snapshot_id: built.source_snapshot_id.clone(),
        published_at_utc: published_at_utc.clone(),
        appended_columns: None,
    };
    let run = versions::run_id(table, &pins, &code, "");
    let key = commit.key()?.join(", ");
    let diff = versions::diff(connection, &commit, "TRUE")?;
    let mut checks = Vec::new();
    let refused = run_result_checks(
        &stage.result_checks(),
        connection,
        (table.as_str(), WHOLE),
        &diff,
        &declared,
        &mut checks,
    )?;
    ensure!(
        refused.is_empty(),
        "{table} breaks the blocking checks {refused:?}: nothing was appended"
    );
    // A rehearsal stops here: nothing is appended or tagged.
    let Some((committer, shape)) = committer.zip(shape) else {
        write_summary(
            &summary_path,
            &json!({
                "job": kind.job, "engine": "duckdb", "table": table, "outcome": "rehearsed",
                "pins": pins, "code_version": code, "moved_inputs": moved, "rows": built.rows,
                "diff": diff, "columns_moved": columns_moved(connection, &commit)?,
                "checks": checks, "duckdb_memory_limit_bytes": memory_limit,
                "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
                "seconds": started.elapsed().as_secs_f64(),
            }),
        )?;
        println!("rehearsed {table}: nothing committed");
        return Ok(());
    };
    let digests = versions::digests(connection, &commit)?;
    // One file: the table has no partition, and its key names no 시도.
    let files = if diff.keys() > 0 {
        vec![duck.write(
            &shape,
            &format!("SELECT * EXCLUDE (change) FROM appended ORDER BY {key}"),
            &run,
        )?]
    } else {
        Vec::new()
    };
    let (fingerprint, current_records) = versions::after_digests(&commit, &diff, digests)?;
    let recorded_explanation = whole_table_bounds(
        table.as_str(),
        base.as_ref(),
        (current_records, diff.keys()),
        max_loss,
        None,
        || {
            Ok(base
                .as_ref()
                .and_then(|base| explanations.since(&base.code_version, &base.pins)))
        },
        || versions::advanced(connection, &commit),
    )?;

    // Commit.
    let built_from = versions::BuiltFrom {
        pins: pins.clone(),
        code_version: code.clone(),
        served_edition: edition,
        // Only a table that commits a 시도 at a time keeps them.
        editions: std::collections::BTreeMap::new(),
    };
    let properties = super::commit_properties(
        &commit,
        (fingerprint, current_records),
        (&built_from, &currents),
        diff.keys(),
    )?;
    let snapshot = versions::append(
        &committer, &catalog, &commit, &files, &run, properties, &diff,
    )
    .await?;
    drop(duck);
    let tags = versions::pin(&catalog, table, snapshot, &pins).await?;
    write_summary(
        &summary_path,
        &json!({
            "job": kind.job, "engine": "duckdb", "table": table, "outcome": "committed",
            "created_table": created, "snapshot_id": snapshot, "parent_snapshot_id": head,
            "version_seq": version_seq, "run": run, "pins": pins, "moved": moved,
            "shadow_of": shadow_build, "code_version": code, "rows": built.rows,
            "recorded_explanation": recorded_explanation, "diff": diff, "checks": checks,
            "current_records": current_records,
            "content_fingerprint": versions::fingerprint_text(fingerprint),
            "files": files.len(), "tags": tags, "duckdb_memory_limit_bytes": memory_limit,
            "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
            "seconds": started.elapsed().as_secs_f64(),
        }),
    )?;
    println!(
        "committed {table}: snapshot {snapshot} version_seq={version_seq} keys_changed={} \
         (added {}, changed {}, removed {}) current_records={current_records} in {:.0}s",
        diff.keys(),
        diff.added,
        diff.changed,
        diff.removed,
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

/// Of the keys both the build and the head hold, how many differ in each column.
fn columns_moved(connection: &Connection, commit: &Commit<'_>) -> anyhow::Result<Value> {
    let key = commit.key()?;
    let counts = commit
        .content_columns
        .iter()
        .filter(|column| !key.contains(column))
        .map(|column| {
            format!("'{column}': count(*) FILTER (WHERE b.{column} IS DISTINCT FROM c.{column})")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let counted: String = connection.query_row(
        &format!(
            "SELECT to_json({{{counts}}})::VARCHAR FROM built b JOIN current_rows c USING ({})",
            key.join(", ")
        ),
        [],
        |row| row.get(0),
    )?;
    Ok(serde_json::from_str(&counted)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rehearsal_names_the_columns_the_build_moves() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE built AS FROM (VALUES ('a', 'new', 'same'), ('b', NULL, 'same'), \
               ('added', 'x', 'x')) t(name_id, name, kind); \
             CREATE TABLE current_rows AS FROM (VALUES ('a', 'old', 'same'), ('b', 'old', 'same'), \
               ('removed', 'x', 'x')) t(name_id, name, kind);",
        )?;
        let commit = Commit {
            table: lakehouse_domain::GOLD_SEARCH_NAME.table_name,
            versions: contract("gold.search_name")?,
            content_columns: vec!["name_id", "name", "kind"],
            head: Some(1),
            base: None,
            version_seq: 2,
            source_snapshot_id: "1".to_owned(),
            published_at_utc: "2099-01-01T00:00:00Z".to_owned(),
            appended_columns: None,
        };
        assert_eq!(
            columns_moved(&connection, &commit)?,
            json!({"name": 2, "kind": 0})
        );
        Ok(())
    }
}
