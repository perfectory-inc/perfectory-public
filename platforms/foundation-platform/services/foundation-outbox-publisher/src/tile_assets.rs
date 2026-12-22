//! `run-tile-step`: the tile bake's asset steps on AWS, the one command of a
//! tile lane, the step its run names (`STEP`): the prefixes' input versions, one prefix's archive,
//! the merge and its gates, the release. Each reads through the lane's catalog client; the unit and
//! its settings are the bake's (`FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_*`), what the step works on
//! is `{ENV}*`.
//!
//! A polygon unit (`admin`, `complex`) is one prefix, `all`: its input version is
//! its served versions table's content fingerprint, its handoff the v1 file of that table's current rows.
//! The regulation zones (`zoning`) are one prefix per layer of
//! `silver.land_use_zone_area`, which the tiles show as is: a layer's input version is
//! its current rows' count and digest sum, its handoff the v1 file of its current zones.
//!
//! - `inputs`: each 시도's input version at the served table's head:
//!   its current rows and digest sum as the head's partition states record them, or its build
//!   version where they record no sum; reported with the head's snapshot.
//! - `partition`: exports the prefix's served rows (`STEP_PREFIX`, a 시도) at the served table's head
//!   and bakes them, unless R2 holds their archive under the run's code version (a rebuild's, else
//!   the lane's); reports the partition with its input version.
//! - `merge`: merges the partitions `STEP_PARTITIONS` lists (a JSON array of the partitions the
//!   `partition` runs reported) for the head as it is then, and gates the result; a prefix behind
//!   the head is a refusal, as a gate's is; reports its evidence.
//! - `release`: publishes the merge whose evidence `STEP_EVIDENCE_KEY` names.
//! - `address`: readdresses the active release under the lane's public tile address when it names
//!   another (`static_release_readdress::address`), proved on the tile `STEP_TILE` names.
//! - `manifest`: writes the runtime manifest Catalog marks active, every unit's, for the tile edge:
//!   the one writer of it, whatever step moved an active release.
//!
//! Each reports its outcome as every lane command does (`pipes::outcome`): `changed` with what it
//! made, `unchanged` when the cache or the active release already held it.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{ensure, Context as _};
use foundation_publisher_core::{code_change, pipes};
use foundation_publisher_tiles::lakehouse_tile_bake::assets::{self, Head, Partition};
use foundation_publisher_tiles::static_release_readdress;
use uuid::Uuid;

use crate::gold_versions_commit::{base, code_version, fingerprint_text, PartitionStates};
use crate::kind_versions_build::BOUNDARY_SERVED_BUILD;
use crate::parcel_boundary_handoff_export::{self, Request};
use crate::polygon_handoff_export::{self, polygon_unit};
use crate::public_data_control_support::required_env_value;
use crate::zoning_handoff_export;

/// The bake's own settings' prefix (`lakehouse_tile_bake`): a tile lane's `env_prefix`, so its
/// contract environment sets the bake's settings and the step's alike.
const ENV: &str = "FOUNDATION_PLATFORM_LAKEHOUSE_TILE_BAKE_";
/// The parts one prefix's handoff is cut into.
const PREFIX_PARTS: u64 = 8;

fn setting(name: &str) -> anyhow::Result<String> {
    required_env_value(&format!("{ENV}{name}"))
}

/// The partitions `STEP_PARTITIONS` lists: a few hundred bytes each, so a unit's fit RunTask's
/// overrides (8,192 characters) with room to spare.
fn partitions() -> anyhow::Result<Vec<Partition>> {
    let partitions: Vec<Partition> = serde_json::from_str(&setting("STEP_PARTITIONS")?)
        .with_context(|| format!("{ENV}STEP_PARTITIONS is not a list of partitions"))?;
    ensure!(
        !partitions.is_empty(),
        "{ENV}STEP_PARTITIONS lists no partition"
    );
    Ok(partitions)
}

/// `run-tile-step`.
pub(crate) async fn run_step() -> anyhow::Result<()> {
    match setting("STEP")?.as_str() {
        "inputs" => inputs().await,
        "partition" => bake_partition().await,
        "merge" => merge_partitions().await,
        "release" => release().await,
        "address" => address().await,
        "manifest" => manifest().await,
        other => anyhow::bail!("{ENV}STEP {other:?} is not a tile step"),
    }
}

