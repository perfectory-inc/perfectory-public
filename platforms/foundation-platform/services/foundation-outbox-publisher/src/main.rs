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
use clap::{Parser as _, Subcommand};
use command_line::{Cli, HubFamilyExport, Invocation, Table};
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

mod administrative_boundary_load;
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
mod command_line;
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
mod industrial_complex_boundary_load;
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
mod served_basin_rows;
mod silver_load_lane;
mod silver_load_objects;
#[cfg(test)]
mod test_table_pass;
mod vworld_dataset_sweep_collect;
mod vworld_parcel_edition_collect;
mod vworld_parcel_number_change_collect;
mod vworld_raon_archives_collect;
use foundation_publisher_core::industrial_complex_gold_profile_store;
mod lakehouse_catalog_reconcile;
mod lakehouse_catalog_writes_check;
mod lakehouse_file_shapes;
mod lakehouse_inventory;
mod lakehouse_partitions;
mod lakehouse_quality_rules_evaluate;
mod lakehouse_query;
mod lakehouse_reader;
mod lakehouse_rebuild_publish;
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
mod handoff_object_support;
mod juso_electronic_map_base;
mod juso_electronic_map_collect;
use foundation_publisher_tiles::lakehouse_tile_bake;
mod building_register_floor_history_check;
mod building_register_floor_silver_load;
mod by_pnu_bake_lane;
mod gold_documents_check;
mod gold_takeover_sides;
mod gold_versions_change_set;
mod gold_versions_commit;
mod gold_versions_lane;
mod gold_versions_support;
mod industrial_complex_notice_silver_load;
mod industrial_complex_silver_load;
mod industrial_land_sale_notice_silver_load;
mod kind_versions_build;
mod lineage_review_items_load;
mod lineage_review_queue_versions_build;
mod lineage_steward_fold;
mod map_edit_fold_lane;
mod map_edit_handoff_export;
mod official_administrative_boundary_source_snapshot;
mod parcel_boundary_handoff_export;
mod parcel_lineage_derive;
mod polygon_handoff_export;
use foundation_publisher_collection::page_collector;
mod parcel_boundary_postgis_publish;
mod parcel_boundary_runtime_promote;
mod parcel_boundary_static_release_publish;
use foundation_publisher_by_pnu::parcel_by_pnu_serving_export;
mod parcel_projection_digest;
mod parcel_publication_contract;
mod place_id_versions_build;
mod place_link_versions_build;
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
mod r2_cleanup_verify;
use foundation_publisher_core::r2_command_support;
mod r2_delete_candidates;
mod r2_inventory_audit;
use foundation_publisher_collection::rt_molit_real_transaction_collect;
use foundation_publisher_core::r2_layout;
use foundation_publisher_core::runtime_environment;
use foundation_publisher_silver::remote_lakehouse_job;
mod served_handoff;
mod serving_source_lineage_register;
mod shapefile_polygon_reader;
mod staging_namespace;
mod table_move;
mod tile_assets;
mod zoning_handoff_export;
use foundation_publisher_tiles::static_release_readdress;
use foundation_publisher_tiles::static_release_toolchain;
use foundation_publisher_tiles::tile_derivative_object_storage;
mod audit_digest;
mod audit_import;
mod audit_import_file;
mod intelligence_documents_load;
mod legal_dong_code_snapshot_load;
mod legal_dong_pairing_load;
mod lineage_stewardship_lane;
mod parcel_boundaries_silver_load;
mod parcel_number_change_history_load;
mod parcel_registry_load;
mod real_estate_broker_lookup_load;
mod rt_molit_silver_load;
mod unit_official_price_projection_load;
mod unit_official_price_versions_build;
use foundation_publisher_collection::vworld_cadastral_silver_shard_export;
use foundation_publisher_collection::vworld_dataset_collection_plan;
use foundation_publisher_collection::vworld_dataset_file_ingest;
use foundation_publisher_collection::vworld_dataset_file_inventory;
use foundation_publisher_tiles::vector_tile_runtime_promote;

const TOKIO_WORKER_STACK_BYTES: usize = 16 * 1024 * 1024;
/// `1` makes the command end with its `foundation-run-usage` line (`run_usage_line`). Opt-in: a command that
/// succeeds otherwise writes nothing to stderr, and callers may hold it to that. The lane runners set it on
/// both sides (scripts/ops/collector-state-publish.sh, orchestration/dagster/aws/collect_lane.py).
const RUN_USAGE_ENV: &str = "FOUNDATION_PLATFORM_RUN_USAGE";

type CommandFuture = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send>>;

