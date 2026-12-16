//! The lanes a Silver refresh knows, and what each lane's contract says about running it.
//!
//! The list of lanes is this enum and the HUB family files: a hand lane needs its export's
//! environment, which is code; a family lane is an entry of a family file, with nothing in code
//! (root ADR-0551). Everything else a lane runs with (its Silver table, the Bronze sources that make one release, the export
//! command, the columns its compare reads) is the `silver_refresh` block of the lane's source
//! contract, compiled in from the same release (root ADR-0169 §2–3). A VWorld land lane's block
//! also holds the rule that reads its region and vintage from a ZIP member name and how many
//! regions make a release (step 3, `land.rs`).
use std::collections::BTreeMap;

use anyhow::{bail, ensure, Context};
use serde::Deserialize;

use super::land::{Completeness, LandRule};

/// One Silver table the refresh keeps current from its Bronze sources: hub.go.kr registers and
/// VWorld land datasets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) enum Lane {
    /// A HUB family lane: one entry of a family file (root ADR-0551).
    Family(FamilyLane),
    Titles,
    Units,
    UnitAreas,
    Floors,
    ApartmentPrice,
    ExclusiveUnit,
    PermitBasisOutline,
    RegisterMaster,
    PermitDemolitionLoss,
    EnergyElectricity,
    EnergyGas,
    RegisterSubParcel,
    PermitParking,
    PermitAnnexParking,
    PermitBuildingOutline,
    PermitMajorRepair,
    PermitStructureLedger,
    PermitFloorOverview,
    PermitTemporaryBuilding,
    PermitSiteLocation,
    HousingPermitBasisOutline,
    MaintenanceRegularInspection,
    LandCharacteristic,
    LandForestLedger,
    LandIndividualPrice,
    LandOwnership,
    LandRightRegistration,
    LandTransferHistory,
    LandUsePlan,
    LandUseZoneArea,
    LandUseZoneCode,
    RealEstateBrokerOffice,
    RealEstateBrokerMember,
}

impl Lane {
    /// Every lane: the hand lanes, then the family's.
    pub(in crate::remote_lakehouse_job) fn all() -> Vec<Self> {
        Self::HAND
            .iter()
            .copied()
            .chain(
                lakehouse_domain::hub_family_lanes()
                    .iter()
                    .map(|lane| Self::Family(FamilyLane(lane))),
            )
            .collect()
    }