/// Each 시도's input version from `states`: what moves only when its rows do.
fn input_versions(states: &PartitionStates) -> BTreeMap<String, String> {
    states
        .sidos
        .iter()
        .map(|(sido, state)| {
            let version = match &state.digest_sum {
                Some(sum) => format!("rows:{};digest_sum:{sum}", state.current_records),
                // A 시도 appended before the table kept its sum: its build version, which moves
                // with every build of it.
                None => format!("version:{}", state.version),
            };
            (sido.clone(), version)
        })
        .collect()
}

/// The one prefix of a polygon unit baked whole.
const WHOLE_PREFIX: &str = "all";

/// The served table the lane's unit bakes: the parcels' by 시도, a polygon unit's whole, the zones'
/// Silver by layer.
fn served_table() -> anyhow::Result<&'static str> {
    let unit = setting("UNIT")?;
    if unit == zoning_handoff_export::UNIT {
        return Ok(zoning_handoff_export::TABLE.as_str());
    }
    Ok(polygon_unit(&unit).map_or(BOUNDARY_SERVED_BUILD.table, |unit| unit.build.table))
}

/// A fresh directory under the lane's work root for `label`'s scratch files.
fn scratch(label: &str) -> anyhow::Result<PathBuf> {
    let work = PathBuf::from(setting("WORK_ROOT")?).join(format!("{label}-{}", Uuid::now_v7()));
    std::fs::create_dir_all(&work)?;
    Ok(work)
}

fn remove(work: &PathBuf) {
    if let Err(error) = std::fs::remove_dir_all(work) {
        tracing::warn!(path = %work.display(), error = %error, "failed to remove a scratch directory");
    }
}

/// The served table's head: its snapshot and each prefix's input version there: each 시도's for the
/// parcels, the whole table's content fingerprint for a polygon unit (its one prefix), each layer's
/// current rows' count and digest sum for the zones.
async fn head() -> anyhow::Result<Head> {
    let table = foundation_publisher_core::lakehouse_catalog::contract_table(served_table()?)?;
    let history = foundation_publisher_core::lakehouse_catalog::catalog_from_env()
        .await?
        .load_main_snapshot_history(table)
        .await?
        .with_context(|| format!("{table} is not in the catalog"))?;
    // Where its rows last changed: a compaction moves no tile input (data_head).
    let snapshot = lakehouse_infrastructure::data_head(&history)
        .with_context(|| format!("{table} holds no snapshot"))?
        .snapshot_id;
    let unit = setting("UNIT")?;
    let versions = if unit == zoning_handoff_export::UNIT {
        let work = scratch("versions")?;
        let versions = zoning_handoff_export::layer_versions(snapshot, &work);
        remove(&work);
        versions?
    } else if polygon_unit(&unit).is_some() {
        let built = base(&history)?.with_context(|| format!("{table} records no build"))?;
        BTreeMap::from([(WHOLE_PREFIX.to_owned(), fingerprint_text(built.fingerprint))])
    } else {
        input_versions(&PartitionStates::of(&history)?)
    };
    ensure!(
        !versions.is_empty(),
        "{table} records no 시도 state at its head"
    );
    Ok(Head {
        snapshot: snapshot.to_string(),
        versions,
    })
}

/// The `inputs` step.
async fn inputs() -> anyhow::Result<()> {
    let head = head().await?;
    let summary = serde_json::json!({
        "table": served_table()?,
        "snapshot": head.snapshot,
        "prefixes": head.versions,
    });
    println!("tile-inputs-json {summary}");
    pipes::outcome("unchanged", Some(&summary));
    Ok(())
}

