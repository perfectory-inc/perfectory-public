#![allow(
    clippy::nursery,
    clippy::pedantic,
    clippy::print_stderr,
    clippy::print_stdout,
    clippy::result_large_err,
    clippy::too_many_arguments,
    clippy::type_complexity
)]
#![cfg_attr(
    test,
    allow(
        clippy::err_expect,
        clippy::expect_used,
        clippy::panic,
        clippy::unwrap_used
    )
)]

//! foundation-platform outbox publisher service entrypoint.
//!
//! The service publishes pending Catalog outbox rows and can run an explicit R2
//! smoke test for the vector tile manifest storage path.

use std::{env, fs, future::Future, path::Path, pin::Pin, sync::Arc};

use anyhow::{bail, Context};
use foundation_outbox::{
    object_storage::{
        validate_r2_smoke_object_key, ObjectStorageSmokeReport, DEFAULT_R2_SMOKE_OBJECT_KEY,
    },
    CatalogEventBroadcaster, EventBroadcaster, LoggingBroadcaster, LoggingObjectStorage,
    ObjectStorageService, OutboxScope, OutboxWorker, PgVectorTileManifestReader, PublisherConfig,
    R2ObjectStorage, WebhookBroadcaster,
};
use sqlx::PgPool;
use tokio::sync::watch;
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

mod administrative_boundary_postgis_publish;
mod administrative_boundary_runtime_promote;
mod administrative_boundary_static_release_publish;
mod administrative_spatial_scope_registry;
use foundation_publisher_collection::bronze_line_objects;
use foundation_publisher_collection::bronze_object_members;
use foundation_publisher_collection::bronze_object_storage;
use foundation_publisher_collection::bronze_schema_profile;
use foundation_publisher_collection::building_hub_bulk_collect;
use foundation_publisher_collection::building_hub_bulk_collection_plan;
use foundation_publisher_collection::building_hub_bulk_ingest;
use foundation_publisher_silver::building_register_floor_silver_export;
use foundation_publisher_silver::hub_provider_release;
use foundation_publisher_tiles::boundary_static_release_publish;
mod bronze_epoch;
mod bronze_ledger_move;
mod bronze_ledger_objects;
mod building_register_title_silver_export;
mod building_register_unit_area_silver_export;
mod building_register_unit_silver_export;
mod canonical_release_proof;
mod code_go_kr_legal_dong_collect;
mod compare_real_transaction_sources;
mod complex_catalog_current;
#[cfg(unix)]
mod courtauction_go_kr_collect;
mod courtauction_silver_load;
mod data_go_kr_file_data_collect;
mod data_go_kr_file_data_silver_load;
mod data_go_kr_onbid_collect;
mod data_go_kr_rtms_collect;
mod dbase_table;
mod describe_checks;
mod describe_requirements;
mod industrial_complex_address_resolution_build;
mod industrial_complex_address_source_collect;
mod industrial_complex_boundary_postgis_publish;
mod industrial_complex_boundary_runtime_promote;
mod industrial_complex_boundary_silver_export;
mod industrial_complex_boundary_static_release_publish;
mod industrial_complex_bronze_raw_jsonl_export;
mod industrial_complex_canonical_load;
mod industrial_complex_gold_pointer_publish;
mod industrial_complex_gold_profile_export;
mod industrial_complex_notice_collect;
mod industrial_land_sale_notice_collect;
mod lakehouse_object_listing;
mod onbid_silver_load;
mod silver_load_lane;
mod silver_load_objects;
#[cfg(test)]
mod test_table_pass;
mod vworld_dataset_sweep_collect;
mod vworld_parcel_edition_collect;
mod vworld_parcel_number_change_collect;
mod vworld_raon_archives_collect;
use foundation_publisher_core::industrial_complex_gold_profile_store;
mod industrial_complex_silver_export;
mod lakehouse_catalog_reconcile;
mod lakehouse_catalog_writes_check;
mod lakehouse_file_shapes;
mod lakehouse_inventory;
mod lakehouse_partitions;
mod lakehouse_quality_rules_evaluate;
mod lakehouse_query;
mod lakehouse_reader;
mod lakehouse_registry_control;
#[cfg(test)]
mod test_crosswalk;
use foundation_publisher_core::lakehouse_snapshot_scan;
use foundation_publisher_silver::land_use_silver_export;
#[cfg(test)]
mod main_tests;
mod media_index_delta;
mod media_store;
mod onbid_media;
mod prometheus_text;
use foundation_publisher_by_pnu::building_by_pnu_serving_export;
use foundation_publisher_by_pnu::by_pnu_serving_manifest_publish;
use foundation_publisher_by_pnu::by_pnu_serving_rebase;
use foundation_publisher_by_pnu::by_pnu_serving_state;
use foundation_publisher_core::by_pnu_gateway_contract;
#[cfg(test)]
#[cfg(test)]
use foundation_publisher_core::test_support;
mod handoff_object_support;
mod juso_electronic_map_base;
mod juso_electronic_map_collect;
use foundation_publisher_tiles::lakehouse_tile_bake;
mod building_register_floor_history_check;
mod building_register_floor_silver_load;
mod gold_documents_check;
mod gold_takeover_sides;
mod gold_versions_change_set;
mod gold_versions_commit;
mod gold_versions_support;
mod industrial_complex_notice_silver_load;
mod industrial_complex_silver_load;
mod industrial_land_sale_notice_silver_load;
mod kind_versions_build;
mod lineage_review_items_load;
mod lineage_review_queue_versions_build;
mod lineage_steward_fold;
mod map_edit_handoff_export;
mod parcel_boundary_handoff_export;
mod parcel_lineage_derive;
mod parcel_matching_gate;
use foundation_publisher_collection::national_data_collection_rollout_approval_check;
mod official_administrative_boundary_source_snapshot;
use foundation_publisher_collection::page_collector;
mod parcel_boundary_handoff;
mod parcel_boundary_postgis_publish;
mod parcel_boundary_runtime_promote;
mod parcel_boundary_static_release_publish;
use foundation_publisher_by_pnu::parcel_by_pnu_serving_export;
mod parcel_projection_digest;
mod parcel_publication_contract;
mod parcel_publication_evidence_sealer;
mod parcel_publication_evidence_writer;
mod place_id_versions_build;
mod postgis_parcel_boundary_mirror_national_rebuild;
mod postgis_parcel_boundary_mirror_rebuild;
use foundation_publisher_collection::provider_acquisition_import;
use foundation_publisher_collection::provider_acquisition_plan;
use foundation_publisher_collection::public_data_bronze_lane_orchestrator;
use foundation_publisher_core::public_data_control_support;
mod publish_lakehouse_lineage_event;
mod publisher_runtime;
#[cfg(test)]
use publisher_runtime::{parse_webhook_endpoint_specs, write_r2_smoke_metrics};
use publisher_runtime::{run_publisher, run_publisher_once, run_r2_smoke};
mod r2_billing_export_collect;
mod r2_billing_usage_metrics;
mod r2_bronze_key_cleanup_candidates;
mod r2_bronze_key_migration;
mod r2_bronze_key_migration_plan;
mod r2_cleanup_verify;
use foundation_publisher_core::r2_command_support;
mod r2_delete_candidates;
mod r2_inventory_audit;
use foundation_publisher_collection::rt_molit_real_transaction_collect;
use foundation_publisher_core::r2_layout;
use foundation_publisher_core::runtime_environment;
use foundation_publisher_silver::remote_lakehouse_job;
mod serving_source_lineage_register;
mod shapefile_polygon_reader;
mod staging_namespace;
mod steward_ledger_move;
use foundation_publisher_tiles::static_release_readdress;
use foundation_publisher_tiles::static_release_toolchain;
use foundation_publisher_tiles::tile_derivative_object_storage;
mod audit_digest;
mod audit_import;
mod intelligence_documents_load;
mod legal_dong_code_snapshot_load;
mod legal_dong_pairing_load;
mod lineage_stewardship_lane;
mod parcel_boundaries_silver_load;
mod parcel_number_change_history_load;
mod parcel_registry_load;
mod real_estate_broker_lookup_load;
mod registered_factory_silver_load;
mod rt_molit_silver_load;
mod unit_official_price_projection_load;
mod unit_official_price_versions_build;
use foundation_publisher_collection::vworld_cadastral_silver_shard_export;
use foundation_publisher_collection::vworld_dataset_collection_plan;
use foundation_publisher_collection::vworld_dataset_file_ingest;
use foundation_publisher_collection::vworld_dataset_file_inventory;
use foundation_publisher_tiles::vector_tile_runtime_promote;

use crate::public_data_control_support::{optional_env_value, required_env_value};

const TOKIO_WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;
/// `1` makes the command end with its `foundation-run-usage` line (`run_usage_line`). Opt-in: a command that
/// succeeds otherwise writes nothing to stderr, and callers may hold it to that. The lane runners set it on
/// both sides (scripts/ops/collector-state-publish.sh, orchestration/dagster/aws/collect_lane.py).
const RUN_USAGE_ENV: &str = "FOUNDATION_PLATFORM_RUN_USAGE";