    /// The lanes written as code. A slice, so a new one is a line and not a count.
    const HAND: &'static [Self] = &[
        Self::Titles,
        Self::Units,
        Self::UnitAreas,
        Self::Floors,
        Self::ApartmentPrice,
        Self::ExclusiveUnit,
        Self::PermitBasisOutline,
        Self::RegisterMaster,
        Self::PermitDemolitionLoss,
        Self::EnergyElectricity,
        Self::EnergyGas,
        Self::RegisterSubParcel,
        Self::PermitParking,
        Self::PermitAnnexParking,
        Self::PermitBuildingOutline,
        Self::PermitMajorRepair,
        Self::PermitStructureLedger,
        Self::PermitFloorOverview,
        Self::PermitTemporaryBuilding,
        Self::PermitSiteLocation,
        Self::HousingPermitBasisOutline,
        Self::MaintenanceRegularInspection,
        Self::LandCharacteristic,
        Self::LandForestLedger,
        Self::LandIndividualPrice,
        Self::LandOwnership,
        Self::LandRightRegistration,
        Self::LandTransferHistory,
        Self::LandUsePlan,
        Self::LandUseZoneArea,
        Self::LandUseZoneCode,
        Self::RealEstateBrokerOffice,
        Self::RealEstateBrokerMember,
    ];

    /// The lane's name in `LANE` (the AWS lane passes it): hyphens, the spelling its contract and
    /// evidence use.
    pub(in crate::remote_lakehouse_job) const fn id(self) -> &'static str {
        match self {
            Self::Family(lane) => lane.0.id,
            Self::Titles => "building-register-titles",
            Self::Units => "building-register-units",
            Self::UnitAreas => "building-register-unit-areas",
            Self::Floors => "building-register-floor",
            Self::ApartmentPrice => "building-register-apartment-price",
            Self::ExclusiveUnit => "building-register-exclusive-unit",
            Self::PermitBasisOutline => "building-permit-basis-outline",
            Self::RegisterMaster => "building-register-master",
            Self::PermitDemolitionLoss => "building-permit-demolition-loss",
            Self::EnergyElectricity => "building-energy-monthly-electricity",
            Self::EnergyGas => "building-energy-monthly-gas",
            Self::RegisterSubParcel => "building-register-sub-parcel",
            Self::PermitParking => "building-permit-parking",
            Self::PermitAnnexParking => "building-permit-annex-parking",
            Self::PermitBuildingOutline => "building-permit-building-outline",
            Self::PermitMajorRepair => "building-permit-major-repair",
            Self::PermitStructureLedger => "building-permit-structure-ledger",
            Self::PermitFloorOverview => "building-permit-floor-overview",
            Self::PermitTemporaryBuilding => "building-permit-temporary-building",
            Self::PermitSiteLocation => "building-permit-site-location",
            Self::HousingPermitBasisOutline => "housing-permit-basis-outline",
            Self::MaintenanceRegularInspection => "building-maintenance-regular-inspection-history",
            Self::LandCharacteristic => "land-characteristic",
            Self::LandForestLedger => "land-forest-ledger",
            Self::LandIndividualPrice => "land-individual-price",
            Self::LandOwnership => "land-ownership",
            Self::LandRightRegistration => "land-right-registration",
            Self::LandTransferHistory => "land-transfer-history",
            Self::LandUsePlan => "land-use-plan",
            Self::LandUseZoneArea => "land-use-zone-area",
            Self::LandUseZoneCode => "land-use-zone-code",
            Self::RealEstateBrokerOffice => "real-estate-broker-office",
            Self::RealEstateBrokerMember => "real-estate-broker-member",
        }
    }

    pub(in crate::remote_lakehouse_job) fn parse(raw: &str) -> anyhow::Result<Self> {
        let all = Self::all();
        all.iter()
            .copied()
            .find(|lane| lane.id() == raw)
            .with_context(|| {
                format!(
                    "unknown Silver refresh lane {raw:?}; the lanes are {}",
                    all.iter()
                        .map(|lane| lane.id())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
    }

    /// The Silver table this lane writes, the one its contract must name: `silver.<id>`, but the
    /// titles lane's table took its singular final name in the root switch (root ADR-0635,
    /// ADR-0626 §5) while the lane, its unit and its job keep their id.
    pub(in crate::remote_lakehouse_job) fn table(self) -> String {
        match self {
            // The final names the naming registry gave them on the move (root ADR-0635, S and B2).
            Self::Titles => "silver.building_register_title".to_owned(),
            Self::Units => "silver.building_register_unit".to_owned(),
            Self::UnitAreas => "silver.building_register_unit_area".to_owned(),
            _ => format!("silver.{}", self.id().replace('-', "_")),
        }
    }

    pub(in crate::remote_lakehouse_job) const fn contract_source(
        self,
    ) -> (&'static str, &'static str) {
        match self {
            Self::Family(lane) => (lane.0.family_file, lane.0.source_document),
            Self::Titles => (
                "hub-building-register-title-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/hub-building-register-title-source-objects.json"),
            ),
            Self::Units => (
                "hub-building-register-unit-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/hub-building-register-unit-source-objects.json"),
            ),
            Self::UnitAreas => (
                "hub-building-register-unit-area-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/hub-building-register-unit-area-source-objects.json"),
            ),
            Self::Floors => (
                "hub-building-register-floor-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/hub-building-register-floor-source-objects.json"),
            ),
            Self::ApartmentPrice => (
                "hub-building-register-apartment-price-source-objects.json",
                crate::building_register_apartment_price_silver_export::CONTRACT_JSON,
            ),
            Self::ExclusiveUnit => (
                "hub-building-register-exclusive-unit-source-objects.json",
                crate::building_register_exclusive_unit_silver_export::CONTRACT_JSON,
            ),
            Self::PermitBasisOutline => (
                "hub-building-permit-basis-outline-source-objects.json",
                crate::building_permit_basis_outline_silver_export::CONTRACT_JSON,
            ),
            Self::RegisterMaster => (
                "hub-building-register-master-source-objects.json",
                crate::building_register_master_silver_export::CONTRACT_JSON,
            ),
            Self::PermitDemolitionLoss => (
                "hub-building-permit-demolition-loss-source-objects.json",
                crate::building_permit_demolition_loss_silver_export::CONTRACT_JSON,
            ),
            Self::EnergyElectricity => (
                "hub-building-energy-monthly-electricity-source-objects.json",
                crate::building_energy_monthly_silver_export::ELECTRICITY_CONTRACT_JSON,
            ),
            Self::EnergyGas => (
                "hub-building-energy-monthly-gas-source-objects.json",
                crate::building_energy_monthly_silver_export::GAS_CONTRACT_JSON,
            ),
            Self::RegisterSubParcel => (
                "hub-building-register-sub-parcel-source-objects.json",
                crate::building_register_sub_parcel_silver_export::CONTRACT_JSON,
            ),
            Self::PermitParking => (
                "hub-building-permit-parking-source-objects.json",
                crate::building_permit_parking_silver_export::CONTRACT_JSON,
            ),
            Self::PermitAnnexParking => (
                "hub-building-permit-annex-parking-source-objects.json",
                crate::building_permit_annex_parking_silver_export::CONTRACT_JSON,
            ),
            Self::PermitBuildingOutline => (
                "hub-building-permit-building-outline-source-objects.json",
                crate::building_permit_building_outline_silver_export::CONTRACT_JSON,
            ),
            Self::PermitMajorRepair => (
                "hub-building-permit-major-repair-source-objects.json",
                crate::building_permit_major_repair_silver_export::CONTRACT_JSON,
            ),
            Self::PermitStructureLedger => (
                "hub-building-permit-structure-ledger-source-objects.json",
                crate::building_permit_structure_ledger_silver_export::CONTRACT_JSON,
            ),
            Self::PermitFloorOverview => (
                "hub-building-permit-floor-overview-source-objects.json",
                crate::building_permit_floor_overview_silver_export::CONTRACT_JSON,
            ),
            Self::PermitTemporaryBuilding => (
                "hub-building-permit-temporary-building-source-objects.json",
                crate::building_permit_temporary_building_silver_export::CONTRACT_JSON,
            ),
            Self::PermitSiteLocation => (
                "hub-building-permit-site-location-source-objects.json",
                crate::building_permit_site_location_silver_export::CONTRACT_JSON,
            ),
            Self::HousingPermitBasisOutline => (
                "hub-housing-permit-basis-outline-source-objects.json",
                crate::housing_permit_basis_outline_silver_export::CONTRACT_JSON,
            ),
            Self::MaintenanceRegularInspection => (
                "hub-building-maintenance-regular-inspection-history-source-objects.json",
                crate::building_maintenance_regular_inspection_history_silver_export::CONTRACT_JSON,
            ),
            Self::LandCharacteristic => (
                "vworld-land-characteristic-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/vworld-land-characteristic-source-objects.json"),
            ),
            Self::LandForestLedger => (
                "vworld-land-forest-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/vworld-land-forest-source-objects.json"),
            ),
            Self::LandIndividualPrice => (
                "vworld-land-individual-price-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/vworld-land-individual-price-source-objects.json"),
            ),
            Self::LandOwnership => (
                "vworld-land-ownership-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/vworld-land-ownership-source-objects.json"),
            ),
            Self::LandRightRegistration => (
                "vworld-land-right-registration-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/vworld-land-right-registration-source-objects.json"),
            ),
            Self::LandTransferHistory => (
                "vworld-land-transfer-history-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/vworld-land-transfer-history-source-objects.json"),
            ),
            Self::LandUsePlan => (
                "vworld-land-use-plan-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/vworld-land-use-plan-source-objects.json"),
            ),
            Self::LandUseZoneArea => (
                "vworld-land-use-zone-area-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/vworld-land-use-zone-area-source-objects.json"),
            ),
            Self::LandUseZoneCode => (
                "vworld-land-use-zone-code-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/vworld-land-use-zone-code-source-objects.json"),
            ),
            Self::RealEstateBrokerOffice => (
                "vworld-real-estate-broker-office-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/vworld-real-estate-broker-office-source-objects.json"),
            ),
            Self::RealEstateBrokerMember => (
                "vworld-real-estate-broker-member-source-objects.json",
                include_str!("../../../../../../infra/lakehouse/contracts/vworld-real-estate-broker-member-source-objects.json"),
            ),
        }
    }

    pub(in crate::remote_lakehouse_job) fn contract(self) -> anyhow::Result<LaneContract> {
        let (name, text) = self.contract_source();
        LaneContract::parse(self, text).with_context(|| {
            format!("infra/lakehouse/contracts/{name} is not a valid lane contract")
        })
    }
}