/// The `partition` step: the prefix's rows at the head, with its input version there.
async fn bake_partition() -> anyhow::Result<()> {
    let prefix = setting("STEP_PREFIX")?;
    let run_id = setting("STEP_RUN_ID")?;
    let head = head().await?;
    let version = head
        .versions
        .get(&prefix)
        .with_context(|| format!("the head {} holds no row of {prefix}", head.snapshot))?;
    let work = scratch(&format!("handoff-{prefix}"))?;
    let unit = setting("UNIT")?;
    // Every unit hands the bake the same shape: a parts directory and its summary.
    let (output, summary) = (work.join("parts"), work.join("summary.json"));
    if unit == zoning_handoff_export::UNIT {
        zoning_handoff_export::export(&prefix, head.snapshot.parse()?, &output, &summary)?;
    } else if let Some(unit) = polygon_unit(&unit) {
        ensure!(
            prefix == WHOLE_PREFIX,
            "{} is baked whole, not by prefix {prefix}",
            unit.unit
        );
        polygon_handoff_export::export(&unit, head.snapshot.parse()?, &output, &summary)?;
    } else {
        parcel_boundary_handoff_export::export(Request {
            output: output.clone(),
            summary: summary.clone(),
            parts_wanted: PREFIX_PARTS,
            snapshot: head.snapshot.parse()?,
            sido: prefix.clone(),
        })
        .await?;
    }
    // Dagster gives a rebuild only while the lane's code moved, and then the lane's version is it.
    let code = code_change::rebuild()?.map_or_else(code_version, Ok)?;
    let baked = assets::bake_partition((&prefix, version), (output, summary), &run_id, &code).await;
    remove(&work);
    let partition = baked?;
    pipes::outcome(
        if partition.baked {
            "changed"
        } else {
            "unchanged"
        },
        Some(&serde_json::to_value(&partition)?),
    );
    Ok(())
}

/// The `merge` step: the partitions `STEP_PARTITIONS` lists, for the head as it is now.
async fn merge_partitions() -> anyhow::Result<()> {
    let head = head().await?;
    let evidence = assets::merge_partitions(partitions()?, &head, &setting("STEP_RUN_ID")?).await?;
    // A refusal is the merge's outcome, not a failed run: its evidence says why, and the release,
    // which reads it, publishes nothing. The whole evidence is on R2; Dagster gets what it acts on
    // (a run's message is one log event, at most 256 KiB, and the sub-pixel ids may be many).
    let summary = serde_json::json!({
        "passed": evidence.passed,
        "refusal": evidence.refusal,
        "evidence_key": evidence.evidence_key,
        "snapshot": evidence.snapshot,
        "merged_key": evidence.merged_key,
        "partitions": evidence.partitions.len(),
        "subpixel": evidence.subpixel.len(),
    });
    pipes::outcome("changed", Some(&summary));
    Ok(())
}

/// The `release` step: the merge whose evidence `STEP_EVIDENCE_KEY` names.
async fn release() -> anyhow::Result<()> {
    let released =
        assets::release(&setting("STEP_EVIDENCE_KEY")?, &setting("STEP_RUN_ID")?).await?;
    pipes::outcome(if released { "changed" } else { "unchanged" }, None);
    Ok(())
}

/// The `address` step: the unit's active release under the address the contract gives the tile
/// gateway (`PUBLIC_TILES_BASE_URL`), readdressed when it names another, proved on the tile
/// `STEP_TILE` names; nothing is baked.
async fn address() -> anyhow::Result<()> {
    let moved = static_release_readdress::address(
        &setting("UNIT")?,
        &setting("PUBLIC_TILES_BASE_URL")?,
        &setting("STEP_TILE")?,
        &setting("OPERATOR_STAFF_ID")?,
    )
    .await?;
    pipes::outcome(if moved { "changed" } else { "unchanged" }, None);
    Ok(())
}

/// The `manifest` step.
async fn manifest() -> anyhow::Result<()> {
    let written = assets::publish_manifest().await?;
    let summary = serde_json::json!({
        "manifest_id": written.manifest_id,
        "generation": written.manifest_generation,
        "sha256": written.sha256,
    });
    println!("tile-manifest-json {summary}");
    pipes::outcome("changed", Some(&summary));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use foundation_publisher_core::partition_states::SidoState;

    #[test]
    fn a_sido_s_input_version_is_its_rows_and_sum_or_its_build_version() {
        let state = |sum: Option<&str>| SidoState {
            version: "v7".to_owned(),
            current_records: 3,
            digest_sum: sum.map(str::to_owned),
        };
        let states = PartitionStates {
            sidos: BTreeMap::from([
                ("98".to_owned(), state(Some("12"))),
                ("99".to_owned(), state(None)),
            ]),
            ..PartitionStates::default()
        };
        assert_eq!(
            input_versions(&states),
            BTreeMap::from([
                ("98".to_owned(), "rows:3;digest_sum:12".to_owned()),
                ("99".to_owned(), "version:v7".to_owned()),
            ])
        );
    }
}
