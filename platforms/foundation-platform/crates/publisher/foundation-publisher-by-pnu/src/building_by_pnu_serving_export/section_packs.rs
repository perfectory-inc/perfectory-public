//! A by-PNU lane served from section packs.
//!
//! | command                                          | does                                    |
//! |--------------------------------------------------|-----------------------------------------|
//! | `plan-building-by-pnu-pack-shards`               | a bake's shards, from the manifests     |
//! | `export-building-by-pnu-section-packs`           | Gold → packs, a base or a patch         |
//! | `verify-building-by-pnu-section-pack-equality`   | gate (가): every PNU, packs = objects    |
//! | `probe-building-by-pnu-section-pack-latency`     | gate (나): cold first read, live vs pack |
//! | `publish-building-by-pnu-section-packs`          | the manifest's `section_packs` block     |
//! | `rollback-building-by-pnu-section-packs`         | the manifest a step back; a person's, for an incident |
//! | `inspect-building-by-pnu-section-packs`          | one PNU's fragments and answer          |
//! | `check-building-gateway-version-health`          | one canary step's verdict, from analytics |
//! | `monitor-building-by-pnu-serving`                | the hourly synthetic read of the live host |
//! | `verify-building-served-against-gold`            | one 시도's Gold sample = packs = live host |
//! | `retire-building-superseded-pack-generations`    | deletes generations replaced a week ago |
//!
//! Each command exists for every lane, with the lane's name in place of `building`
//! (`export-parcel-by-pnu-section-packs`, `check-unit-price-gateway-version-health`, ...): the
//! parcel lane and every lane the contract's `by_pnu_lanes` names. Environment
//! variables carry the lane's prefix (`FOUNDATION_PLATFORM_BUILDING_BY_PNU_SERVING_`,
//! `FOUNDATION_PLATFORM_UNIT_PRICE_BY_PNU_SERVING_`).

use crate::by_pnu_gateway_contract::ByPnuLane;

mod analytics;
mod bake;
mod dong_records;
mod equality;
mod expansion;
mod gate;
mod health;
mod inspect;
// Public for its memory test, which runs in a binary of its own (tests/latency_probe_memory.rs).
pub mod latency;
mod load;
mod monitor;
pub mod numbers;
mod publish;
mod read;
mod retire;
pub mod sections;
mod shard_plan;
mod takeover;
mod verify;
pub use takeover::{compare_documents, takeover_report, BasinReader};
pub mod warm;

#[cfg(test)]
mod latency_tests;
#[cfg(test)]
mod pack_lane_tests;
#[cfg(test)]
mod tests;

/// What a section pack command does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PackCommandKind {
    PlanShards,
    Export,
    VerifyEquality,
    ProbeLatency,
    Publish,
    Rollback,
    Inspect,
    CheckVersionHealth,
    Monitor,
    VerifyAgainstGold,
    /// `show-<lane>-by-pnu-serving-state`, for the lanes `main` does not name itself.
    ShowState,
    Retire,
}

/// One section pack command of one lane.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PackCommand {
    pub lane: ByPnuLane,
    pub kind: PackCommandKind,
}

/// Each kind's name around the lane's: `<verb><lane><object>`.
const KINDS: [(&str, &str, PackCommandKind); 12] = [
    ("plan-", "-by-pnu-pack-shards", PackCommandKind::PlanShards),
    ("export-", "-by-pnu-section-packs", PackCommandKind::Export),
    (
        "verify-",
        "-by-pnu-section-pack-equality",
        PackCommandKind::VerifyEquality,
    ),
    (
        "probe-",
        "-by-pnu-section-pack-latency",
        PackCommandKind::ProbeLatency,
    ),
    (
        "publish-",
        "-by-pnu-section-packs",
        PackCommandKind::Publish,
    ),
    (
        "rollback-",
        "-by-pnu-section-packs",
        PackCommandKind::Rollback,
    ),
    (
        "inspect-",
        "-by-pnu-section-packs",
        PackCommandKind::Inspect,
    ),
    (
        "check-",
        "-gateway-version-health",
        PackCommandKind::CheckVersionHealth,
    ),
    ("monitor-", "-by-pnu-serving", PackCommandKind::Monitor),
    (
        "verify-",
        "-served-against-gold",
        PackCommandKind::VerifyAgainstGold,
    ),
    ("show-", "-by-pnu-serving-state", PackCommandKind::ShowState),
    (
        "retire-",
        "-superseded-pack-generations",
        PackCommandKind::Retire,
    ),
];

impl PackCommand {
    /// Every section pack command with its name: each kind for the parcel and building lanes and
    /// every lane the contract's `by_pnu_lanes` names. `show-` is only for the
    /// contract's lanes: `main` names the parcel and building lanes' state commands itself.
    ///
    /// # Errors
    /// Returns an error when the contract cannot be read.
    pub fn all() -> anyhow::Result<Vec<(String, Self)>> {
        let lanes = ByPnuLane::all()?;
        Ok(KINDS
            .into_iter()
            .flat_map(|(verb, object, kind)| {
                lanes
                    .iter()
                    .copied()
                    .filter(move |lane| {
                        kind != PackCommandKind::ShowState || matches!(lane, ByPnuLane::Pack(_))
                    })
                    .map(move |lane| {
                        (
                            format!("{verb}{}{object}", lane.name()),
                            Self { lane, kind },
                        )
                    })
            })
            .collect())
    }

    /// The command a name spells, if it is one of `all`.
    pub fn parse(name: &str) -> Option<Self> {
        Self::all()
            .ok()?
            .into_iter()
            .find_map(|(spelled, command)| (spelled == name).then_some(command))
    }

    /// Runs the command; an export's takeover across catalogs reads the served Basin table's rows
    /// with `basin`.
    ///
    /// # Errors
    /// Whatever the command refuses.
    pub async fn run(self, basin: std::sync::Arc<dyn BasinReader>) -> anyhow::Result<()> {
        let lane = self.lane;
        match self.kind {
            PackCommandKind::PlanShards => shard_plan::plan_shards(lane).await,
            PackCommandKind::Export => bake::run(lane, basin).await,
            PackCommandKind::VerifyEquality => equality::run(lane).await,
            PackCommandKind::ProbeLatency => latency::run(lane).await,
            PackCommandKind::Publish => publish::run(lane).await,
            PackCommandKind::Rollback => crate::by_pnu_serving_manifest_publish::run(lane).await,
            PackCommandKind::Inspect => inspect::run(lane).await,
            PackCommandKind::CheckVersionHealth => health::run(lane).await,
            PackCommandKind::Monitor => monitor::run(lane).await,
            PackCommandKind::VerifyAgainstGold => verify::run(lane).await,
            PackCommandKind::ShowState => crate::by_pnu_serving_state::run(lane).await,
            PackCommandKind::Retire => retire::run(lane).await,
        }
    }
}