/// A family lane, compared by its id: the family is derived once, so one id is one lane.
#[derive(Clone, Copy, Debug)]
pub(in crate::remote_lakehouse_job) struct FamilyLane(&'static lakehouse_domain::HubFamilyLane);

impl PartialEq for FamilyLane {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

impl Eq for FamilyLane {}

/// How the lane's export hands rows to the load, which decides the load identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) enum ExportKind {
    /// 표제부: one local JSONL file from one staged ZIP.
    Title,
    /// 전유부: local Parquet parts from the unit, title and basis ZIPs of one export day.
    Unit,
    /// 층별개요: local Parquet parts from the floor and title ZIPs of one release (the title's floor
    /// counts judge the floor numbers), compared like the units.
    Floor,
    /// 전유공용면적: Parquet parts under a manifest from one staged ZIP, loaded part by part like the
    /// hub part lanes (root ADR-0391 addendum).
    UnitArea,
    /// A national hub ZIP streamed from R2 into Parquet parts under a manifest in the work store.
    HubParts { env_prefix: &'static str },
    /// A VWorld land CSV ZIP streamed from R2 into one Parquet handoff per Bronze object in the work
    /// store (`land_use_silver_export`, root ADR-0083); a release is one object per region, and
    /// each release (edition) is exported in its own Dagster partition (root ADR-0652).
    Land { env_prefix: &'static str },
}

impl ExportKind {
    fn parse(command: &str) -> anyhow::Result<Self> {
        if let Some(lane) = lakehouse_domain::hub_family_lane_by_export(command) {
            return Ok(Self::HubParts {
                env_prefix: lane.env_prefix,
            });
        }
        Ok(match command {
            "export-building-register-title-silver-handoff" => Self::Title,
            "export-building-register-unit-silver-handoff" => Self::Unit,
            "export-building-register-unit-area-silver-handoff" => Self::UnitArea,
            "export-building-register-floor-silver-handoff" => Self::Floor,
            "export-building-register-apartment-price-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::APARTMENT_PRICE,
            },
            "export-building-register-exclusive-unit-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::EXCLUSIVE_UNIT,
            },
            "export-building-permit-basis-outline-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::PERMIT_BASIS,
            },
            "export-building-register-master-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::REGISTER_MASTER,
            },
            "export-building-permit-demolition-loss-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::PERMIT_DEMOLITION_LOSS,
            },
            "export-building-energy-monthly-electricity-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::ENERGY_ELECTRICITY,
            },
            "export-building-energy-monthly-gas-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::ENERGY_GAS,
            },
            "export-building-register-sub-parcel-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::REGISTER_SUB_PARCEL,
            },
            "export-building-permit-parking-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::PERMIT_PARKING,
            },
            "export-building-permit-annex-parking-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::PERMIT_ANNEX_PARKING,
            },
            "export-building-permit-building-outline-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::PERMIT_BUILDING_OUTLINE,
            },
            "export-building-permit-major-repair-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::PERMIT_MAJOR_REPAIR,
            },
            "export-housing-permit-basis-outline-silver-handoff" => Self::HubParts {
                env_prefix:
                    foundation_shared_kernel::settings::prefixes::HOUSING_PERMIT_BASIS_OUTLINE,
            },
            "export-building-permit-structure-ledger-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::PERMIT_STRUCTURE_LEDGER,
            },
            "export-building-permit-floor-overview-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::PERMIT_FLOOR_OVERVIEW,
            },
            "export-building-permit-temporary-building-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::PERMIT_TEMPORARY_BUILDING,
            },
            "export-building-permit-site-location-silver-handoff" => Self::HubParts {
                env_prefix: foundation_shared_kernel::settings::prefixes::PERMIT_SITE_LOCATION,
            },
            "export-building-maintenance-regular-inspection-history-silver-handoff" => {
                Self::HubParts {
                    env_prefix:
                        foundation_shared_kernel::settings::prefixes::MAINTENANCE_REGULAR_INSPECTION,
                }
            }
            other => match crate::land_use_silver_export::export_command(other) {
                Some(export) => Self::Land {
                    env_prefix: export.env_prefix,
                },
                None => bail!("export {other:?} is not one the Silver refresh can run"),
            },
        })
    }

    /// The source roles the export reads, in the names the contract gives them. A land lane
    /// names one source and no roles: its release is regions, not roles.
    pub(in crate::remote_lakehouse_job) const fn roles(self) -> &'static [&'static str] {
        match self {
            Self::Title => &["title"],
            Self::Unit => &["basis", "title", "unit"],
            Self::UnitArea => &["unit_area"],
            Self::Floor => &["floor", "title"],
            Self::HubParts { .. } => &["source"],
            Self::Land { .. } => &[],
        }
    }

    /// Whether one load is one `source_snapshot_id` (a run) rather than one handoff part.
    pub(in crate::remote_lakehouse_job) const fn loads_as_one_run(self) -> bool {
        matches!(self, Self::Title | Self::Unit | Self::Floor)
    }
}

