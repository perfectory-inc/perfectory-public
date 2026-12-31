//! `run-tile-step`: the tile bake's asset steps on AWS, the one command of a
//! tile lane, the step its run names (`STEP`): the prefixes' input versions, one prefix's archive,
//! the map. Each reads through the lane's catalog client; the unit and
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
//!   version where they record no sum, and the register its numbers are of; reported with the head's snapshot.
//! - `partition`: exports the prefix's served rows (`STEP_PREFIX`, a 시도) at the served table's head
//!   and bakes them, unless the serving files list their archive; reports the partition.
//! - `merge`: makes the map of the archives of every prefix the head holds then, and records that the edits up to
//!   `STEP_EDITS_THROUGH` are in it.
//!
//! Each reports its outcome as every lane command does (`pipes::outcome`): `changed` with what it
//! made, `unchanged` when all of it was there.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{ensure, Context as _};
use foundation_publisher_core::pipes;
use foundation_publisher_silver::parcel_boundary_served_stage;
use foundation_publisher_tiles::lakehouse_tile_bake::assets::{self, Tables};
use lakehouse_domain::GOLD_PLACE_ID_REGISTRY;
use uuid::Uuid;

use crate::gold_versions_commit::{base, fingerprint_text, PartitionStates};
use crate::kind_versions_build::BOUNDARY_SERVED_BUILD;
use crate::parcel_boundary_handoff_export::{self, Request};
use crate::polygon_handoff_export::{self, polygon_unit, PolygonUnit};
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

/// The run that started the step: what it puts is named after it.
fn run_id() -> anyhow::Result<Uuid> {
    let run = setting("STEP_RUN_ID")?;
    Uuid::parse_str(&run).with_context(|| format!("{ENV}STEP_RUN_ID {run:?} is not a run's id"))
}

/// `run-tile-step`.
pub(crate) async fn run_step() -> anyhow::Result<()> {
    match setting("STEP")?.as_str() {
        "inputs" => inputs().await,
        "partition" => bake_partition().await,
        "merge" => make_map().await,
        other => anyhow::bail!("{ENV}STEP {other:?} is not a tile step"),
    }
}

/// The served table's head, by prefix.
struct Head {
    snapshot: i64,
    /// Each prefix's input version there.
    versions: BTreeMap<String, String>,
    /// The tables its rows were read from, the served table among them.
    tables: BTreeMap<String, Tables>,
}

/// Each 시도's input version from `states`: what moves only when its rows do, or the register its numbers are of. The map
/// of another register is of another edition, though all its tiles be the same.
fn input_versions(states: &PartitionStates) -> BTreeMap<String, String> {
    states
        .sidos
        .iter()
        .map(|(sido, state)| {
            let mut version = match &state.digest_sum {
                Some(sum) => format!("rows:{};digest_sum:{sum}", state.current_records),
                // A 시도 appended before the table kept its sum: its build version, which moves
                // with every build of it.
                None => format!("version:{}", state.version),
            };
            let places = GOLD_PLACE_ID_REGISTRY.table_name.as_str();
            if let Some(at) = states
                .built_from(sido)
                .and_then(|built| built.pins.get(places))
            {
                version = format!("{version};{places}:{at}");
            }
            (sido.clone(), version)
        })
        .collect()
}

/// The one prefix of a polygon unit baked whole.
const WHOLE_PREFIX: &str = "all";

/// Whose rows the lane's unit draws, and how they are cut into prefixes: all a new layer of the map says of itself here.
enum Rows {
    /// The parcels' served table, by 시도.
    Parcels,
    /// A polygon unit's served table, whole.
    Whole(PolygonUnit),
    /// The zones' Silver, by layer.
    Zones,
}

impl Rows {
    fn of(unit: &str) -> anyhow::Result<Self> {
        Ok(match (unit, polygon_unit(unit)) {
            (_, Some(whole)) => Self::Whole(whole),
            (parcel_boundary_served_stage::UNIT, None) => Self::Parcels,
            (zoning_handoff_export::UNIT, None) => Self::Zones,
            _ => anyhow::bail!("no rows are named for the tile unit {unit:?}"),
        })
    }

    fn of_the_lane() -> anyhow::Result<Self> {
        Self::of(&setting("UNIT")?)
    }

    fn table(&self) -> &'static str {
        match self {
            Self::Parcels => BOUNDARY_SERVED_BUILD.table,
            Self::Whole(unit) => unit.build.table,
            Self::Zones => zoning_handoff_export::TABLE.as_str(),
        }
    }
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
    let rows = Rows::of_the_lane()?;
    let table = foundation_publisher_core::lakehouse_catalog::contract_table(rows.table())?;
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    // Refuses a table whose rebuild is not published.
    catalog.load_input_pin(table).await?;
    let history = catalog
        .load_main_snapshot_history(table)
        .await?
        .with_context(|| format!("{table} is not in the catalog"))?;
    // Where its rows last changed: a compaction moves no tile input (data_head). Out of the history
    // the versions are read from, so that both are of one moment.
    let snapshot = lakehouse_infrastructure::data_head(&history)
        .with_context(|| format!("{table} holds no rows"))?
        .snapshot_id;
    let mut states = PartitionStates::default();
    let versions = match rows {
        Rows::Zones => {
            let work = scratch("versions")?;
            let versions = zoning_handoff_export::layer_versions(snapshot, &work);
            remove(&work);
            versions?
        }
        Rows::Whole(_) => {
            let built = base(&history)?.with_context(|| format!("{table} records no build"))?;
            BTreeMap::from([(WHOLE_PREFIX.to_owned(), fingerprint_text(built.fingerprint))])
        }
        Rows::Parcels => {
            states = PartitionStates::of(&history)?;
            input_versions(&states)
        }
    };
    ensure!(
        !versions.is_empty(),
        "{table} records no 시도 state at its head"
    );
    let tables = versions.keys().map(|prefix| {
        let built = states.built_from(prefix);
        let mut tables = built.map(|built| built.pins.clone()).unwrap_or_default();
        tables.insert(table.to_string(), snapshot);
        (prefix.clone(), tables)
    });
    Ok(Head {
        snapshot,
        tables: tables.collect(),
        versions,
    })
}