type CommandFuture = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Command {
    AuditR2Inventory,
    BuildIndustrialComplexAddressResolution,
    CollectCodeGoKrLegalDong,
    CollectDataGoKrOnbid,
    CollectDataGoKrRtms,
    CompareRealTransactionSources,
    CollectVWorldParcelEdition,
    CollectVWorldDatasetSweep,
    CollectVWorldDatasetFiles,
    CollectVWorldRaonArchives,
    CollectVWorldParcelNumberChange,
    CollectBuildingHubBulk,
    CollectBuildingHubFiles,
    LoadDataGoKrOnbidSilver,
    LoadDataGoKrFileDataSilver,
    LoadRegisteredFactorySilver,
    LoadLegalDongCodeSnapshot,
    ProbeParcelRegistry,
    LoadParcelRegistry,
    LoadParcelNumberChangeHistory,
    ExportLegalDongPairingInputs,
    AppendLegalDongCodeChanges,
    IntelligenceDocuments,
    CollectRtMolitRealTransaction,
    LoadRtMolitRealTransactionSilver,
    CollectCourtauctionGoKr,
    CheckCourtauctionGoKrReach,
    LoadCourtauctionGoKrSilver,
    CollectDataGoKrFileData,
    CollectJusoElectronicMap,
    PlanSilverLoadObjects,
    ListLakehouseObjects,
    ListRecoveryObjects,
    MediaIndexDelta,
    MergePmtilesArchives,
    CollectIndustrialComplexAddressSource,
    CollectIndustrialComplexNoticeAttachments,
    CollectIndustrialLandSaleNotices,
    DeleteR2Candidates,
    ExportBuildingRegisterFloorSilverHandoff,
    StageBuildingRegisterFloorInputs,
    RunBuildingRegisterFloorCycle,
    StopBuildingRegisterFloorCycle,
    StopGoldPanelRebuild,
    StopLakehouseMaintenance,
    RunSilverRefresh,
    StopSilverRefresh,
    StopParcelTileBake,
    StopUnitPriceVersions,
    ExportBuildingRegisterApartmentPriceSilverHandoff,
    ExportBuildingRegisterExclusiveUnitSilverHandoff,
    ExportBuildingPermitBasisOutlineSilverHandoff,
    ExportHousingPermitBasisOutlineSilverHandoff,
    ExportBuildingRegisterMasterSilverHandoff,
    ExportBuildingPermitDemolitionLossSilverHandoff,
    ExportBuildingEnergyMonthlyElectricitySilverHandoff,
    ExportBuildingEnergyMonthlyGasSilverHandoff,
    ExportBuildingRegisterSubParcelSilverHandoff,
    ExportBuildingPermitParkingSilverHandoff,
    ExportBuildingPermitAnnexParkingSilverHandoff,
    ExportBuildingPermitBuildingOutlineSilverHandoff,
    ExportBuildingPermitMajorRepairSilverHandoff,
    ExportBuildingPermitStructureLedgerSilverHandoff,
    ExportBuildingPermitFloorOverviewSilverHandoff,
    ExportBuildingPermitTemporaryBuildingSilverHandoff,
    ExportBuildingPermitSiteLocationSilverHandoff,
    ExportBuildingMaintenanceRegularInspectionSilverHandoff,
    ExportBuildingRegisterUnitAreaSilverHandoff,
    ExportBuildingRegisterTitleSilverHandoff,
    ExportBuildingRegisterUnitSilverHandoff,
    ExportIndustrialComplexBoundarySilverHandoff,
    ExportIndustrialComplexBronzeRawJsonl,
    ExportIndustrialComplexGoldProfiles,
    ExportIndustrialComplexSilverHandoff,
    ExportParcelByPnuServing,
    ExportBuildingByPnuServing,
    SectionPacks(building_by_pnu_serving_export::section_packs::PackCommand),
    /// `export-<lane>-silver-handoff` of a HUB family lane (root ADR-0551), by its lane id.
    ExportHubFamilySilverHandoff(&'static str),
    ExportVWorldCadastralShapefileSilverHandoff,
    ExportVWorldCadastralSilverHandoffShard,
    ExportLandUsePlanSilverHandoff,
    ExportLandUseZoneCodeSilverHandoff,
    ExportLandUseZoneAreaSilverHandoff,
    ExportJusoElectronicMapBaseSilverHandoff,
    ExportLandIndividualPriceSilverHandoff,
    ExportLandCharacteristicSilverHandoff,
    ExportLandForestSilverHandoff,
    ExportLandTransferHistorySilverHandoff,
    ExportLandRightRegistrationSilverHandoff,
    ExportLandOwnershipSilverHandoff,
    ExportRealEstateBrokerOfficeSilverHandoff,
    ExportRealEstateBrokerMemberSilverHandoff,
    EvaluateLakehouseQualityRules,
    IngestBuildingHubBulkCollection,
    IngestBuildingHubBulkFile,
    PlanBuildingHubBulkCollection,
    PlanProviderAcquisitionJobs,
    PlanVWorldDatasetCollection,
    CheckR2RuntimeTarget,
    PublishAdministrativeBoundaryPostgis,
    PublishAdministrativeBoundaryStaticRelease,
    PublishIndustrialComplexBoundaryPostgis,
    PublishIndustrialComplexBoundaryStaticRelease,
    ProveIndustrialComplexBoundaryStaticReleaseMutationGuards,
    PublishParcelBoundaryPostgis,
    PublishParcelBoundaryStaticRelease,
    ReaddressStaticRelease,
    ExportMapEditHandoff,
    BakeLakehouseTiles,
    LoadUnitOfficialPriceProjection,
    LoadRealEstateBrokerLookup,
    ImportAuditEvents,
    PrepareAuditDigest,
    RecordAuditDigest,
    LoadLineageReviewItems,
    MeasureBronzeObjectMembers,
    ClearStagingNamespace,
    ExportLineageStewardFold,
    AppendLineageStewardFold,
    DeriveParcelLineage,
    LoadIndustrialComplexNoticeSilver,
    LoadIndustrialLandSaleNoticeSilver,
    PlanIndustrialComplexSilverInputs,
    LoadIndustrialComplexSilver,
    CheckBuildingRegisterFloorHistory,
    LoadBuildingRegisterFloorSilver,
    ExportParcelBoundaryHandoff,
    BuildParcelBoundaryServedVersions,
    BuildParcelNearbyVersions,
    BuildParcelRealTransactionVersions,
    RunParcelMatchingGate,
    BuildParcelRegisterMastersVersions,
    BuildParcelDemolitionsVersions,
    BuildParcelEnergyVersions,
    BuildParcelSubParcelsVersions,
    BuildParcelBuildingPermitsVersions,
    BuildLineageReviewQueueVersions,
    BuildPlaceIdVersions,
    BuildParcelPanelVersions,
    BuildParcelOwnershipVersions,
    BuildParcelFactoriesVersions,
    BuildComplexCatalogVersions,
    BuildParcelPublicAuctionVersions,
    BuildUnitPriceVersions,
    BuildUnitOfficialPriceVersions,
    ExportUnitOfficialPriceTakeoverSides,
    BuildParcelCourtAuctionVersions,
    ExportGoldVersionsChangeSet,
    ExportGoldTakeoverSides,
    ShowGoldTakeoverSwitch,
    QueryTakeoverSides,
    ExportLegalDongStewardDecisions,
    RecordLineageStewardFolds,
    SealParcelPublicationEvidence,
    WriteParcelPublicationEvidence,
    PromoteAdministrativeBoundaryRuntime,
    PromoteIndustrialComplexBoundaryRuntime,
    PromoteParcelBoundaryRuntime,
    CollectR2BillingExport,
    RunPublicDataBronzeCollectionLanes,
    WriteAdministrativeSpatialScopeRegistry,
    WriteOfficialAdministrativeBoundarySourceSnapshot,
    WriteCanonicalReleaseProof,
    WriteR2BronzeKeyCleanupCandidates,
    WriteR2BronzeKeyMigrationPlan,
    ImportProviderAcquisitionLanding,
    LoadIndustrialComplexCanonical,
    IngestVWorldDatasetFiles,
    InventoryVWorldDatasetFiles,
    PublishIndustrialComplexGoldPointer,
    PublishIndustrialComplexGoldPointers,
    PublishLakehouseLineageEvent,
    PublishParcelByPnuServingManifest,
    PublishBuildingByPnuServingManifest,
    ShowParcelByPnuServingState,
    ShowBuildingByPnuServingState,
    VerifyParcelByPnuServingRebase,
    PublishOutboxOnce,
    R2BillingUsageMetrics,
    RebuildPostgisParcelBoundaryMirror,
    RebuildPostgisParcelBoundaryMirrorNational,
    RebuildPostgisParcelBoundaryMirrorNationalFromContract,
    RegisterServingSourceLineage,
    RunPublisher,
    InventoryLakehouse,
    LakehouseFileShapes,
    LakehousePartitions,
    LakehouseQuery,
    MigrateR2BronzeKeys,
    SeedLakehouseRegistry,
    SmokeR2,
    VerifyStaticReleaseToolchain,
    VerifyLakehouseEngineExtensions,
    VerifyLakehouseRegistry,
    CheckLakehouseCatalogWrites,
    ReconcileLakehouseCatalog,
    VerifyR2Cleanup,
    ValidateTileDerivativeR2,
    RekeyBronzeEpoch,
    ExportBronzeLedgerRows,
    ImportBronzeLedgerRows,
    RunIndustrialLandSaleNoticeSilver,
    RunIndustrialComplexNoticeSilver,
    RunDataGoKrFileDataSilver,
    RunRegisteredFactorySilver,
    RunLegalDongCodeSnapshotSilver,
    RunParcelNumberChangeHistorySilver,
    RunParcelBoundariesSilver,
    RunLineageStewardship,
    RunCourtAuctionSilver,
    RunOnbidPublicAuctionSilver,
}

fn main() -> anyhow::Result<()> {
    // `describe-requirements <command>...` and `describe-checks <command>...` name other commands,
    // so they are read before the parser, which takes one word.
    let words: Vec<String> = env::args().skip(1).collect();
    if words.first().map(String::as_str) == Some(describe_requirements::COMMAND) {
        let known = |command: &str| parse_command(["", command]).is_ok();
        println!("{}", describe_requirements::answer(&words[1..], known));
        return Ok(());
    }
    if words.first().map(String::as_str) == Some(describe_checks::COMMAND) {
        let known = |command: &str| parse_command(["", command]).is_ok();
        println!("{}", describe_checks::answer(&words[1..], known)?);
        return Ok(());
    }
    let command = parse_command(env::args())?;
    let started = std::time::Instant::now();
    let result = run_command_runtime(command);
    // Before an error's lines, so a failed run still ends on its error.
    if env::var(RUN_USAGE_ENV).is_ok_and(|value| value == "1") {
        eprintln!(
            "{}",
            run_usage_line(
                started.elapsed(),
                &fs::read_to_string("/proc/self/status").unwrap_or_default(),
                foundation_outbox::object_storage::r2_bytes_written(),
            )
        );
    }
    result
        .map_err(exit_if_refused)
        .map_err(exit_if_provider_side)
}

/// The line a command ends with when `RUN_USAGE_ENV` asks.
///
/// The same on the host and on AWS (W101c overlap, root ADR-0616 §7): its wall time, the process's peak
/// resident set as the kernel keeps it (`VmHWM`: no page cache, unlike a cgroup's peak), and the bytes it
/// landed in R2 (`r2_bytes_written`). Off Linux the peak is `unknown`.
fn run_usage_line(elapsed: std::time::Duration, proc_status: &str, r2_bytes: u64) -> String {
    let peak = proc_status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .and_then(|value| {
            value
                .trim()
                .trim_end_matches("kB")
                .trim()
                .parse::<u64>()
                .ok()
        })
        .map_or_else(|| "unknown".to_owned(), |kib| kib.to_string());
    format!(
        "foundation-run-usage seconds={:.1} peak_rss_kib={peak} r2_bytes_written={r2_bytes}",
        elapsed.as_secs_f64()
    )
}

/// A provider that did not serve or refuses the account exits with its own code and one outcome
/// line (`foundation_publisher_core::provider_outcome`, root ADR-0363), so the staging smoke and
/// the jobs tell the provider's side from the release's.
fn exit_if_provider_side(error: anyhow::Error) -> anyhow::Error {
    if let Some((line, code)) = foundation_publisher_core::provider_outcome::provider_side(&error) {
        eprintln!("Error: {error:?}");
        eprintln!("{line}");
        std::process::exit(code);
    }
    error
}

/// `merge-pmtiles-archives` (root ADR-0613): the tile bake's partition merge on its own, to measure it on
/// given archives. Every `*.pmtiles` in `FOUNDATION_PLATFORM_PMTILES_MERGE_INPUT_DIRECTORY`, in name order,
/// into `FOUNDATION_PLATFORM_PMTILES_MERGE_OUTPUT` (a new file), stopped after
/// `FOUNDATION_PLATFORM_PMTILES_MERGE_DEADLINE_SECONDS` (default 3600). One JSON line of what it did.
fn merge_pmtiles_archives() -> anyhow::Result<()> {
    let setting = |name: &str| env::var(name).with_context(|| format!("{name} is not set"));
    let directory = setting("FOUNDATION_PLATFORM_PMTILES_MERGE_INPUT_DIRECTORY")?;
    let out = setting("FOUNDATION_PLATFORM_PMTILES_MERGE_OUTPUT")?;
    let seconds = match env::var("FOUNDATION_PLATFORM_PMTILES_MERGE_DEADLINE_SECONDS") {
        Ok(value) => value.parse::<u64>().context(
            "FOUNDATION_PLATFORM_PMTILES_MERGE_DEADLINE_SECONDS is not a number of seconds",
        )?,
        Err(_) => 3600,
    };
    let started = std::time::Instant::now();
    let merged = foundation_publisher_tiles::lakehouse_tile_bake::pmtiles_merge::merge_directory(
        Path::new(&directory),
        Path::new(&out),
        started + std::time::Duration::from_secs(seconds),
    )?;
    println!(
        "{}",
        serde_json::json!({
            "archives": merged.archives,
            "tiles": merged.tiles,
            "copied": merged.copied,
            "merged": merged.merged,
            "seconds": started.elapsed().as_secs_f64(),
        })
    );
    Ok(())
}

/// A refusal of the inputs exits `REFUSED_EXIT_CODE`, so the bakes do not retry it; any other
/// error returns to exit 1, which they retry (`foundation_publisher_core::refusal`).
fn exit_if_refused(error: anyhow::Error) -> anyhow::Error {
    use foundation_publisher_core::refusal::{is_refused, REFUSED_EXIT_CODE};
    if is_refused(&error) {
        eprintln!("Error: {error:?}");
        std::process::exit(REFUSED_EXIT_CODE);
    }
    error
}

fn run_command_runtime(command: Command) -> anyhow::Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(TOKIO_WORKER_STACK_BYTES)
        .build()
        .context("failed to build outbox-publisher Tokio runtime")?
        .block_on(run_command(command))
}