/// What a run does: one command, its name the word on the command line (clap derive, root ADR-0410 R1).
///
/// Each name is written here once; `scripts/catalog/pipeline_graph.py` reads them for the pipeline
/// graph's steps. A section pack command and a HUB family lane's export are named by their contracts
/// (`command_line::Table`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Subcommand)]
enum Command {
    #[command(name = "audit-r2-inventory")]
    AuditR2Inventory,
    #[command(name = "build-industrial-complex-address-resolution")]
    BuildIndustrialComplexAddressResolution,
    #[command(name = "collect-code-go-kr-legal-dong")]
    CollectCodeGoKrLegalDong,
    #[command(name = "collect-data-go-kr-onbid")]
    CollectDataGoKrOnbid,
    #[command(name = "collect-data-go-kr-rtms")]
    CollectDataGoKrRtms,
    #[command(name = "collect-vworld-parcel-edition")]
    CollectVWorldParcelEdition,
    #[command(name = "collect-vworld-dataset-sweep")]
    CollectVWorldDatasetSweep,
    #[command(name = "collect-vworld-dataset-files")]
    CollectVWorldDatasetFiles,
    #[command(name = "collect-vworld-raon-archives")]
    CollectVWorldRaonArchives,
    #[command(name = "collect-vworld-parcel-number-change")]
    CollectVWorldParcelNumberChange,
    #[command(name = "collect-building-hub-bulk")]
    CollectBuildingHubBulk,
    #[command(name = "collect-building-hub-files")]
    CollectBuildingHubFiles,
    #[command(name = "load-data-go-kr-onbid-silver")]
    LoadDataGoKrOnbidSilver,
    #[command(name = "load-data-go-kr-file-data-silver")]
    LoadDataGoKrFileDataSilver,
    #[command(name = "load-legal-dong-code-snapshot")]
    LoadLegalDongCodeSnapshot,
    #[command(name = "probe-parcel-registry")]
    ProbeParcelRegistry,
    #[command(name = "load-parcel-registry")]
    LoadParcelRegistry,
    #[command(name = "load-parcel-number-change-history")]
    LoadParcelNumberChangeHistory,
    #[command(name = "export-legal-dong-pairing-inputs")]
    ExportLegalDongPairingInputs,
    #[command(name = "append-legal-dong-code-changes")]
    AppendLegalDongCodeChanges,
    #[command(name = "intelligence-documents")]
    IntelligenceDocuments,
    #[command(name = "collect-rt-molit-real-transaction")]
    CollectRtMolitRealTransaction,
    #[command(name = "load-rt-molit-real-transaction-silver")]
    LoadRtMolitRealTransactionSilver,
    #[command(name = "collect-courtauction-go-kr")]
    CollectCourtauctionGoKr,
    #[command(name = "check-courtauction-go-kr-reach")]
    CheckCourtauctionGoKrReach,
    #[command(name = "load-courtauction-go-kr-silver")]
    LoadCourtauctionGoKrSilver,
    #[command(name = "collect-data-go-kr-file-data")]
    CollectDataGoKrFileData,
    #[command(name = "collect-juso-electronic-map")]
    CollectJusoElectronicMap,
    #[command(name = "plan-silver-load-objects")]
    PlanSilverLoadObjects,
    #[command(name = "list-lakehouse-objects")]
    ListLakehouseObjects,
    #[command(name = "list-recovery-objects")]
    ListRecoveryObjects,
    #[command(name = "media-index-delta")]
    MediaIndexDelta,
    #[command(name = "merge-pmtiles-archives")]
    MergePmtilesArchives,
    #[command(name = "collect-industrial-complex-address-source")]
    CollectIndustrialComplexAddressSource,
    #[command(name = "collect-industrial-complex-notice-attachments")]
    CollectIndustrialComplexNoticeAttachments,
    #[command(name = "collect-industrial-land-sale-notices")]
    CollectIndustrialLandSaleNotices,
    #[command(name = "delete-r2-candidates")]
    DeleteR2Candidates,
    #[command(name = "export-building-register-floor-silver-handoff")]
    ExportBuildingRegisterFloorSilverHandoff,
    #[command(name = "stage-building-register-floor-inputs")]
    StageBuildingRegisterFloorInputs,
    #[command(name = "run-building-register-floor-cycle")]
    RunBuildingRegisterFloorCycle,
    #[command(name = "stop-building-register-floor-cycle")]
    StopBuildingRegisterFloorCycle,
    #[command(name = "stop-gold-panel-rebuild")]
    StopGoldPanelRebuild,
    #[command(name = "stop-lakehouse-maintenance")]
    StopLakehouseMaintenance,
    #[command(name = "run-silver-refresh")]
    RunSilverRefresh,
    #[command(name = "stop-silver-refresh")]
    StopSilverRefresh,
    #[command(name = "stop-parcel-tile-bake")]
    StopParcelTileBake,
    #[command(name = "export-building-register-apartment-price-silver-handoff")]
    ExportBuildingRegisterApartmentPriceSilverHandoff,
    #[command(name = "export-building-register-exclusive-unit-silver-handoff")]
    ExportBuildingRegisterExclusiveUnitSilverHandoff,
    #[command(name = "export-building-permit-basis-outline-silver-handoff")]
    ExportBuildingPermitBasisOutlineSilverHandoff,
    #[command(name = "export-housing-permit-basis-outline-silver-handoff")]
    ExportHousingPermitBasisOutlineSilverHandoff,
    #[command(name = "export-building-register-master-silver-handoff")]
    ExportBuildingRegisterMasterSilverHandoff,
    #[command(name = "export-building-permit-demolition-loss-silver-handoff")]
    ExportBuildingPermitDemolitionLossSilverHandoff,
    #[command(name = "export-building-energy-monthly-electricity-silver-handoff")]
    ExportBuildingEnergyMonthlyElectricitySilverHandoff,
    #[command(name = "export-building-energy-monthly-gas-silver-handoff")]
    ExportBuildingEnergyMonthlyGasSilverHandoff,
    #[command(name = "export-building-register-sub-parcel-silver-handoff")]
    ExportBuildingRegisterSubParcelSilverHandoff,
    #[command(name = "export-building-permit-parking-silver-handoff")]
    ExportBuildingPermitParkingSilverHandoff,
    #[command(name = "export-building-permit-annex-parking-silver-handoff")]
    ExportBuildingPermitAnnexParkingSilverHandoff,
    #[command(name = "export-building-permit-building-outline-silver-handoff")]
    ExportBuildingPermitBuildingOutlineSilverHandoff,
    #[command(name = "export-building-permit-major-repair-silver-handoff")]
    ExportBuildingPermitMajorRepairSilverHandoff,
    #[command(name = "export-building-permit-structure-ledger-silver-handoff")]
    ExportBuildingPermitStructureLedgerSilverHandoff,
    #[command(name = "export-building-permit-floor-overview-silver-handoff")]
    ExportBuildingPermitFloorOverviewSilverHandoff,
    #[command(name = "export-building-permit-temporary-building-silver-handoff")]
    ExportBuildingPermitTemporaryBuildingSilverHandoff,
    #[command(name = "export-building-permit-site-location-silver-handoff")]
    ExportBuildingPermitSiteLocationSilverHandoff,
    #[command(name = "export-building-maintenance-regular-inspection-history-silver-handoff")]
    ExportBuildingMaintenanceRegularInspectionSilverHandoff,
    #[command(name = "export-building-register-unit-area-silver-handoff")]
    ExportBuildingRegisterUnitAreaSilverHandoff,
    #[command(name = "export-building-register-title-silver-handoff")]
    ExportBuildingRegisterTitleSilverHandoff,
    #[command(name = "export-building-register-unit-silver-handoff")]
    ExportBuildingRegisterUnitSilverHandoff,
    #[command(name = "export-industrial-complex-boundary-silver-handoff")]
    ExportIndustrialComplexBoundarySilverHandoff,
    #[command(name = "export-industrial-complex-bronze-raw-jsonl")]
    ExportIndustrialComplexBronzeRawJsonl,
    #[command(name = "export-industrial-complex-gold-profiles")]
    ExportIndustrialComplexGoldProfiles,
    #[command(name = "export-parcel-by-pnu-serving")]
    ExportParcelByPnuServing,
    #[command(name = "export-building-by-pnu-serving")]
    ExportBuildingByPnuServing,
    #[command(flatten)]
    SectionPacks(Table<building_by_pnu_serving_export::section_packs::PackCommand>),
    /// `export-<lane>-silver-handoff` of a HUB family lane (root ADR-0551), by its lane id.
    #[command(flatten)]
    ExportHubFamilySilverHandoff(Table<HubFamilyExport>),
    #[command(name = "export-vworld-cadastral-shapefile-silver-handoff")]
    ExportVWorldCadastralShapefileSilverHandoff,
    #[command(name = "export-vworld-cadastral-silver-handoff-shard")]
    ExportVWorldCadastralSilverHandoffShard,
    #[command(name = "export-land-use-plan-silver-handoff")]
    ExportLandUsePlanSilverHandoff,
    #[command(name = "export-land-use-zone-code-silver-handoff")]
    ExportLandUseZoneCodeSilverHandoff,
    #[command(name = "export-land-use-zone-area-silver-handoff")]
    ExportLandUseZoneAreaSilverHandoff,
    #[command(name = "export-juso-electronic-map-base-silver-handoff")]
    ExportJusoElectronicMapBaseSilverHandoff,
    #[command(name = "export-land-individual-price-silver-handoff")]
    ExportLandIndividualPriceSilverHandoff,
    #[command(name = "export-land-characteristic-silver-handoff")]
    ExportLandCharacteristicSilverHandoff,
    #[command(name = "export-land-forest-silver-handoff")]
    ExportLandForestSilverHandoff,
    #[command(name = "export-land-transfer-history-silver-handoff")]
    ExportLandTransferHistorySilverHandoff,
    #[command(name = "export-land-right-registration-silver-handoff")]
    ExportLandRightRegistrationSilverHandoff,
    #[command(name = "export-land-ownership-silver-handoff")]
    ExportLandOwnershipSilverHandoff,
    #[command(name = "export-real-estate-broker-office-silver-handoff")]
    ExportRealEstateBrokerOfficeSilverHandoff,
    #[command(name = "export-real-estate-broker-member-silver-handoff")]
    ExportRealEstateBrokerMemberSilverHandoff,
    #[command(name = "evaluate-lakehouse-quality-rules")]
    EvaluateLakehouseQualityRules,
    #[command(name = "ingest-building-hub-bulk-collection")]
    IngestBuildingHubBulkCollection,
    #[command(name = "ingest-building-hub-bulk-file")]
    IngestBuildingHubBulkFile,
    #[command(name = "plan-building-hub-bulk-collection")]
    PlanBuildingHubBulkCollection,
    #[command(name = "plan-provider-acquisition-jobs")]
    PlanProviderAcquisitionJobs,
    #[command(name = "plan-vworld-dataset-collection")]
    PlanVWorldDatasetCollection,
    #[command(name = "check-r2-runtime-target")]
    CheckR2RuntimeTarget,
    #[command(name = "publish-administrative-boundary-postgis")]
    PublishAdministrativeBoundaryPostgis,
    #[command(name = "publish-administrative-boundary-static-release")]
    PublishAdministrativeBoundaryStaticRelease,
    #[command(name = "publish-industrial-complex-boundary-postgis")]
    PublishIndustrialComplexBoundaryPostgis,
    #[command(name = "publish-industrial-complex-boundary-static-release")]
    PublishIndustrialComplexBoundaryStaticRelease,
    #[command(name = "prove-industrial-complex-boundary-static-release-mutation-guards")]
    ProveIndustrialComplexBoundaryStaticReleaseMutationGuards,
    #[command(name = "publish-parcel-boundary-postgis")]
    PublishParcelBoundaryPostgis,
    #[command(name = "publish-parcel-boundary-static-release")]
    PublishParcelBoundaryStaticRelease,
    #[command(name = "readdress-static-release")]
    ReaddressStaticRelease,
    #[command(name = "export-map-edit-handoff")]
    ExportMapEditHandoff,
    #[command(name = "run-map-edit-fold")]
    RunMapEditFold,
    #[command(name = "bake-lakehouse-tiles")]
    BakeLakehouseTiles,
    /// Root ADR-0618 §2: a tile lane's asset step (`tile_assets`).
    #[command(name = "run-tile-step")]
    RunTileStep,
    #[command(name = "load-unit-official-price-projection")]
    LoadUnitOfficialPriceProjection,
    #[command(name = "load-real-estate-broker-lookup")]
    LoadRealEstateBrokerLookup,
    #[command(name = "import-audit-events")]
    ImportAuditEvents,
    #[command(name = "prepare-audit-digest")]
    PrepareAuditDigest,
    #[command(name = "record-audit-digest")]
    RecordAuditDigest,
    #[command(name = "load-lineage-review-items")]
    LoadLineageReviewItems,
    #[command(name = "measure-bronze-object-members")]
    MeasureBronzeObjectMembers,
    #[command(name = "clear-staging-namespace")]
    ClearStagingNamespace,
    #[command(name = "export-lineage-steward-fold")]
    ExportLineageStewardFold,
    #[command(name = "append-lineage-steward-fold")]
    AppendLineageStewardFold,
    #[command(name = "derive-parcel-lineage")]
    DeriveParcelLineage,
    #[command(name = "load-industrial-complex-notice-silver")]
    LoadIndustrialComplexNoticeSilver,
    #[command(name = "load-industrial-land-sale-notice-silver")]
    LoadIndustrialLandSaleNoticeSilver,
    #[command(name = "plan-industrial-complex-silver-inputs")]
    PlanIndustrialComplexSilverInputs,
    #[command(name = "load-industrial-complex-silver")]
    LoadIndustrialComplexSilver,
    #[command(name = "check-building-register-floor-history")]
    CheckBuildingRegisterFloorHistory,
    #[command(name = "load-building-register-floor-silver")]
    LoadBuildingRegisterFloorSilver,
    #[command(name = "export-parcel-boundary-handoff")]
    ExportParcelBoundaryHandoff,
    #[command(name = "build-parcel-boundary-served-versions")]
    BuildParcelBoundaryServedVersions,
    #[command(name = "build-parcel-nearby-versions")]
    BuildParcelNearbyVersions,
    #[command(name = "build-parcel-real-transaction-versions")]
    BuildParcelRealTransactionVersions,
    #[command(name = "build-parcel-register-masters-versions")]
    BuildParcelRegisterMastersVersions,
    #[command(name = "build-parcel-demolitions-versions")]
    BuildParcelDemolitionsVersions,
    #[command(name = "build-parcel-energy-versions")]
    BuildParcelEnergyVersions,
    #[command(name = "build-parcel-sub-parcels-versions")]
    BuildParcelSubParcelsVersions,
    #[command(name = "build-parcel-building-permits-versions")]
    BuildParcelBuildingPermitsVersions,
    #[command(name = "build-lineage-review-queue-versions")]
    BuildLineageReviewQueueVersions,
    #[command(name = "build-place-id-versions")]
    BuildPlaceIdVersions,
    #[command(name = "build-place-link-versions")]
    BuildPlaceLinkVersions,
    #[command(name = "build-parcel-panel-versions")]
    BuildParcelPanelVersions,
    #[command(name = "build-building-profile-versions")]
    BuildBuildingProfileVersions,
    #[command(name = "build-parcel-ownership-versions")]
    BuildParcelOwnershipVersions,
    #[command(name = "build-parcel-zoning-versions")]
    BuildParcelZoningVersions,
    #[command(name = "build-parcel-price-versions")]
    BuildParcelPriceVersions,
    #[command(name = "build-parcel-characteristics-versions")]
    BuildParcelCharacteristicsVersions,
    #[command(name = "build-parcel-forest-ledger-versions")]
    BuildParcelForestLedgerVersions,
    #[command(name = "build-parcel-transfer-history-versions")]
    BuildParcelTransferHistoryVersions,
    #[command(name = "build-parcel-land-rights-versions")]
    BuildParcelLandRightsVersions,
    #[command(name = "build-parcel-factories-versions")]
    BuildParcelFactoriesVersions,
    #[command(name = "build-complex-catalog-versions")]
    BuildComplexCatalogVersions,
    #[command(name = "build-administrative-boundary-versions")]
    BuildAdministrativeBoundaryVersions,
    #[command(name = "build-industrial-complex-boundary-versions")]
    BuildIndustrialComplexBoundaryVersions,
    #[command(name = "build-parcel-public-auction-versions")]
    BuildParcelPublicAuctionVersions,
    #[command(name = "build-unit-price-versions")]
    BuildUnitPriceVersions,
    #[command(name = "build-unit-official-price-versions")]
    BuildUnitOfficialPriceVersions,
    #[command(name = "build-parcel-court-auction-versions")]
    BuildParcelCourtAuctionVersions,
    #[command(name = "export-gold-versions-change-set")]
    ExportGoldVersionsChangeSet,
    #[command(name = "export-gold-takeover-sides")]
    ExportGoldTakeoverSides,
    #[command(name = "show-gold-takeover-switch")]
    ShowGoldTakeoverSwitch,
    #[command(name = "query-takeover-sides")]
    QueryTakeoverSides,
    #[command(name = "export-legal-dong-steward-decisions")]
    ExportLegalDongStewardDecisions,
    #[command(name = "record-lineage-steward-folds")]
    RecordLineageStewardFolds,
    #[command(name = "promote-administrative-boundary-runtime")]
    PromoteAdministrativeBoundaryRuntime,
    #[command(name = "promote-industrial-complex-boundary-runtime")]
    PromoteIndustrialComplexBoundaryRuntime,
    #[command(name = "promote-parcel-boundary-runtime")]
    PromoteParcelBoundaryRuntime,
    #[command(name = "collect-r2-billing-export")]
    CollectR2BillingExport,
    #[command(name = "run-public-data-bronze-collection-lanes")]
    RunPublicDataBronzeCollectionLanes,
    #[command(name = "write-administrative-spatial-scope-registry")]
    WriteAdministrativeSpatialScopeRegistry,
    #[command(name = "write-official-administrative-boundary-source-snapshot")]
    WriteOfficialAdministrativeBoundarySourceSnapshot,
    #[command(name = "write-canonical-release-proof")]
    WriteCanonicalReleaseProof,
    #[command(name = "import-provider-acquisition-landing")]
    ImportProviderAcquisitionLanding,
    #[command(name = "load-industrial-complex-canonical")]
    LoadIndustrialComplexCanonical,
    #[command(name = "ingest-vworld-dataset-files")]
    IngestVWorldDatasetFiles,
    #[command(name = "inventory-vworld-dataset-files")]
    InventoryVWorldDatasetFiles,
    #[command(name = "publish-industrial-complex-gold-pointer")]
    PublishIndustrialComplexGoldPointer,
    #[command(name = "publish-industrial-complex-gold-pointers")]
    PublishIndustrialComplexGoldPointers,
    #[command(name = "publish-lakehouse-lineage-event")]
    PublishLakehouseLineageEvent,
    #[command(name = "publish-parcel-by-pnu-serving-manifest")]
    PublishParcelByPnuServingManifest,
    #[command(name = "publish-building-by-pnu-serving-manifest")]
    PublishBuildingByPnuServingManifest,
    #[command(name = "show-parcel-by-pnu-serving-state")]
    ShowParcelByPnuServingState,
    /// A takeover's document pairs, read from standard input a JSON line each, compared field by
    /// field as a switch across catalogs compares them (root ADR-0564 §6-5, 2026-12-10 addendum
    /// (a)): the probe's takeover step asks this, so one implementation compares. One-off: goes
    /// with the by-PNU publisher's `section_packs::takeover`.
    #[command(name = "compare-takeover-documents")]
    CompareTakeoverDocuments,
    #[command(name = "show-building-by-pnu-serving-state")]
    ShowBuildingByPnuServingState,
    #[command(name = "verify-parcel-by-pnu-serving-rebase")]
    VerifyParcelByPnuServingRebase,
    #[command(name = "publish-outbox-once")]
    PublishOutboxOnce,
    #[command(name = "r2-billing-usage-metrics")]
    R2BillingUsageMetrics,
    #[command(name = "register-serving-source-lineage")]
    RegisterServingSourceLineage,
    #[command(name = "run")]
    RunPublisher,
    #[command(name = "inventory-lakehouse")]
    InventoryLakehouse,
    #[command(name = "lakehouse-file-shapes")]
    LakehouseFileShapes,
    #[command(name = "lakehouse-partitions")]
    LakehousePartitions,
    #[command(name = "lakehouse-query")]
    LakehouseQuery,
    #[command(name = "lakehouse-rebuild-publish")]
    LakehouseRebuildPublish,
    #[command(name = "seed-lakehouse-registry")]
    SeedLakehouseRegistry,
    #[command(name = "smoke-r2")]
    SmokeR2,
    #[command(name = "verify-static-release-toolchain")]
    VerifyStaticReleaseToolchain,
    #[command(name = "verify-lakehouse-engine-extensions")]
    VerifyLakehouseEngineExtensions,
    #[command(name = "verify-lakehouse-registry")]
    VerifyLakehouseRegistry,
    #[command(name = "check-lakehouse-catalog-writes")]
    CheckLakehouseCatalogWrites,
    #[command(name = "reconcile-lakehouse-catalog")]
    ReconcileLakehouseCatalog,
    #[command(name = "verify-r2-cleanup")]
    VerifyR2Cleanup,
    #[command(name = "validate-tile-derivative-r2")]
    ValidateTileDerivativeR2,
    #[command(name = "rekey-bronze-epoch")]
    RekeyBronzeEpoch,
    #[command(name = "export-bronze-ledger-rows")]
    ExportBronzeLedgerRows,
    #[command(name = "import-bronze-ledger-rows")]
    ImportBronzeLedgerRows,
    #[command(name = "run-industrial-land-sale-notice-silver")]
    RunIndustrialLandSaleNoticeSilver,
    #[command(name = "run-industrial-complex-notice-silver")]
    RunIndustrialComplexNoticeSilver,
    #[command(name = "run-data-go-kr-file-data-silver")]
    RunDataGoKrFileDataSilver,
    #[command(name = "run-legal-dong-code-snapshot-silver")]
    RunLegalDongCodeSnapshotSilver,
    #[command(name = "run-parcel-number-change-history-silver")]
    RunParcelNumberChangeHistorySilver,
    #[command(name = "run-parcel-boundaries-silver")]
    RunParcelBoundariesSilver,
    #[command(name = "run-industrial-complex-silver")]
    RunIndustrialComplexSilver,
    /// The parcel registry's AWS lane (B4 of the Basin move): the served edition's missing regions, one step each.
    #[command(name = "run-parcel-registry")]
    RunParcelRegistry,
    /// The 읍면동 boundaries' AWS lane (B4c of the Basin move): the newest collection round the table does not hold.
    #[command(name = "run-administrative-boundary")]
    RunAdministrativeBoundary,
    #[command(name = "run-complex-boundary-release")]
    RunComplexBoundaryRelease,
    #[command(name = "run-lineage-stewardship")]
    RunLineageStewardship,
    /// A Gold of appended row versions as an AWS lane: the `build-*-versions` command its lane
    /// names (root ADR-0635 addendum, B5).
    #[command(name = "run-gold-versions")]
    RunGoldVersions,
    /// A section-pack lane's bake as an AWS lane (root ADR-0635 addendum, B5).
    #[command(name = "run-by-pnu-bake")]
    RunByPnuBake,
    #[command(name = "run-court-auction-silver")]
    RunCourtAuctionSilver,
    #[command(name = "run-onbid-public-auction-silver")]
    RunOnbidPublicAuctionSilver,
    #[command(name = "run-rt-molit-real-transaction-silver")]
    RunRtMolitRealTransactionSilver,
}