/// The `inputs` step.
async fn inputs() -> anyhow::Result<()> {
    let head = head().await?;
    let summary = serde_json::json!({
        "table": Rows::of_the_lane()?.table(),
        "snapshot": head.snapshot.to_string(),
        "prefixes": head.versions,
    });
    println!("tile-inputs-json {summary}");
    pipes::outcome("unchanged", Some(&summary));
    Ok(())
}

/// The `partition` step: the prefix's rows at the head.
async fn bake_partition() -> anyhow::Result<()> {
    let prefix = setting("STEP_PREFIX")?;
    let run = run_id()?;
    let mut head = head().await?;
    let tables = head
        .tables
        .remove(&prefix)
        .with_context(|| format!("the head {} holds no row of {prefix}", head.snapshot))?;
    let work = scratch(&format!("handoff-{prefix}"))?;
    // Every unit hands the bake the same shape: a parts directory and its summary.
    let (output, summary) = (work.join("parts"), work.join("summary.json"));
    match Rows::of_the_lane()? {
        Rows::Zones => {
            zoning_handoff_export::export(&prefix, head.snapshot, &output, &summary)?;
        }
        Rows::Whole(unit) => {
            ensure!(
                prefix == WHOLE_PREFIX,
                "{} is baked whole, not by prefix {prefix}",
                unit.unit
            );
            polygon_handoff_export::export(&unit, head.snapshot, &output, &summary)?;
        }
        Rows::Parcels => {
            parcel_boundary_handoff_export::export(Request {
                output: output.clone(),
                summary: summary.clone(),
                parts_wanted: PREFIX_PARTS,
                snapshot: head.snapshot,
                sido: prefix.clone(),
            })
            .await?;
        }
    }
    let baked = assets::bake_partition(&prefix, (output, summary), tables, run).await;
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

/// The `merge` step: the map of every prefix the head holds now.
async fn make_map() -> anyhow::Result<()> {
    let head = head().await?;
    let edits: u64 = setting("STEP_EDITS_THROUGH")?
        .parse()
        .with_context(|| format!("{ENV}STEP_EDITS_THROUGH is not a number"))?;
    let made = assets::make_map(&head.tables, edits, run_id()?).await?;
    let summary = serde_json::json!({
        "snapshot": head.snapshot.to_string(),
        "partitions": head.tables.len(),
        "files": made.files,
        "bytes": made.bytes,
    });
    println!("tile-map-json {summary}");
    let word = if made.files > 0 {
        "changed"
    } else {
        "unchanged"
    };
    pipes::outcome(word, Some(&summary));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use foundation_publisher_core::partition_states::{BuiltFrom, SidoState};

    #[test]
    fn a_sido_s_input_version_is_its_rows_and_register_or_its_build_version() {
        let state = |sum: Option<&str>, version: &str| SidoState {
            version: version.to_owned(),
            current_records: 3,
            digest_sum: sum.map(str::to_owned),
        };
        let built = BuiltFrom {
            pins: BTreeMap::from([
                ("gold.place_id_registry".to_owned(), 41),
                ("silver.parcel_boundary".to_owned(), 7),
            ]),
            code_version: "c1".to_owned(),
            served_edition: "2099-12".to_owned(),
            editions: BTreeMap::new(),
        };
        let states = PartitionStates {
            sidos: BTreeMap::from([
                ("97".to_owned(), state(Some("12"), "v8")),
                ("98".to_owned(), state(Some("12"), "v7")),
                ("99".to_owned(), state(None, "v7")),
            ]),
            versions: BTreeMap::from([("v8".to_owned(), built)]),
            ..PartitionStates::default()
        };
        assert_eq!(
            input_versions(&states),
            BTreeMap::from([
                (
                    "97".to_owned(),
                    "rows:3;digest_sum:12;gold.place_id_registry:41".to_owned()
                ),
                ("98".to_owned(), "rows:3;digest_sum:12".to_owned()),
                ("99".to_owned(), "version:v7".to_owned()),
            ])
        );
    }

    /// A layer whose rows nobody named is refused: it was drawn from the parcels.
    #[test]
    fn a_unit_no_rows_are_named_for_is_refused() -> anyhow::Result<()> {
        for (unit, table) in [
            ("parcels", "gold.parcel_boundary"),
            ("admin", "gold.administrative_boundary"),
            ("complex", "gold.industrial_complex_boundary"),
            ("zoning", "silver.land_use_zone_area"),
        ] {
            assert_eq!(Rows::of(unit)?.table(), table);
        }
        assert!(Rows::of("buildings").is_err());
        Ok(())
    }
}