#[derive(Deserialize)]
struct Document {
    schema_version: u32,
    #[serde(default)]
    handoff_prefix: Option<String>,
    #[serde(default)]
    handoff_suffix: Option<String>,
    /// The hand-measured release a lane contract no longer carries (root ADR-0169 §2): present,
    /// it would read as the release while the ledger decides.
    #[serde(default)]
    selected_vintage: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    objects: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    granularity_counts: Option<serde::de::IgnoredAny>,
    silver_refresh: Block,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Block {
    #[serde(rename = "$comment", default)]
    _comment: Option<String>,
    table: String,
    /// Hub lanes: role name to Bronze source slug.
    #[serde(default)]
    roles: Option<BTreeMap<String, String>>,
    /// Land lanes: the one Bronze source slug.
    #[serde(default)]
    source: Option<String>,
    /// Land lanes: the ZIP member the export reads, with its region and vintage as named groups.
    #[serde(default)]
    member_name: Option<String>,
    /// Land lanes: what makes a vintage a release.
    #[serde(default)]
    completeness: Option<CompletenessBlock>,
    export: String,
    #[serde(default)]
    export_chunk_rows: Option<u32>,
    /// What a row's content is: every lane compares its release with the table's current rows and
    /// appends only the changed keys and the vanished keys' removal markers (root ADR-0275, ADR-0318;
    /// the last lane that appended its release whole, the prices, compares since 2026-12, ADR-0317).
    compare: CompareBlock,
    /// `object`: every Bronze object is a release of its own (월별 에너지: one usage month each,
    /// a later ledger month may publish an earlier usage month again, root ADR-0396). Absent:
    /// the newest complete provider month is the release (ADR-0169 §2).
    #[serde(default)]
    release_unit: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareBlock {
    /// The columns a row's content is: never one the load writes (`data_reference_date` changes on
    /// every row of every release and made each row look changed, root ADR-0275 step 1).
    content_columns: Vec<String>,
    /// How many leading characters of the key's first column name a compare bucket (root
    /// ADR-0318): each bucket is compared and committed alone, so a run that runs out of time
    /// resumes at the next one. 0 compares the release in one piece.
    bucket_prefix_length: u32,
    /// `release`: only the buckets the release holds are compared, so a release that states one
    /// usage month marks nothing of another month removed (root ADR-0396). Absent: every bucket
    /// either side holds (ADR-0318).
    #[serde(default)]
    bucket_scope: Option<String>,
    /// A key whose only differing content is `checksum_column` is unchanged when its two
    /// geometries are the same shape with every vertex within `metres` (JTS `equalsExact` with a
    /// tolerance): a provider's re-projection moved every zone 5-7 cm between two vintages.
    #[serde(default)]
    geometry_tolerance: Option<GeometryToleranceBlock>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GeometryToleranceBlock {
    geometry_column: String,
    checksum_column: String,
    metres: f64,
    /// The measurement the tolerance rests on: a tolerance nobody measured hides real changes.
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompletenessBlock {
    load_granularity: String,
    /// A national lane's one object. A 시도 lane states none: its 시도 are the code list's.
    #[serde(default)]
    count: Option<usize>,
    /// A 시도 lane: the table its 시도 come from, which must be the code list.
    #[serde(default)]
    regions_from: Option<String>,
    /// A listed lane: the regions a release is (root ADR-0362).
    #[serde(default)]
    regions: Option<Vec<String>>,
}

/// A lane's contract after the checks that keep a wrong value from reaching a run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct LaneContract {
    pub lane: Lane,
    pub table: lakehouse_domain::TableName,
    /// Role name to Bronze source slug; every role must have an object for a release to count.
    /// Empty for a land lane, whose release is `land`'s.
    pub roles: BTreeMap<String, String>,
    pub export: String,
    pub kind: ExportKind,
    pub export_chunk_rows: Option<u32>,
    /// The R2 prefix of the hub handoff parts (the layout's `handoff_prefix`), for part lanes.
    pub handoff_prefix: Option<String>,
    /// How a land lane finds its release in the ledger and names its handoffs.
    pub land: Option<LandRule>,
    /// The columns the compare reads as a row's content (root ADR-0275).
    pub compare_content: Vec<String>,
    /// The compare's bucket width (`CompareBlock::bucket_prefix_length`); 0 compares in one piece.
    pub compare_bucket_prefix_length: u32,
    /// The compare reads only the buckets the release holds (`CompareBlock::bucket_scope`).
    pub compare_release_buckets_only: bool,
    /// The compare's `--geometry-tolerance` value, `GEOMETRY,CHECKSUM,METRES`
    /// (`CompareBlock::geometry_tolerance`).
    pub compare_geometry_tolerance: Option<String>,
    /// Every Bronze object is its own release, loaded oldest first (`Block::release_unit`).
    pub releases_each_object: bool,
}

fn checked_prefix(prefix: Option<String>) -> anyhow::Result<String> {
    let prefix = prefix.context("the lane's contract states handoff_prefix")?;
    ensure!(
        prefix.starts_with("work/") && !prefix.ends_with('/') && !prefix.contains([',', '@']),
        "handoff_prefix must be a work/ key prefix"
    );
    Ok(prefix)
}

fn checked_slug(slug: &str, provider: &str) -> anyhow::Result<()> {
    let rest = slug.strip_prefix(provider).unwrap_or_default();
    ensure!(
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
        "{slug:?} is not a {provider} Bronze source slug"
    );
    Ok(())
}

impl LaneContract {
    pub(in crate::remote_lakehouse_job) fn parse(lane: Lane, text: &str) -> anyhow::Result<Self> {
        let document: Document = serde_json::from_str(text)?;
        ensure!(document.schema_version == 1, "unsupported schema_version");
        ensure!(
            document.selected_vintage.is_none()
                && document.objects.is_none()
                && document.granularity_counts.is_none(),
            "a lane contract names no release (selected_vintage, objects, granularity_counts): the Bronze ledger does"
        );
        let block = document.silver_refresh;
        let kind = ExportKind::parse(&block.export)?;
        ensure!(
            block.table == lane.table(),
            "silver_refresh.table is {} but lane {} writes {}",
            block.table,
            lane.id(),
            lane.table()
        );
        let table = lakehouse_domain::TableName::known(&block.table).with_context(|| {
            format!(
                "silver_refresh.table {} names no contract table",
                block.table
            )
        })?;
        if let ExportKind::Land { .. } = kind {
            let export = crate::land_use_silver_export::export_command(&block.export)
                .context("a land lane runs a land export")?;
            ensure!(
                export.table == block.table,
                "{} writes {}, not {}",
                block.export,
                export.table,
                block.table
            );
            ensure!(
                block.roles.is_none() && block.export_chunk_rows.is_none(),
                "a land lane names one source and no roles or chunk size"
            );
            let source = block.source.context("a land lane states its source")?;
            checked_slug(&source, "vworldkr__")?;
            let completeness = block
                .completeness
                .context("a land lane states its completeness")?;
            // The 시도 are the code list's on the vintage's day, never a number written here: a
            // hand-written 17 refused every release after the 2026-07-01 merger.
            let code_list = lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.table_name;
            let listed_regions = completeness.regions.clone().unwrap_or_default();
            let completeness = match (
                completeness.load_granularity.as_str(),
                completeness.count,
                completeness.regions_from.as_deref(),
                completeness.regions.as_ref().map(Vec::len),
            ) {
                ("sido", None, Some(from), None) if from == code_list => Completeness::Sido,
                ("national", Some(1), None, None) => Completeness::National,
                // A region listed twice or blank would make a release wait for nothing.
                ("listed", None, None, Some(count))
                    if count > 0
                        && listed_regions
                            .iter()
                            .all(|region| !region.trim().is_empty())
                        && listed_regions
                            .iter()
                            .collect::<std::collections::BTreeSet<_>>()
                            .len()
                            == count =>
                {
                    Completeness::Listed
                }
                (granularity, count, from, listed) => bail!(
                    "completeness {granularity} count={count:?} regions_from={from:?} \
                     regions={listed:?} is neither sido from {code_list} (no count), national 1, \
                     nor listed with distinct regions"
                ),
            };
            // The label the hand loads wrote (`vworldkr-land-use-plan:<vintage>`), so a release
            // they loaded is the same release here.
            let label = source.replace("__", "-").replace('_', "-");
            let handoff_suffix = document
                .handoff_suffix
                .context("a land lane's contract states handoff_suffix")?;
            ensure!(
                handoff_suffix == export.handoff_suffix,
                "{} writes its handoff as {}, not {handoff_suffix}",
                block.export,
                export.handoff_suffix
            );
            let rule = LandRule {
                source,
                member_name: block
                    .member_name
                    .context("a land lane states its member_name rule")?,
                completeness,
                listed_regions,
                snapshot_label: label,
                handoff_prefix: checked_prefix(document.handoff_prefix)?,
                handoff_suffix,
            };
            rule.member_regex()?;
            ensure!(
                block.release_unit.is_none(),
                "a land lane's release is its vintage's regions, not one object"
            );
            let (
                compare_content,
                compare_bucket_prefix_length,
                compare_release_buckets_only,
                compare_geometry_tolerance,
            ) = checked_compare_block(&block.table, block.compare)?;
            return Ok(Self {
                lane,
                table,
                roles: BTreeMap::new(),
                export: block.export,
                kind,
                export_chunk_rows: None,
                handoff_prefix: Some(rule.handoff_prefix.clone()),
                land: Some(rule),
                compare_content,
                compare_bucket_prefix_length,
                compare_release_buckets_only,
                compare_geometry_tolerance,
                releases_each_object: false,
            });
        }
        ensure!(
            block.source.is_none() && block.member_name.is_none() && block.completeness.is_none(),
            "a hub lane reads roles from the ledger month, not land member names"
        );
        let (
            compare_content,
            compare_bucket_prefix_length,
            compare_release_buckets_only,
            compare_geometry_tolerance,
        ) = checked_compare_block(&block.table, block.compare)?;
        let releases_each_object = match block.release_unit.as_deref() {
            None => false,
            Some("object") => true,
            Some(other) => bail!("{}: release_unit {other:?} is not `object`", block.table),
        };
        // An object states one bucket's keys: compared against every bucket, the months it does not
        // hold would all read as removed.
        ensure!(
            !releases_each_object
                || (compare_release_buckets_only && compare_bucket_prefix_length > 0),
            "{}: a lane whose objects are releases compares only the buckets each release holds",
            block.table
        );
        let block_roles = block
            .roles
            .context("a hub lane names the roles of its release")?;
        let roles: Vec<&str> = block_roles.keys().map(String::as_str).collect();
        ensure!(
            roles == kind.roles(),
            "{} reads the roles {:?}, the contract names {roles:?}",
            block.export,
            kind.roles()
        );
        for slug in block_roles.values() {
            checked_slug(slug, "hubgokr__")?;
        }
        let handoff_prefix = if kind.loads_as_one_run() {
            ensure!(
                block.export_chunk_rows.is_some() == (kind != ExportKind::Title),
                "export_chunk_rows is for the Parquet exports and only them"
            );
            None
        } else {
            // The unit-area export cuts its own parts (`export_chunk_rows` rows each); a hub part
            // lane's engine reads its part size from the layout.
            ensure!(
                block.export_chunk_rows.is_some() == (kind == ExportKind::UnitArea),
                "only the unit-area export names its part size (export_chunk_rows)"
            );
            Some(checked_prefix(document.handoff_prefix)?)
        };
        Ok(Self {
            lane,
            table,
            roles: block_roles,
            export: block.export,
            kind,
            export_chunk_rows: block.export_chunk_rows,
            handoff_prefix,
            land: None,
            compare_content,
            compare_bucket_prefix_length,
            compare_release_buckets_only,
            compare_geometry_tolerance,
            releases_each_object,
        })
    }
}

type CheckedCompare = (Vec<String>, u32, bool, Option<String>);

fn checked_compare_block(table: &str, compare: CompareBlock) -> anyhow::Result<CheckedCompare> {
    let release_buckets_only = match compare.bucket_scope.as_deref() {
        None => false,
        Some("release") => true,
        Some(other) => bail!("{table}: compare.bucket_scope {other:?} is not `release`"),
    };
    // A PNU's 시도 is 2 characters; a bucket narrower than a register id's whole length still splits.
    ensure!(
        compare.bucket_prefix_length <= 19,
        "{table}: compare.bucket_prefix_length {} is wider than any key it buckets",
        compare.bucket_prefix_length
    );
    let content = checked_compare(table, compare.content_columns)?;
    let tolerance = compare
        .geometry_tolerance
        .map(|tolerance| checked_tolerance(table, &content, &tolerance))
        .transpose()?;
    Ok((
        content,
        compare.bucket_prefix_length,
        release_buckets_only,
        tolerance,
    ))
}

/// A tolerance above 0 and at most 1 m, with a measured reason, over a geometry column of the
/// table outside the content whose checksum is a content column; as `GEOMETRY,CHECKSUM,METRES`.
fn checked_tolerance(
    table: &str,
    content: &[String],
    tolerance: &GeometryToleranceBlock,
) -> anyhow::Result<String> {
    let contract = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(table)
        .with_context(|| format!("{table} has no lakehouse contract"))?;
    let GeometryToleranceBlock {
        geometry_column: geometry,
        checksum_column: checksum,
        metres,
        reason,
    } = tolerance;
    ensure!(
        *metres > 0.0 && *metres <= 1.0,
        "{table}: compare.geometry_tolerance.metres {metres} is not above 0 and at most 1"
    );
    ensure!(
        !reason.trim().is_empty(),
        "{table}: compare.geometry_tolerance states the measurement it rests on (reason)"
    );
    ensure!(
        content.contains(checksum)
            && !content.contains(geometry)
            && contract.columns.iter().any(|c| c.name == geometry.as_str()),
        "{table}: compare.geometry_tolerance compares {geometry}, a column outside the content,          when {checksum}, a content column, is the only difference"
    );
    Ok(format!("{geometry},{checksum},{metres}"))
}

/// Content columns a lane may compare: its table's own, the table marks vanished keys, and none is
/// part of the key (the compare job refuses the load's own columns as well).
fn checked_compare(table: &str, content: Vec<String>) -> anyhow::Result<Vec<String>> {
    let contract = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(table)
        .with_context(|| format!("{table} has no lakehouse contract"))?;
    let latest = contract
        .current_row_latest()
        .filter(|latest| latest.removal_column.is_some())
        .with_context(|| {
            format!(
                "{table} must mark vanished keys (current_row_latest.removal_column) to compare"
            )
        })?;
    ensure!(!content.is_empty(), "compare.content_columns lists nothing");
    for column in &content {
        ensure!(
            contract.columns.iter().any(|c| c.name == column)
                && !latest.key.contains(&column.as_str()),
            "compare.content_columns names {column}, which is not a non-key column of {table}"
        );
    }
    Ok(content)
}