fn main() -> anyhow::Result<()> {
    let command = match Cli::parse().invocation {
        None => Command::RunPublisher,
        Some(Invocation::Run(command)) => command,
        Some(Invocation::DescribeRequirements { commands }) => {
            println!(
                "{}",
                describe_requirements::answer(&commands, Command::has_subcommand)
            );
            return Ok(());
        }
        Some(Invocation::CheckSettings) => return describe_requirements::check(),
        Some(Invocation::DescribeChecks { commands }) => {
            println!(
                "{}",
                describe_checks::answer(&commands, Command::has_subcommand)?
            );
            return Ok(());
        }
    };
    let started = std::time::Instant::now();
    let result = run_command_runtime(command);
    if result.is_err() {
        // A failed run still reports the acceptance gates it judged, a refusal that ended it too.
        foundation_publisher_core::pipes::report_gates();
    }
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
        .map_err(exit_if_stopped)
        .map_err(exit_if_refused)
        .map_err(exit_if_provider_side)
}

/// Under Dagster a run a rule ended (`provider_outcome::is_stop`) reports the outcome `stopped` and exits 0, so its
/// step reads the word and fails without a retry (`config/aws-platform.contract.json`
/// `collect.step_retry_reason`). The provider's outcome line is printed as before. On the host (no
/// session) the error goes on to the exits below.
fn exit_if_stopped(error: anyhow::Error) -> anyhow::Error {
    use foundation_publisher_core::{pipes, provider_outcome};
    if pipes::under_session() && provider_outcome::is_stop(&error) {
        eprintln!("Error: {error:?}");
        if let Some((line, _)) = provider_outcome::provider_side(&error) {
            eprintln!("{line}");
        }
        let warning = format!("{error:#}");
        pipes::outcome_warned(provider_outcome::STOPPED, None, Some(warning.as_str()));
        std::process::exit(0);
    }
    error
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
        Command::ExportBuildingByPnuServing => Box::pin(building_by_pnu_serving_export::run()),
        Command::SectionPacks(Table(command)) => {
            Box::pin(command.run(std::sync::Arc::new(served_basin_rows::ServedBasinRows)))
        }
        Command::ExportParcelByPnuServing => Box::pin(parcel_by_pnu_serving_export::run()),
        Command::ShowParcelByPnuServingState => Box::pin(by_pnu_serving_state::run_parcel()),
        Command::CompareTakeoverDocuments => Box::pin(async {
            let compared = building_by_pnu_serving_export::section_packs::compare_documents(
                std::io::stdin().lock(),
            )?;
            println!("{compared}");
            Ok(())
        }),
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
        Command::ExportHubFamilySilverHandoff(Table(HubFamilyExport(lane))) => {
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
        Command::RunMapEditFold => Box::pin(map_edit_fold_lane::run()),
        Command::BakeLakehouseTiles => Box::pin(lakehouse_tile_bake::run()),
        Command::RunTileStep => Box::pin(tile_assets::run_step()),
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
        Command::BuildPlaceLinkVersions => Box::pin(place_link_versions_build::run()),
        Command::BuildParcelPanelVersions => Box::pin(kind_versions_build::run(
            &kind_versions_build::PARCEL_PANEL_BUILD,
        )),
        Command::BuildBuildingProfileVersions => Box::pin(kind_versions_build::run(
            &kind_versions_build::BUILDING_PROFILE_BUILD,
        )),
        Command::BuildParcelOwnershipVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::OWNERSHIP_BUILD))
        }
        Command::BuildParcelZoningVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::ZONING_BUILD))
        }
        Command::BuildParcelPriceVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::PRICE_BUILD))
        }
        Command::BuildParcelCharacteristicsVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::CHARACTERISTICS_BUILD))
        }
        Command::BuildParcelForestLedgerVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::FOREST_LEDGER_BUILD))
        }
        Command::BuildParcelTransferHistoryVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::TRANSFER_HISTORY_BUILD))
        }
        Command::BuildParcelLandRightsVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::LAND_RIGHTS_BUILD))
        }
        Command::BuildComplexCatalogVersions => {
            Box::pin(kind_versions_build::run(&kind_versions_build::COMPLEX_CATALOG_BUILD))
        }
        Command::BuildAdministrativeBoundaryVersions => Box::pin(kind_versions_build::run(
            &kind_versions_build::ADMINISTRATIVE_BOUNDARY_BUILD,
        )),
        Command::BuildIndustrialComplexBoundaryVersions => Box::pin(kind_versions_build::run(
            &kind_versions_build::COMPLEX_BOUNDARY_BUILD,
        )),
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
        Command::IngestVWorldDatasetFiles => Box::pin(vworld_dataset_file_ingest::run()),
        Command::InventoryVWorldDatasetFiles => Box::pin(vworld_dataset_file_inventory::run()),
        Command::RegisterServingSourceLineage => Box::pin(serving_source_lineage_register::run()),
        Command::RunPublisher => Box::pin(run_publisher()),
        // main() runs it before any runtime starts and exits with its outcome.
        Command::InventoryLakehouse => Box::pin(lakehouse_inventory::run()),
        Command::LakehouseFileShapes => Box::pin(lakehouse_file_shapes::run()),
        Command::LakehousePartitions => Box::pin(lakehouse_partitions::run()),
        Command::LakehouseQuery => Box::pin(lakehouse_query::run()),
        Command::LakehouseRebuildPublish => Box::pin(lakehouse_rebuild_publish::run()),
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
        Command::RunLegalDongCodeSnapshotSilver => {
            Box::pin(legal_dong_code_snapshot_load::run_lane())
        }
        Command::RunParcelNumberChangeHistorySilver => {
            Box::pin(parcel_number_change_history_load::run_lane())
        }
        Command::RunParcelBoundariesSilver => Box::pin(parcel_boundaries_silver_load::run()),
        Command::RunIndustrialComplexSilver => Box::pin(industrial_complex_silver_load::run_lane()),
        Command::RunParcelRegistry => Box::pin(parcel_registry_load::run_lane()),
        Command::RunAdministrativeBoundary => Box::pin(administrative_boundary_load::run()),
        Command::RunComplexBoundaryRelease => Box::pin(industrial_complex_boundary_load::run()),
        Command::RunLineageStewardship => Box::pin(lineage_stewardship_lane::run_lane()),
        Command::RunGoldVersions => Box::pin(async { gold_versions_lane::run_lane() }),
        Command::RunByPnuBake => Box::pin(async { by_pnu_bake_lane::run_lane() }),
        Command::RunCourtAuctionSilver => Box::pin(courtauction_silver_load::run_lane()),
        Command::RunOnbidPublicAuctionSilver => Box::pin(onbid_silver_load::run_lane()),
        Command::RunRtMolitRealTransactionSilver => Box::pin(rt_molit_silver_load::run_lane()),
        Command::ValidateTileDerivativeR2 => {
            Box::pin(async { tile_derivative_object_storage::validate_environment() })
        }
    };
    future.await
}

fn r2_smoke_object_key() -> anyhow::Result<String> {
    let key = env::var("FOUNDATION_PLATFORM_R2_SMOKE_OBJECT_KEY")
        .unwrap_or_else(|_| DEFAULT_R2_SMOKE_OBJECT_KEY.to_owned());
    validate_r2_smoke_object_key(&key)?;
    Ok(key)
}

/// The command a command line runs, as `main` reads it; no command is `run`.
#[cfg(test)]
fn parse_command<const N: usize>(args: [&str; N]) -> anyhow::Result<Command> {
    match Cli::try_parse_from(args)?.invocation {
        None => Ok(Command::RunPublisher),
        Some(Invocation::Run(command)) => Ok(command),
        Some(other) => bail!("{other:?} runs no command"),
    }
}

#[cfg(test)]
mod main_command_tests;

#[cfg(test)]
#[path = "main_runtime_tests.rs"]
mod tests;