async fn run_command(command: Command) -> anyhow::Result<()> {
    let log_writer = tracing_subscriber::fmt::writer::BoxMakeWriter::new(std::io::stdout);
    tracing_subscriber::registry()
        .with(EnvFilter::from_default_env())
        .with(fmt::layer().json().with_writer(log_writer))
        .init();

    let future: CommandFuture = match command {
        Command::AuditR2Inventory => Box::pin(r2_inventory_audit::run()),
        Command::BuildIndustrialComplexAddressResolution => {
            Box::pin(async { industrial_complex_address_resolution_build::run() })
        }
        Command::CollectCodeGoKrLegalDong => Box::pin(code_go_kr_legal_dong_collect::run()),
        Command::CollectDataGoKrOnbid => Box::pin(data_go_kr_onbid_collect::run()),
        Command::CollectDataGoKrRtms => Box::pin(data_go_kr_rtms_collect::run()),
        Command::CompareRealTransactionSources => Box::pin(compare_real_transaction_sources::run()),
        Command::CollectVWorldParcelEdition => Box::pin(vworld_parcel_edition_collect::run()),
        Command::CollectVWorldDatasetSweep => Box::pin(vworld_dataset_sweep_collect::run()),
        Command::CollectVWorldDatasetFiles => Box::pin(vworld_dataset_sweep_collect::run_files()),
        Command::CollectVWorldRaonArchives => Box::pin(vworld_raon_archives_collect::run()),
        Command::CollectVWorldParcelNumberChange => {
            Box::pin(vworld_parcel_number_change_collect::run())
        }
        Command::CollectBuildingHubBulk => Box::pin(building_hub_bulk_collect::run()),
        Command::CollectBuildingHubFiles => Box::pin(building_hub_bulk_collect::run_files()),
        Command::LoadDataGoKrOnbidSilver => Box::pin(onbid_silver_load::run()),
        Command::LoadDataGoKrFileDataSilver => {
            Box::pin(data_go_kr_file_data_silver_load::run())
        }
        Command::LoadRegisteredFactorySilver => Box::pin(registered_factory_silver_load::run()),
        Command::LoadLegalDongCodeSnapshot => Box::pin(legal_dong_code_snapshot_load::run()),
        Command::ProbeParcelRegistry => Box::pin(parcel_registry_load::probe()),
        Command::LoadParcelRegistry => Box::pin(parcel_registry_load::run()),
        Command::LoadParcelNumberChangeHistory => {
            Box::pin(parcel_number_change_history_load::run())
        }
        Command::ExportLegalDongPairingInputs => Box::pin(legal_dong_pairing_load::export()),
        Command::AppendLegalDongCodeChanges => Box::pin(legal_dong_pairing_load::append_changes()),
        Command::IntelligenceDocuments => Box::pin(intelligence_documents_load::run()),
        Command::LoadCourtauctionGoKrSilver => Box::pin(courtauction_silver_load::run()),
        Command::LoadRtMolitRealTransactionSilver => Box::pin(rt_molit_silver_load::run()),
        Command::CollectRtMolitRealTransaction => {
            Box::pin(rt_molit_real_transaction_collect::run())
        }
        #[cfg(unix)]
        Command::CollectCourtauctionGoKr => Box::pin(courtauction_go_kr_collect::run()),
        #[cfg(not(unix))]
        Command::CollectCourtauctionGoKr => Box::pin(async {
            bail!("collect-courtauction-go-kr runs on the Linux host only (BoringSSL)")
        }),
        #[cfg(unix)]
        Command::CheckCourtauctionGoKrReach => Box::pin(courtauction_go_kr_collect::reach::run()),
        #[cfg(not(unix))]
        Command::CheckCourtauctionGoKrReach => Box::pin(async {
            bail!("check-courtauction-go-kr-reach runs on Linux only (BoringSSL)")
        }),
        Command::CollectDataGoKrFileData => Box::pin(data_go_kr_file_data_collect::run()),
        Command::CollectJusoElectronicMap => Box::pin(juso_electronic_map_collect::run()),
        Command::PlanSilverLoadObjects => Box::pin(silver_load_objects::run()),
        Command::ListLakehouseObjects => Box::pin(lakehouse_object_listing::run()),
        Command::ListRecoveryObjects => Box::pin(lakehouse_object_listing::run_recovery()),
        Command::MediaIndexDelta => Box::pin(media_index_delta::run()),
        Command::MergePmtilesArchives => Box::pin(async { merge_pmtiles_archives() }),
        Command::CollectIndustrialComplexAddressSource => {
            Box::pin(industrial_complex_address_source_collect::run())
        }
        Command::CollectIndustrialComplexNoticeAttachments => {
            Box::pin(industrial_complex_notice_collect::run())
        }
        Command::CollectIndustrialLandSaleNotices => {
            Box::pin(industrial_land_sale_notice_collect::run())
        }
        Command::DeleteR2Candidates => Box::pin(r2_delete_candidates::run()),
        Command::ExportBuildingRegisterFloorSilverHandoff => {
            Box::pin(building_register_floor_silver_export::run())
        }
        Command::StageBuildingRegisterFloorInputs => {
            Box::pin(building_register_floor_silver_export::stage_inputs())
        }
        Command::ExportBuildingRegisterUnitAreaSilverHandoff => {
            Box::pin(building_register_unit_area_silver_export::run())
        }
        Command::ExportBuildingRegisterTitleSilverHandoff => {
            Box::pin(building_register_title_silver_export::run())
        }
        Command::ExportBuildingRegisterUnitSilverHandoff => {
            Box::pin(building_register_unit_silver_export::run())
        }
        Command::ExportIndustrialComplexBoundarySilverHandoff => {
            Box::pin(async { industrial_complex_boundary_silver_export::run() })
        }
        Command::ExportIndustrialComplexBronzeRawJsonl => {
            Box::pin(async { industrial_complex_bronze_raw_jsonl_export::run() })
        }
        Command::ExportIndustrialComplexGoldProfiles => {
            Box::pin(industrial_complex_gold_profile_export::run())
        }
        Command::ExportIndustrialComplexSilverHandoff => {
            Box::pin(industrial_complex_silver_export::run())
        }
        Command::ExportBuildingByPnuServing => Box::pin(building_by_pnu_serving_export::run()),
        Command::SectionPacks(command) => Box::pin(command.run()),
        Command::ExportParcelByPnuServing => Box::pin(parcel_by_pnu_serving_export::run()),
        Command::ShowParcelByPnuServingState => Box::pin(by_pnu_serving_state::run_parcel()),
        Command::ShowBuildingByPnuServingState => Box::pin(by_pnu_serving_state::run_building()),
        Command::VerifyParcelByPnuServingRebase => Box::pin(by_pnu_serving_rebase::run_parcel()),
        Command::ExportVWorldCadastralShapefileSilverHandoff => {
            Box::pin(foundation_publisher_silver::vworld_cadastral_shapefile_silver_export::run())
        }
        Command::ExportVWorldCadastralSilverHandoffShard => {
            Box::pin(vworld_cadastral_silver_shard_export::run())
        }
        Command::ExportBuildingRegisterExclusiveUnitSilverHandoff => Box::pin(
            foundation_publisher_silver::building_register_exclusive_unit_silver_export::run(),
        ),
        Command::ExportBuildingPermitBasisOutlineSilverHandoff => Box::pin(
            foundation_publisher_silver::building_permit_basis_outline_silver_export::run(),
        ),
        Command::ExportHousingPermitBasisOutlineSilverHandoff => Box::pin(
            foundation_publisher_silver::housing_permit_basis_outline_silver_export::run(),
        ),
        Command::ExportBuildingRegisterMasterSilverHandoff => {
            Box::pin(foundation_publisher_silver::building_register_master_silver_export::run())
        }
        Command::ExportBuildingPermitDemolitionLossSilverHandoff => Box::pin(
            foundation_publisher_silver::building_permit_demolition_loss_silver_export::run(),
        ),
        Command::ExportBuildingEnergyMonthlyElectricitySilverHandoff => Box::pin(
            foundation_publisher_silver::building_energy_monthly_silver_export::run_electricity(),
        ),
        Command::ExportBuildingEnergyMonthlyGasSilverHandoff => {
            Box::pin(foundation_publisher_silver::building_energy_monthly_silver_export::run_gas())
        }
        Command::ExportBuildingRegisterSubParcelSilverHandoff => {
            Box::pin(foundation_publisher_silver::building_register_sub_parcel_silver_export::run())
        }
        Command::ExportBuildingPermitParkingSilverHandoff => {
            Box::pin(foundation_publisher_silver::building_permit_parking_silver_export::run())
        }
        Command::ExportBuildingPermitAnnexParkingSilverHandoff => Box::pin(
            foundation_publisher_silver::building_permit_annex_parking_silver_export::run(),
        ),
        Command::ExportBuildingPermitBuildingOutlineSilverHandoff => Box::pin(
            foundation_publisher_silver::building_permit_building_outline_silver_export::run(),
        ),
        Command::ExportBuildingPermitMajorRepairSilverHandoff => {
            Box::pin(foundation_publisher_silver::building_permit_major_repair_silver_export::run())
        }
        Command::ExportBuildingPermitStructureLedgerSilverHandoff => Box::pin(
            foundation_publisher_silver::building_permit_structure_ledger_silver_export::run(),
        ),
        Command::ExportBuildingPermitFloorOverviewSilverHandoff => Box::pin(
            foundation_publisher_silver::building_permit_floor_overview_silver_export::run(),
        ),
        Command::ExportBuildingPermitTemporaryBuildingSilverHandoff => Box::pin(
            foundation_publisher_silver::building_permit_temporary_building_silver_export::run(),
        ),
        Command::ExportHubFamilySilverHandoff(lane) => {
            Box::pin(foundation_publisher_silver::hub_family_silver_export::run(lane))
        }
        Command::ExportBuildingPermitSiteLocationSilverHandoff => Box::pin(
            foundation_publisher_silver::building_permit_site_location_silver_export::run(),
        ),
        Command::ExportBuildingMaintenanceRegularInspectionSilverHandoff => {
            Box::pin(foundation_publisher_silver::building_maintenance_regular_inspection_history_silver_export::run())
        }
        Command::ExportBuildingRegisterApartmentPriceSilverHandoff => Box::pin(
            foundation_publisher_silver::building_register_apartment_price_silver_export::run(),
        ),
        Command::ExportLandUsePlanSilverHandoff => Box::pin(land_use_silver_export::run_plan()),
        Command::ExportLandUseZoneCodeSilverHandoff => {
            Box::pin(land_use_silver_export::run_zone_code())
        }
        Command::ExportLandUseZoneAreaSilverHandoff => {
            Box::pin(foundation_publisher_silver::land_use_zone_area_silver_export::run())
        }
        Command::ExportJusoElectronicMapBaseSilverHandoff => Box::pin(
            foundation_publisher_silver::juso_electronic_map_base_silver_export::run(),
        ),
        Command::ExportLandRightRegistrationSilverHandoff => {
            Box::pin(land_use_silver_export::run_land_right_registration())
        }
        Command::ExportLandOwnershipSilverHandoff => {
            Box::pin(land_use_silver_export::run_land_ownership())
        }
        Command::ExportRealEstateBrokerOfficeSilverHandoff => {
            Box::pin(land_use_silver_export::run_real_estate_broker_office())
        }
        Command::ExportRealEstateBrokerMemberSilverHandoff => {
            Box::pin(land_use_silver_export::run_real_estate_broker_member())
        }
        Command::ExportLandTransferHistorySilverHandoff => {
            Box::pin(land_use_silver_export::run_land_transfer_history())
        }
        Command::ExportLandForestSilverHandoff => {
            Box::pin(land_use_silver_export::run_land_forest())
        }
        Command::ExportLandCharacteristicSilverHandoff => {
            Box::pin(land_use_silver_export::run_land_characteristic())
        }
        Command::ExportLandIndividualPriceSilverHandoff => {
            Box::pin(land_use_silver_export::run_price())
        }
        Command::EvaluateLakehouseQualityRules => {
            Box::pin(async { lakehouse_quality_rules_evaluate::run() })
        }
        Command::ImportProviderAcquisitionLanding => Box::pin(provider_acquisition_import::run()),
        Command::LoadIndustrialComplexCanonical => {
            Box::pin(industrial_complex_canonical_load::run())
        }
        Command::IngestBuildingHubBulkCollection => {
            Box::pin(building_hub_bulk_ingest::run_collection())
        }
        Command::IngestBuildingHubBulkFile => Box::pin(building_hub_bulk_ingest::run()),
        Command::PlanBuildingHubBulkCollection => {
            Box::pin(building_hub_bulk_collection_plan::run())
        }
        Command::PlanProviderAcquisitionJobs => Box::pin(provider_acquisition_plan::run()),
        Command::PlanVWorldDatasetCollection => Box::pin(vworld_dataset_collection_plan::run()),
        Command::StopBuildingRegisterFloorCycle => {
            Box::pin(async { remote_lakehouse_job::stop_floor_cycle() })
        }
        Command::StopGoldPanelRebuild => {
            Box::pin(async { remote_lakehouse_job::stop_gold_panel_rebuild() })
        }
        Command::StopLakehouseMaintenance => {
            Box::pin(async { remote_lakehouse_job::stop_lakehouse_maintenance() })
        }
        Command::RunBuildingRegisterFloorCycle => Box::pin(remote_lakehouse_job::run_floor_cycle()),
        Command::RunSilverRefresh => Box::pin(remote_lakehouse_job::run_silver_refresh()),
        Command::StopSilverRefresh => {
            Box::pin(async { remote_lakehouse_job::stop_silver_refresh() })
        }
        Command::StopParcelTileBake => {
            Box::pin(async { remote_lakehouse_job::stop_parcel_tile_bake() })
        }
        Command::StopUnitPriceVersions => {
            Box::pin(async { remote_lakehouse_job::stop_unit_price_versions() })
        }
        Command::PublishAdministrativeBoundaryPostgis => {
            Box::pin(administrative_boundary_postgis_publish::run())
        }
        Command::PublishAdministrativeBoundaryStaticRelease => {
            Box::pin(administrative_boundary_static_release_publish::run())
        }
        Command::PublishIndustrialComplexBoundaryPostgis => {
            Box::pin(industrial_complex_boundary_postgis_publish::run())
        }
        Command::PublishIndustrialComplexBoundaryStaticRelease => {
            Box::pin(industrial_complex_boundary_static_release_publish::run())
        }
        Command::ProveIndustrialComplexBoundaryStaticReleaseMutationGuards => Box::pin(
            industrial_complex_boundary_static_release_publish::run_local_mutation_guard_proof(),
        ),
        Command::PublishParcelBoundaryPostgis => Box::pin(parcel_boundary_postgis_publish::run()),
        Command::ReaddressStaticRelease => Box::pin(static_release_readdress::run()),
        Command::ExportMapEditHandoff => Box::pin(map_edit_handoff_export::run()),
        Command::BakeLakehouseTiles => Box::pin(lakehouse_tile_bake::run()),
        Command::PublishParcelBoundaryStaticRelease => {
            Box::pin(parcel_boundary_static_release_publish::run())
        }
        Command::LoadUnitOfficialPriceProjection => {
            Box::pin(unit_official_price_projection_load::run())
        }
        Command::LoadRealEstateBrokerLookup => Box::pin(real_estate_broker_lookup_load::run()),
        Command::ImportAuditEvents => Box::pin(audit_import::run()),
        Command::PrepareAuditDigest => Box::pin(audit_digest::prepare()),
        Command::RecordAuditDigest => Box::pin(audit_digest::record()),
        Command::LoadLineageReviewItems => Box::pin(lineage_review_items_load::run()),
        Command::MeasureBronzeObjectMembers => Box::pin(bronze_object_members::run()),
        Command::ClearStagingNamespace => Box::pin(staging_namespace::clear()),
        Command::ExportLineageStewardFold => Box::pin(lineage_steward_fold::export()),
        Command::AppendLineageStewardFold => Box::pin(lineage_steward_fold::append()),
        Command::DeriveParcelLineage => Box::pin(parcel_lineage_derive::run()),
        Command::LoadIndustrialComplexNoticeSilver => {
            Box::pin(industrial_complex_notice_silver_load::run())
        }
        Command::LoadIndustrialLandSaleNoticeSilver => {
            Box::pin(industrial_land_sale_notice_silver_load::run())
        }
        Command::PlanIndustrialComplexSilverInputs => {
            Box::pin(industrial_complex_silver_load::plan())
        }
        Command::LoadIndustrialComplexSilver => Box::pin(industrial_complex_silver_load::load()),
        Command::CheckBuildingRegisterFloorHistory => {
            Box::pin(building_register_floor_history_check::run())
        }
        Command::LoadBuildingRegisterFloorSilver => {
            Box::pin(building_register_floor_silver_load::run())
        }
        Command::ExportParcelBoundaryHandoff => Box::pin(parcel_boundary_handoff_export::run()),
        Command::BuildParcelBoundaryServedVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::BOUNDARY_SERVED_BUILD))
        }
        Command::BuildParcelNearbyVersions => Box::pin(kind_versions_build::run(
            &kind_versions_build::NEARBY_BUILD,
        )),
        Command::BuildParcelRealTransactionVersions => Box::pin(kind_versions_build::run(
            &kind_versions_build::REAL_TRANSACTION_BUILD,
        )),
        Command::RunParcelMatchingGate => Box::pin(parcel_matching_gate::run()),
        Command::BuildParcelRegisterMastersVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::REGISTER_MASTERS_BUILD))
        }
        Command::BuildParcelDemolitionsVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::DEMOLITIONS_BUILD))
        }
        Command::BuildParcelEnergyVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::ENERGY_BUILD))
        }
        Command::BuildParcelSubParcelsVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::SUB_PARCELS_BUILD))
        }
        Command::BuildParcelBuildingPermitsVersions => Box::pin(kind_versions_build::run(
            &kind_versions_build::BUILDING_PERMITS_BUILD,
        )),
        Command::BuildLineageReviewQueueVersions => {
            Box::pin(lineage_review_queue_versions_build::run())
        }
        Command::BuildPlaceIdVersions => Box::pin(place_id_versions_build::run()),
        Command::BuildParcelPanelVersions => Box::pin(kind_versions_build::run(
            &kind_versions_build::PARCEL_PANEL_BUILD,
        )),
        Command::BuildParcelOwnershipVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::OWNERSHIP_BUILD))
        }
        Command::BuildComplexCatalogVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::COMPLEX_CATALOG_BUILD))
        }
        Command::BuildParcelFactoriesVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::FACTORIES_BUILD))
        }
        Command::BuildParcelPublicAuctionVersions => Box::pin(kind_versions_build::run(
            &kind_versions_build::PUBLIC_AUCTION_BUILD,
        )),
        Command::BuildUnitPriceVersions => Box::pin(kind_versions_build::run(
            &kind_versions_build::UNIT_PRICE_BUILD,
        )),
        Command::BuildUnitOfficialPriceVersions => {
            Box::pin(unit_official_price_versions_build::run())
        }
        Command::ExportUnitOfficialPriceTakeoverSides => {
            Box::pin(unit_official_price_versions_build::export_sides())
        }
        Command::BuildParcelCourtAuctionVersions => Box::pin(kind_versions_build::run(
            &kind_versions_build::COURT_AUCTION_BUILD,
        )),
        Command::ExportGoldVersionsChangeSet => Box::pin(gold_versions_change_set::run()),
        Command::ExportGoldTakeoverSides => Box::pin(gold_takeover_sides::export()),
        Command::ShowGoldTakeoverSwitch => Box::pin(gold_takeover_sides::switch()),
        Command::QueryTakeoverSides => Box::pin(async { gold_takeover_sides::query() }),
        Command::ExportLegalDongStewardDecisions => {
            Box::pin(lineage_steward_fold::export_legal_dong())
        }
        Command::RecordLineageStewardFolds => Box::pin(lineage_steward_fold::record()),
        Command::SealParcelPublicationEvidence => {
            Box::pin(parcel_publication_evidence_sealer::run())
        }
        Command::WriteParcelPublicationEvidence => {
            Box::pin(parcel_publication_evidence_writer::run())
        }
        Command::PromoteAdministrativeBoundaryRuntime => {
            Box::pin(administrative_boundary_runtime_promote::run())
        }
        Command::PromoteIndustrialComplexBoundaryRuntime => {
            Box::pin(industrial_complex_boundary_runtime_promote::run())
        }
        Command::PromoteParcelBoundaryRuntime => Box::pin(parcel_boundary_runtime_promote::run()),
        Command::CheckR2RuntimeTarget => {
            Box::pin(async { bronze_object_storage::live_write_target_preflight() })
        }
        Command::CollectR2BillingExport => Box::pin(r2_billing_export_collect::run()),
        Command::RunPublicDataBronzeCollectionLanes => {
            Box::pin(public_data_bronze_lane_orchestrator::run())
        }
        Command::WriteAdministrativeSpatialScopeRegistry => {
            Box::pin(async { administrative_spatial_scope_registry::write() })
        }
        Command::WriteOfficialAdministrativeBoundarySourceSnapshot => {
            Box::pin(async { official_administrative_boundary_source_snapshot::write() })
        }
        Command::WriteCanonicalReleaseProof => Box::pin(async { canonical_release_proof::run() }),
        Command::PublishIndustrialComplexGoldPointer => {
            Box::pin(industrial_complex_gold_pointer_publish::run())
        }
        Command::PublishBuildingByPnuServingManifest => Box::pin(
            by_pnu_serving_manifest_publish::run(by_pnu_gateway_contract::ByPnuLane::Building),
        ),
        Command::PublishParcelByPnuServingManifest => Box::pin(
            by_pnu_serving_manifest_publish::run(by_pnu_gateway_contract::ByPnuLane::Parcel),
        ),
        Command::PublishIndustrialComplexGoldPointers => {
            Box::pin(industrial_complex_gold_pointer_publish::run_from_export_summary())
        }
        Command::PublishLakehouseLineageEvent => Box::pin(publish_lakehouse_lineage_event::run()),
        Command::PublishOutboxOnce => Box::pin(run_publisher_once()),
        Command::R2BillingUsageMetrics => Box::pin(async { r2_billing_usage_metrics::run() }),
        Command::RebuildPostgisParcelBoundaryMirror => {
            Box::pin(async { postgis_parcel_boundary_mirror_rebuild::run() })
        }
        Command::RebuildPostgisParcelBoundaryMirrorNational => {
            Box::pin(postgis_parcel_boundary_mirror_national_rebuild::run())
        }
        Command::RebuildPostgisParcelBoundaryMirrorNationalFromContract => {
            Box::pin(postgis_parcel_boundary_mirror_national_rebuild::run_from_contract())
        }
        Command::IngestVWorldDatasetFiles => Box::pin(vworld_dataset_file_ingest::run()),
        Command::InventoryVWorldDatasetFiles => Box::pin(vworld_dataset_file_inventory::run()),
        Command::RegisterServingSourceLineage => Box::pin(serving_source_lineage_register::run()),
        Command::RunPublisher => Box::pin(run_publisher()),
        // main() runs it before any runtime starts and exits with its outcome.
        Command::InventoryLakehouse => Box::pin(lakehouse_inventory::run()),
        Command::LakehouseFileShapes => Box::pin(lakehouse_file_shapes::run()),
        Command::LakehousePartitions => Box::pin(lakehouse_partitions::run()),
        Command::LakehouseQuery => Box::pin(lakehouse_query::run()),
        Command::MigrateR2BronzeKeys => Box::pin(r2_bronze_key_migration::run()),
        Command::WriteR2BronzeKeyCleanupCandidates => {
            Box::pin(async { r2_bronze_key_cleanup_candidates::run() })
        }
        Command::WriteR2BronzeKeyMigrationPlan => {
            Box::pin(async { r2_bronze_key_migration_plan::run() })
        }
        Command::SeedLakehouseRegistry => Box::pin(lakehouse_registry_control::seed()),
        Command::SmokeR2 => Box::pin(run_r2_smoke()),
        Command::VerifyStaticReleaseToolchain => Box::pin(async {
            static_release_toolchain::verify(std::time::Duration::from_secs(30))
                .await
                .map(|_| ())
        }),
        Command::VerifyLakehouseEngineExtensions => {
            Box::pin(async { foundation_publisher_silver::duckdb_extensions::verify() })
        }
        Command::VerifyLakehouseRegistry => Box::pin(lakehouse_registry_control::verify()),
        Command::CheckLakehouseCatalogWrites => Box::pin(lakehouse_catalog_writes_check::run()),
        Command::ReconcileLakehouseCatalog => Box::pin(lakehouse_catalog_reconcile::run()),
        Command::VerifyR2Cleanup => Box::pin(async { r2_cleanup_verify::run() }),
        Command::RekeyBronzeEpoch => Box::pin(bronze_epoch::run()),
        Command::ExportBronzeLedgerRows => Box::pin(bronze_ledger_move::export()),
        Command::ImportBronzeLedgerRows => Box::pin(bronze_ledger_move::import()),
        Command::RunIndustrialLandSaleNoticeSilver => {
            Box::pin(industrial_land_sale_notice_silver_load::run_lane())
        }
        Command::RunIndustrialComplexNoticeSilver => {
            Box::pin(industrial_complex_notice_silver_load::run_lane())
        }
        Command::RunDataGoKrFileDataSilver => Box::pin(data_go_kr_file_data_silver_load::run_lane()),
        Command::RunRegisteredFactorySilver => Box::pin(registered_factory_silver_load::run_lane()),
        Command::RunLegalDongCodeSnapshotSilver => {
            Box::pin(legal_dong_code_snapshot_load::run_lane())
        }
        Command::RunParcelNumberChangeHistorySilver => {
            Box::pin(parcel_number_change_history_load::run_lane())
        }
        Command::RunParcelBoundariesSilver => Box::pin(parcel_boundaries_silver_load::run()),
        Command::RunLineageStewardship => Box::pin(lineage_stewardship_lane::run_lane()),
        Command::RunCourtAuctionSilver => Box::pin(courtauction_silver_load::run_lane()),
        Command::RunOnbidPublicAuctionSilver => Box::pin(onbid_silver_load::run_lane()),
        Command::ValidateTileDerivativeR2 => {
            Box::pin(async { tile_derivative_object_storage::validate_environment() })
        }
    };
    future.await
}

fn parse_command<I, S>(args: I) -> anyhow::Result<Command>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut args = args.into_iter();
    let _program = args.next();
    let command = args.next().map(|arg| arg.as_ref().to_owned());
    if let Some(extra) = args.next() {
        bail!(
            "unexpected argument '{}' for foundation-outbox-publisher",
            extra.as_ref()
        );
    }

    match command.as_deref() {
        None | Some("run") => Ok(Command::RunPublisher),
        Some("audit-r2-inventory") => Ok(Command::AuditR2Inventory),
        Some("delete-r2-candidates") => Ok(Command::DeleteR2Candidates),
        Some("ingest-building-hub-bulk-collection") => Ok(Command::IngestBuildingHubBulkCollection),
        Some("ingest-building-hub-bulk-file") => Ok(Command::IngestBuildingHubBulkFile),
        Some("plan-building-hub-bulk-collection") => Ok(Command::PlanBuildingHubBulkCollection),
        Some("plan-vworld-dataset-collection") => Ok(Command::PlanVWorldDatasetCollection),
        Some("evaluate-lakehouse-quality-rules") => Ok(Command::EvaluateLakehouseQualityRules),
        Some("stop-building-register-floor-cycle") => Ok(Command::StopBuildingRegisterFloorCycle),
        Some("stop-gold-panel-rebuild") => Ok(Command::StopGoldPanelRebuild),
        Some("stop-lakehouse-maintenance") => Ok(Command::StopLakehouseMaintenance),
        Some("run-building-register-floor-cycle") => Ok(Command::RunBuildingRegisterFloorCycle),
        Some("run-silver-refresh") => Ok(Command::RunSilverRefresh),
        Some("stop-silver-refresh") => Ok(Command::StopSilverRefresh),
        Some("stop-parcel-tile-bake") => Ok(Command::StopParcelTileBake),
        Some("stop-unit-price-versions") => Ok(Command::StopUnitPriceVersions),
        Some("publish-administrative-boundary-postgis") => {
            Ok(Command::PublishAdministrativeBoundaryPostgis)
        }
        Some("publish-administrative-boundary-static-release") => {
            Ok(Command::PublishAdministrativeBoundaryStaticRelease)
        }
        Some("publish-industrial-complex-boundary-postgis") => {
            Ok(Command::PublishIndustrialComplexBoundaryPostgis)
        }
        Some("publish-industrial-complex-boundary-static-release") => {
            Ok(Command::PublishIndustrialComplexBoundaryStaticRelease)
        }
        Some("prove-industrial-complex-boundary-static-release-mutation-guards") => {
            Ok(Command::ProveIndustrialComplexBoundaryStaticReleaseMutationGuards)
        }
        Some("readdress-static-release") => Ok(Command::ReaddressStaticRelease),
        Some("export-map-edit-handoff") => Ok(Command::ExportMapEditHandoff),
        Some("bake-lakehouse-tiles") => Ok(Command::BakeLakehouseTiles),
        Some("publish-parcel-boundary-postgis") => Ok(Command::PublishParcelBoundaryPostgis),
        Some("publish-parcel-boundary-static-release") => {
            Ok(Command::PublishParcelBoundaryStaticRelease)
        }
        Some("load-unit-official-price-projection") => Ok(Command::LoadUnitOfficialPriceProjection),
        Some("load-real-estate-broker-lookup") => Ok(Command::LoadRealEstateBrokerLookup),
        Some("import-audit-events") => Ok(Command::ImportAuditEvents),
        Some("prepare-audit-digest") => Ok(Command::PrepareAuditDigest),
        Some("record-audit-digest") => Ok(Command::RecordAuditDigest),
        Some("load-lineage-review-items") => Ok(Command::LoadLineageReviewItems),
        Some("measure-bronze-object-members") => Ok(Command::MeasureBronzeObjectMembers),
        Some("clear-staging-namespace") => Ok(Command::ClearStagingNamespace),
        Some("export-lineage-steward-fold") => Ok(Command::ExportLineageStewardFold),
        Some("append-lineage-steward-fold") => Ok(Command::AppendLineageStewardFold),
        Some("derive-parcel-lineage") => Ok(Command::DeriveParcelLineage),
        Some("load-industrial-complex-notice-silver") => {
            Ok(Command::LoadIndustrialComplexNoticeSilver)
        }
        Some("load-industrial-land-sale-notice-silver") => {
            Ok(Command::LoadIndustrialLandSaleNoticeSilver)
        }
        Some("plan-industrial-complex-silver-inputs") => {
            Ok(Command::PlanIndustrialComplexSilverInputs)
        }
        Some("load-industrial-complex-silver") => Ok(Command::LoadIndustrialComplexSilver),
        Some("check-building-register-floor-history") => {
            Ok(Command::CheckBuildingRegisterFloorHistory)
        }
        Some("load-building-register-floor-silver") => Ok(Command::LoadBuildingRegisterFloorSilver),
        Some("export-parcel-boundary-handoff") => Ok(Command::ExportParcelBoundaryHandoff),
        Some("build-parcel-boundary-served-versions") => {
            Ok(Command::BuildParcelBoundaryServedVersions)
        }
        Some("build-parcel-nearby-versions") => Ok(Command::BuildParcelNearbyVersions),
        Some("build-parcel-real-transaction-versions") => {
            Ok(Command::BuildParcelRealTransactionVersions)
        }
        Some("run-parcel-matching-gate") => Ok(Command::RunParcelMatchingGate),
        Some("build-parcel-register-masters-versions") => {
            Ok(Command::BuildParcelRegisterMastersVersions)
        }
        Some("build-parcel-demolitions-versions") => Ok(Command::BuildParcelDemolitionsVersions),
        Some("build-parcel-energy-versions") => Ok(Command::BuildParcelEnergyVersions),
        Some("build-parcel-sub-parcels-versions") => Ok(Command::BuildParcelSubParcelsVersions),
        Some("build-parcel-building-permits-versions") => {
            Ok(Command::BuildParcelBuildingPermitsVersions)
        }
        Some("build-lineage-review-queue-versions") => Ok(Command::BuildLineageReviewQueueVersions),
        Some("build-place-id-versions") => Ok(Command::BuildPlaceIdVersions),
        Some("build-parcel-panel-versions") => Ok(Command::BuildParcelPanelVersions),
        Some("build-parcel-ownership-versions") => Ok(Command::BuildParcelOwnershipVersions),
        Some("build-parcel-factories-versions") => Ok(Command::BuildParcelFactoriesVersions),
        Some("build-complex-catalog-versions") => Ok(Command::BuildComplexCatalogVersions),
        Some("build-parcel-public-auction-versions") => {
            Ok(Command::BuildParcelPublicAuctionVersions)
        }
        Some("build-unit-price-versions") => Ok(Command::BuildUnitPriceVersions),
        Some("build-unit-official-price-versions") => Ok(Command::BuildUnitOfficialPriceVersions),
        Some("export-unit-official-price-takeover-sides") => {
            Ok(Command::ExportUnitOfficialPriceTakeoverSides)
        }
        Some("build-parcel-court-auction-versions") => Ok(Command::BuildParcelCourtAuctionVersions),
        Some("export-gold-versions-change-set") => Ok(Command::ExportGoldVersionsChangeSet),
        Some("export-gold-takeover-sides") => Ok(Command::ExportGoldTakeoverSides),
        Some("show-gold-takeover-switch") => Ok(Command::ShowGoldTakeoverSwitch),
        Some("query-takeover-sides") => Ok(Command::QueryTakeoverSides),
        Some("export-legal-dong-steward-decisions") => Ok(Command::ExportLegalDongStewardDecisions),
        Some("record-lineage-steward-folds") => Ok(Command::RecordLineageStewardFolds),
        Some("seal-parcel-publication-evidence") => Ok(Command::SealParcelPublicationEvidence),
        Some("write-parcel-publication-evidence") => Ok(Command::WriteParcelPublicationEvidence),
        Some("promote-administrative-boundary-runtime") => {
            Ok(Command::PromoteAdministrativeBoundaryRuntime)
        }
        Some("promote-industrial-complex-boundary-runtime") => {
            Ok(Command::PromoteIndustrialComplexBoundaryRuntime)
        }
        Some("promote-parcel-boundary-runtime") => Ok(Command::PromoteParcelBoundaryRuntime),
        Some("check-r2-runtime-target") => Ok(Command::CheckR2RuntimeTarget),
        Some("collect-r2-billing-export") => Ok(Command::CollectR2BillingExport),
        Some("run-public-data-bronze-collection-lanes") => {
            Ok(Command::RunPublicDataBronzeCollectionLanes)
        }
        Some("write-administrative-spatial-scope-registry") => {
            Ok(Command::WriteAdministrativeSpatialScopeRegistry)
        }
        Some("write-official-administrative-boundary-source-snapshot") => {
            Ok(Command::WriteOfficialAdministrativeBoundarySourceSnapshot)
        }
        Some("write-canonical-release-proof") => Ok(Command::WriteCanonicalReleaseProof),
        Some("plan-provider-acquisition-jobs") => Ok(Command::PlanProviderAcquisitionJobs),
        Some("inventory-vworld-dataset-files") => Ok(Command::InventoryVWorldDatasetFiles),
        Some("ingest-vworld-dataset-files") => Ok(Command::IngestVWorldDatasetFiles),
        Some("build-industrial-complex-address-resolution") => {
            Ok(Command::BuildIndustrialComplexAddressResolution)
        }
        Some("collect-code-go-kr-legal-dong") => Ok(Command::CollectCodeGoKrLegalDong),
        Some("collect-data-go-kr-onbid") => Ok(Command::CollectDataGoKrOnbid),
        Some("collect-data-go-kr-rtms") => Ok(Command::CollectDataGoKrRtms),
        Some("compare-real-transaction-sources") => Ok(Command::CompareRealTransactionSources),
        Some("collect-vworld-parcel-edition") => Ok(Command::CollectVWorldParcelEdition),
        Some("collect-vworld-dataset-sweep") => Ok(Command::CollectVWorldDatasetSweep),
        Some("collect-vworld-dataset-files") => Ok(Command::CollectVWorldDatasetFiles),
        Some("collect-vworld-raon-archives") => Ok(Command::CollectVWorldRaonArchives),
        Some("collect-vworld-parcel-number-change") => Ok(Command::CollectVWorldParcelNumberChange),
        Some("collect-building-hub-bulk") => Ok(Command::CollectBuildingHubBulk),
        Some("collect-building-hub-files") => Ok(Command::CollectBuildingHubFiles),
        Some("load-data-go-kr-onbid-silver") => Ok(Command::LoadDataGoKrOnbidSilver),
        Some("load-data-go-kr-file-data-silver") => Ok(Command::LoadDataGoKrFileDataSilver),
        Some("load-registered-factory-silver") => Ok(Command::LoadRegisteredFactorySilver),
        Some("load-legal-dong-code-snapshot") => Ok(Command::LoadLegalDongCodeSnapshot),
        Some("probe-parcel-registry") => Ok(Command::ProbeParcelRegistry),
        Some("load-parcel-registry") => Ok(Command::LoadParcelRegistry),
        Some("load-parcel-number-change-history") => Ok(Command::LoadParcelNumberChangeHistory),
        Some("export-legal-dong-pairing-inputs") => Ok(Command::ExportLegalDongPairingInputs),
        Some("append-legal-dong-code-changes") => Ok(Command::AppendLegalDongCodeChanges),
        Some("intelligence-documents") => Ok(Command::IntelligenceDocuments),
        Some("collect-rt-molit-real-transaction") => Ok(Command::CollectRtMolitRealTransaction),
        Some("load-rt-molit-real-transaction-silver") => {
            Ok(Command::LoadRtMolitRealTransactionSilver)
        }
        Some("collect-courtauction-go-kr") => Ok(Command::CollectCourtauctionGoKr),
        Some("check-courtauction-go-kr-reach") => Ok(Command::CheckCourtauctionGoKrReach),
        Some("load-courtauction-go-kr-silver") => Ok(Command::LoadCourtauctionGoKrSilver),
        Some("collect-data-go-kr-file-data") => Ok(Command::CollectDataGoKrFileData),
        Some("collect-juso-electronic-map") => Ok(Command::CollectJusoElectronicMap),
        Some("plan-silver-load-objects") => Ok(Command::PlanSilverLoadObjects),
        Some("list-lakehouse-objects") => Ok(Command::ListLakehouseObjects),
        Some("list-recovery-objects") => Ok(Command::ListRecoveryObjects),
        Some("media-index-delta") => Ok(Command::MediaIndexDelta),
        Some("merge-pmtiles-archives") => Ok(Command::MergePmtilesArchives),
        Some("collect-industrial-complex-address-source") => {
            Ok(Command::CollectIndustrialComplexAddressSource)
        }
        Some("collect-industrial-complex-notice-attachments") => {
            Ok(Command::CollectIndustrialComplexNoticeAttachments)
        }
        Some("collect-industrial-land-sale-notices") => {
            Ok(Command::CollectIndustrialLandSaleNotices)
        }
        Some("export-industrial-complex-boundary-silver-handoff") => {
            Ok(Command::ExportIndustrialComplexBoundarySilverHandoff)
        }
        Some("export-industrial-complex-bronze-raw-jsonl") => {
            Ok(Command::ExportIndustrialComplexBronzeRawJsonl)
        }
        Some("export-industrial-complex-gold-profiles") => {
            Ok(Command::ExportIndustrialComplexGoldProfiles)
        }
        Some("export-industrial-complex-silver-handoff") => {
            Ok(Command::ExportIndustrialComplexSilverHandoff)
        }
        Some("export-building-register-floor-silver-handoff") => {
            Ok(Command::ExportBuildingRegisterFloorSilverHandoff)
        }
        Some("stage-building-register-floor-inputs") => {
            Ok(Command::StageBuildingRegisterFloorInputs)
        }
        Some("export-building-register-unit-area-silver-handoff") => {
            Ok(Command::ExportBuildingRegisterUnitAreaSilverHandoff)
        }
        Some("export-building-register-title-silver-handoff") => {
            Ok(Command::ExportBuildingRegisterTitleSilverHandoff)
        }
        Some("export-building-register-unit-silver-handoff") => {
            Ok(Command::ExportBuildingRegisterUnitSilverHandoff)
        }
        Some("export-building-by-pnu-serving") => Ok(Command::ExportBuildingByPnuServing),
        Some("publish-building-by-pnu-serving-manifest") => {
            Ok(Command::PublishBuildingByPnuServingManifest)
        }
        Some("export-parcel-by-pnu-serving") => Ok(Command::ExportParcelByPnuServing),
        Some("show-parcel-by-pnu-serving-state") => Ok(Command::ShowParcelByPnuServingState),
        Some("show-building-by-pnu-serving-state") => Ok(Command::ShowBuildingByPnuServingState),
        Some("verify-parcel-by-pnu-serving-rebase") => Ok(Command::VerifyParcelByPnuServingRebase),
        Some("export-vworld-cadastral-shapefile-silver-handoff") => {
            Ok(Command::ExportVWorldCadastralShapefileSilverHandoff)
        }
        Some("export-land-use-plan-silver-handoff") => Ok(Command::ExportLandUsePlanSilverHandoff),
        Some("export-building-register-exclusive-unit-silver-handoff") => {
            Ok(Command::ExportBuildingRegisterExclusiveUnitSilverHandoff)
        }
        Some("export-building-permit-basis-outline-silver-handoff") => {
            Ok(Command::ExportBuildingPermitBasisOutlineSilverHandoff)
        }
        Some("export-housing-permit-basis-outline-silver-handoff") => {
            Ok(Command::ExportHousingPermitBasisOutlineSilverHandoff)
        }
        Some("export-building-register-master-silver-handoff") => {
            Ok(Command::ExportBuildingRegisterMasterSilverHandoff)
        }
        Some("export-building-permit-demolition-loss-silver-handoff") => {
            Ok(Command::ExportBuildingPermitDemolitionLossSilverHandoff)
        }
        Some("export-building-energy-monthly-electricity-silver-handoff") => {
            Ok(Command::ExportBuildingEnergyMonthlyElectricitySilverHandoff)
        }
        Some("export-building-energy-monthly-gas-silver-handoff") => {
            Ok(Command::ExportBuildingEnergyMonthlyGasSilverHandoff)
        }
        Some("export-building-register-sub-parcel-silver-handoff") => {
            Ok(Command::ExportBuildingRegisterSubParcelSilverHandoff)
        }
        Some("export-building-permit-parking-silver-handoff") => {
            Ok(Command::ExportBuildingPermitParkingSilverHandoff)
        }
        Some("export-building-permit-annex-parking-silver-handoff") => {
            Ok(Command::ExportBuildingPermitAnnexParkingSilverHandoff)
        }
        Some("export-building-permit-building-outline-silver-handoff") => {
            Ok(Command::ExportBuildingPermitBuildingOutlineSilverHandoff)
        }
        Some("export-building-permit-major-repair-silver-handoff") => {
            Ok(Command::ExportBuildingPermitMajorRepairSilverHandoff)
        }
        Some("export-building-permit-structure-ledger-silver-handoff") => {
            Ok(Command::ExportBuildingPermitStructureLedgerSilverHandoff)
        }
        Some("export-building-permit-floor-overview-silver-handoff") => {
            Ok(Command::ExportBuildingPermitFloorOverviewSilverHandoff)
        }
        Some("export-building-permit-temporary-building-silver-handoff") => {
            Ok(Command::ExportBuildingPermitTemporaryBuildingSilverHandoff)
        }
        Some("export-building-permit-site-location-silver-handoff") => {
            Ok(Command::ExportBuildingPermitSiteLocationSilverHandoff)
        }
        Some("export-building-maintenance-regular-inspection-history-silver-handoff") => {
            Ok(Command::ExportBuildingMaintenanceRegularInspectionSilverHandoff)
        }
        Some("export-building-register-apartment-price-silver-handoff") => {
            Ok(Command::ExportBuildingRegisterApartmentPriceSilverHandoff)
        }
        Some("export-land-use-zone-code-silver-handoff") => {
            Ok(Command::ExportLandUseZoneCodeSilverHandoff)
        }
        Some("export-land-use-zone-area-silver-handoff") => {
            Ok(Command::ExportLandUseZoneAreaSilverHandoff)
        }
        Some("export-juso-electronic-map-base-silver-handoff") => {
            Ok(Command::ExportJusoElectronicMapBaseSilverHandoff)
        }
        Some("export-land-right-registration-silver-handoff") => {
            Ok(Command::ExportLandRightRegistrationSilverHandoff)
        }
        Some("export-land-ownership-silver-handoff") => {
            Ok(Command::ExportLandOwnershipSilverHandoff)
        }
        Some("export-real-estate-broker-office-silver-handoff") => {
            Ok(Command::ExportRealEstateBrokerOfficeSilverHandoff)
        }
        Some("export-real-estate-broker-member-silver-handoff") => {
            Ok(Command::ExportRealEstateBrokerMemberSilverHandoff)
        }
        Some("export-land-transfer-history-silver-handoff") => {
            Ok(Command::ExportLandTransferHistorySilverHandoff)
        }
        Some("export-land-forest-silver-handoff") => Ok(Command::ExportLandForestSilverHandoff),
        Some("export-land-characteristic-silver-handoff") => {
            Ok(Command::ExportLandCharacteristicSilverHandoff)
        }
        Some("export-land-individual-price-silver-handoff") => {
            Ok(Command::ExportLandIndividualPriceSilverHandoff)
        }
        Some("export-vworld-cadastral-silver-handoff-shard") => {
            Ok(Command::ExportVWorldCadastralSilverHandoffShard)
        }
        Some("import-provider-acquisition-landing") => {
            Ok(Command::ImportProviderAcquisitionLanding)
        }
        Some("load-industrial-complex-canonical") => Ok(Command::LoadIndustrialComplexCanonical),
        Some("publish-industrial-complex-gold-pointer") => {
            Ok(Command::PublishIndustrialComplexGoldPointer)
        }
        Some("publish-parcel-by-pnu-serving-manifest") => {
            Ok(Command::PublishParcelByPnuServingManifest)
        }
        Some("publish-industrial-complex-gold-pointers") => {
            Ok(Command::PublishIndustrialComplexGoldPointers)
        }
        Some("publish-lakehouse-lineage-event") => Ok(Command::PublishLakehouseLineageEvent),
        Some("publish-outbox-once") => Ok(Command::PublishOutboxOnce),
        Some("r2-billing-usage-metrics") => Ok(Command::R2BillingUsageMetrics),
        Some("rebuild-postgis-parcel-boundary-mirror") => {
            Ok(Command::RebuildPostgisParcelBoundaryMirror)
        }
        Some("rebuild-postgis-parcel-boundary-mirror-national") => {
            Ok(Command::RebuildPostgisParcelBoundaryMirrorNational)
        }
        Some("rebuild-postgis-parcel-boundary-mirror-national-from-contract") => {
            Ok(Command::RebuildPostgisParcelBoundaryMirrorNationalFromContract)
        }
        Some("register-serving-source-lineage") => Ok(Command::RegisterServingSourceLineage),
        Some("inventory-lakehouse") => Ok(Command::InventoryLakehouse),
        Some("lakehouse-file-shapes") => Ok(Command::LakehouseFileShapes),
        Some("lakehouse-partitions") => Ok(Command::LakehousePartitions),
        Some("lakehouse-query") => Ok(Command::LakehouseQuery),
        Some("migrate-r2-bronze-keys") => Ok(Command::MigrateR2BronzeKeys),
        Some("write-r2-bronze-key-cleanup-candidates") => {
            Ok(Command::WriteR2BronzeKeyCleanupCandidates)
        }
        Some("write-r2-bronze-key-migration-plan") => Ok(Command::WriteR2BronzeKeyMigrationPlan),
        Some("seed-lakehouse-registry") => Ok(Command::SeedLakehouseRegistry),
        Some("smoke-r2") => Ok(Command::SmokeR2),
        Some("verify-static-release-toolchain") => Ok(Command::VerifyStaticReleaseToolchain),
        Some("verify-lakehouse-engine-extensions") => Ok(Command::VerifyLakehouseEngineExtensions),
        Some("verify-lakehouse-registry") => Ok(Command::VerifyLakehouseRegistry),
        Some("check-lakehouse-catalog-writes") => Ok(Command::CheckLakehouseCatalogWrites),
        Some("reconcile-lakehouse-catalog") => Ok(Command::ReconcileLakehouseCatalog),
        Some("verify-r2-cleanup") => Ok(Command::VerifyR2Cleanup),
        Some("rekey-bronze-epoch") => Ok(Command::RekeyBronzeEpoch),
        Some("export-bronze-ledger-rows") => Ok(Command::ExportBronzeLedgerRows),
        Some("import-bronze-ledger-rows") => Ok(Command::ImportBronzeLedgerRows),
        Some("run-industrial-land-sale-notice-silver") => {
            Ok(Command::RunIndustrialLandSaleNoticeSilver)
        }
        Some("run-data-go-kr-file-data-silver") => Ok(Command::RunDataGoKrFileDataSilver),
        Some("run-registered-factory-silver") => Ok(Command::RunRegisteredFactorySilver),
        Some("run-legal-dong-code-snapshot-silver") => Ok(Command::RunLegalDongCodeSnapshotSilver),
        Some("run-parcel-number-change-history-silver") => {
            Ok(Command::RunParcelNumberChangeHistorySilver)
        }
        Some("run-parcel-boundaries-silver") => Ok(Command::RunParcelBoundariesSilver),
        Some("run-lineage-stewardship") => Ok(Command::RunLineageStewardship),
        Some("run-court-auction-silver") => Ok(Command::RunCourtAuctionSilver),
        Some("run-onbid-public-auction-silver") => Ok(Command::RunOnbidPublicAuctionSilver),
        Some("run-industrial-complex-notice-silver") => {
            Ok(Command::RunIndustrialComplexNoticeSilver)
        }
        Some("validate-tile-derivative-r2") => Ok(Command::ValidateTileDerivativeR2),
        Some(other) => {
            match foundation_publisher_silver::hub_family_silver_export::lane_id_of_export(other) {
                Some(lane) => Ok(Command::ExportHubFamilySilverHandoff(lane)),
                None => building_by_pnu_serving_export::section_packs::PackCommand::parse(other)
                    .map(Command::SectionPacks)
                    .with_context(|| format!("unknown outbox-publisher command '{other}'")),
            }
        }
    }
}

fn r2_smoke_object_key() -> anyhow::Result<String> {
    let key = env::var("FOUNDATION_PLATFORM_R2_SMOKE_OBJECT_KEY")
        .unwrap_or_else(|_| DEFAULT_R2_SMOKE_OBJECT_KEY.to_owned());
    validate_r2_smoke_object_key(&key)?;
    Ok(key)
}

#[cfg(test)]
mod main_command_tests;

#[cfg(test)]
#[path = "main_runtime_tests.rs"]
mod tests;
