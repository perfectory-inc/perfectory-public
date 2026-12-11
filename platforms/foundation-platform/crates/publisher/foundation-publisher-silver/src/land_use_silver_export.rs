//! Land-attribute ZIP to Silver JSONL handoff commands (root ADR-0083).
//!
//! Seven lanes share this module: the D155 per-parcel land-use plan attribute CSV
//! (`silver.land_use_plan`), the LMIS zone code table (`silver.land_use_zone_code`), and
//! the D151 per-parcel official land price CSV (`silver.land_individual_price`, root
//! ADR-0085), plus the named AL_D195 CSV (`silver.land_characteristic`,
//! root ADR-0087) and AL_D003 forest ledger CSV (`silver.land_forest_ledger`, root ADR-0088), and the AL_D157 event timeline (root ADR-0089) and AL_D006 land rights (root ADR-0091),
//! and the AL_D161 land ownership (`silver.land_ownership`, root ADR-0360), and the AL_D171
//! register of brokerage offices (`silver.real_estate_broker_office`) and the AL_D172 roster of
//! their people (`silver.real_estate_broker_member`, root ADR-0511 §4).
//! Either end may be a local path or an R2 object key; an R2 source is read by ranged
//! request and the handoff is uploaded as it is produced. `DuckDB` reads the records
//! (`provider_csv`, W126): the member is made UTF-8 by `encoding_rs` into the stage's
//! directory, gzip level 1, the one file a province extract lands as on a disk (about the
//! member's size in the ZIP). The row shape is the lakehouse contract's column list — the CSV
//! position mapping below is the only new fact, and a test holds it against the contract
//! so the two cannot drift apart. Transport plumbing lives in `silver_handoff_io`,
//! shared with the shapefile lane.

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{bail, ensure, Context};
use chrono::Utc;
use flate2::{write::GzEncoder, Compression as GzipCompression};
use foundation_outbox::R2ObjectStorage;
use foundation_shared_kernel::Pnu;
use lakehouse_domain::{
    LakehouseColumn, LakehouseTableContract, SILVER_LAND_CHARACTERISTIC, SILVER_LAND_FOREST_LEDGER,
    SILVER_LAND_INDIVIDUAL_PRICE, SILVER_LAND_OWNERSHIP, SILVER_LAND_RIGHT_REGISTRATION,
    SILVER_LAND_TRANSFER_HISTORY, SILVER_LAND_USE_PLAN, SILVER_LAND_USE_ZONE_CODES,
};
use serde_json::json;

use crate::duckdb_parquet_stage::DuckDbParquetStage;
use crate::provider_csv;
use crate::silver_handoff_io::{
    already_exported, bronze_reader, one_of_path_or_key, open_sink, open_source,
    refuse_existing_outputs, HandoffSink, InputSource, OutputSink, PathOrKey, SeekableSource,
    GZIP_LEVEL,
};
use foundation_shared_kernel::settings::{self, setting};

/// The gzip level of the member's UTF-8 copy `DuckDB` reads: the fastest, since the copy lives for
/// one run (`GZIP_LEVEL` is the handoff's, which is kept).
const MEMBER_GZIP_LEVEL: u32 = 1;
/// The cells a record is read with: more than any lane's layout, so a longer record is refused
/// with its own count (`field_count_<n>`, up to this many).
const READ_WIDTH: usize = 128;
const OUTCOME_CONVERTED: &str = "converted";
const OUTCOME_ALREADY_PRESENT: &str = "already_present";
const SUMMARY_SCHEMA_VERSION: &str = "foundation-platform.land_use_silver_handoff_export.v1";

/// Lineage columns every lane appends after its CSV-mapped columns. Exists for the test that
/// holds each lane's mapping against its contract; the writer spells the same three names when
/// it inserts the values.
#[cfg(test)]
const LINEAGE_COLUMNS: [&str; 3] = ["source_record_id", "source_snapshot_id", "ingested_at_utc"];

/// One lane = one source layout bound to one Silver contract.
struct Lane {
    env_prefix: &'static str,
    contract: &'static LakehouseTableContract,
    /// Exact header the provider ships, decoded. A drifted layout must refuse, not shift.
    expected_header: &'static [&'static str],
    /// Contract column for each CSV position; `None` explicitly discards a source field.
    csv_columns: &'static [Option<&'static str>],
    /// Whether the member name is the lane's (the prefix also holds other datasets).
    member_matches: fn(&str) -> bool,
    /// Which CSV position carries a PNU that must parse, if any.
    pnu_position: Option<usize>,
    /// Current attribute lanes require positive area; event timelines preserve historic zeroes.
    positive_area: bool,
    /// Defaults to comma; provider-specific separators only change field boundaries.
    delimiter: Option<u8>,
}

const PLAN_LANE: Lane = Lane {
    env_prefix: "FOUNDATION_PLATFORM_LAND_USE_PLAN",
    contract: &SILVER_LAND_USE_PLAN,
    expected_header: &[
        "고유번호",
        "법정동코드",
        "법정동명",
        "대장구분코드",
        "대장구분명",
        "지번",
        "도면번호",
        "저촉여부코드",
        "저촉여부",
        "용도지역지구코드",
        "용도지역지구명",
        "등록일자",
        "데이터기준일자",
        "원천시도시군구코드",
        "비고내용",
    ],
    csv_columns: &[
        Some("pnu"),
        Some("legal_dong_code"),
        Some("legal_dong_name"),
        Some("ledger_kind_code"),
        Some("ledger_kind_name"),
        Some("jibun"),
        Some("drawing_number"),
        Some("inclusion_code"),
        Some("inclusion_name"),
        Some("zone_code"),
        Some("zone_name"),
        Some("registered_date"),
        Some("data_reference_date"),
        Some("source_sigungu_code"),
        Some("remark"),
    ],
    member_matches: |name| name.starts_with("AL_D155_") && name.ends_with(".csv"),
    pnu_position: Some(0),
    positive_area: true,
    delimiter: None,
};

const ZONE_CODE_LANE: Lane = Lane {
    env_prefix: "FOUNDATION_PLATFORM_LAND_USE_ZONE_CODE",
    contract: &SILVER_LAND_USE_ZONE_CODES,
    expected_header: &[
        "UCODE",
        "UNAME",
        "DIV",
        "LAW_NM",
        "AR_GBN",
        "LAW_CD",
        "BYUL_YN",
        "EXEC_DT",
        "JO_NO",
        "JO_SUB_NO",
        "REC_SEQNO",
        "PARENT_UCODE",
        "DEL_DT",
        "DEL_TXT",
        "TERMS_NO",
        "FRST_REGIST_DT",
        "LAST_UPDT_DT",
    ],
    csv_columns: &[
        Some("ucode"),
        Some("uname"),
        Some("division_name"),
        Some("law_name"),
        Some("area_kind"),
        Some("law_code"),
        Some("annex_flag"),
        Some("enforcement_date"),
        Some("article_no"),
        Some("article_sub_no"),
        Some("record_seqno"),
        Some("parent_ucode"),
        Some("deleted_date"),
        Some("deleted_text"),
        Some("terms_no"),
        Some("first_registered_date"),
        Some("last_updated_date"),
    ],
    member_matches: |name| name == "LART_LMISZONE.csv",
    pnu_position: None,
    positive_area: true,
    delimiter: None,
};

/// The D151 prefix also carries D150 DBF siblings; the member match keeps this lane on the
/// named CSV and the DBF stays a named exclusion in Bronze (root ADR-0085).
const PRICE_LANE: Lane = Lane {
    env_prefix: "FOUNDATION_PLATFORM_LAND_INDIVIDUAL_PRICE",
    contract: &SILVER_LAND_INDIVIDUAL_PRICE,
    expected_header: &[
        "고유번호",
        "법정동코드",
        "법정동명",
        "특수지구분코드",
        "특수지구분명",
        "지번",
        "기준연도",
        "기준월",
        "공시지가",
        "공시일자",
        "표준지여부",
        "데이터기준일자",
        "원천시도시군구코드",
    ],
    csv_columns: &[
        Some("pnu"),
        Some("legal_dong_code"),
        Some("legal_dong_name"),
        Some("special_land_kind_code"),
        Some("special_land_kind_name"),
        Some("jibun"),
        Some("base_year"),
        Some("base_month"),
        Some("price_per_m2"),
        Some("announced_date"),
        Some("standard_parcel_flag"),
        Some("data_reference_date"),
        Some("source_sigungu_code"),
    ],
    member_matches: |name| name.starts_with("AL_D151_") && name.ends_with(".csv"),
    pnu_position: Some(0),
    positive_area: true,
    delimiter: None,
};

// AL_D194 SHP siblings stay in Bronze; only the named AL_D195 CSV is ingested.
const LAND_CHARACTERISTIC_LANE: Lane = Lane {
    env_prefix: "FOUNDATION_PLATFORM_LAND_CHARACTERISTIC",
    contract: &SILVER_LAND_CHARACTERISTIC,
    expected_header: &[
        "고유번호",
        "법정동코드",
        "법정동명",
        "대장구분코드",
        "대장구분명",
        "지번",
        "토지일련번호",
        "기준연도",
        "기준월",
        "지목코드",
        "지목명",
        "토지면적",
        "용도지역코드1",
        "용도지역명1",
        "용도지역코드2",
        "용도지역명2",
        "토지이용상황코드",
        "토지이용상황",
        "지형높이코드",
        "지형높이",
        "지형형상코드",
        "지형형상",
        "도로접면코드",
        "도로접면",
        "공시지가",
        "데이터기준일자",
    ],
    csv_columns: &[
        Some("pnu"),
        Some("legal_dong_code"),
        Some("legal_dong_name"),
        Some("ledger_kind_code"),
        Some("ledger_kind_name"),
        Some("jibun"),
        Some("land_serial_no"),
        Some("base_year"),
        Some("base_month"),
        Some("land_category_code"),
        Some("land_category"),
        Some("area_m2"),
        Some("zone_code_1"),
        Some("zone_name_1"),
        Some("zone_code_2"),
        Some("zone_name_2"),
        Some("land_use_situation_code"),
        Some("land_use_situation"),
        Some("terrain_height_code"),
        Some("terrain_height"),
        Some("terrain_shape_code"),
        Some("terrain_shape"),
        Some("road_contact_code"),
        Some("road_contact"),
        None, // 공시지가: catalog.parcel_price owns the price fact.
        Some("data_reference_date"),
    ],
    member_matches: |name| name.starts_with("AL_D195_") && name.ends_with(".csv"),
    pnu_position: Some(0),
    positive_area: true,
    delimiter: None,
};

// CH_D003 change feeds stay in Bronze; this lane reads the full AL_D003 CSV.
const LAND_FOREST_LANE: Lane = Lane {
    env_prefix: "FOUNDATION_PLATFORM_LAND_FOREST",
    contract: &SILVER_LAND_FOREST_LEDGER,
    expected_header: &[
        "고유번호",
        "법정동코드",
        "법정동명",
        "지번",
        "대장구분코드",
        "대장구분명",
        "지목코드",
        "지목명",
        "면적",
        "소유구분코드",
        "소유구분명",
        "소유(공유)인수",
        "축척구분코드",
        "축척구분명",
        "데이터기준일자",
        "원천시도시군구코드",
    ],
    csv_columns: &[
        Some("pnu"),
        Some("legal_dong_code"),
        Some("legal_dong_name"),
        Some("jibun"),
        Some("ledger_kind_code"),
        Some("ledger_kind_name"),
        Some("land_category_code"),
        Some("land_category"),
        Some("area_m2"),
        Some("ownership_kind_code"),
        Some("ownership_kind_name"),
        Some("co_owner_count"),
        Some("scale_code"),
        Some("scale_name"),
        Some("data_reference_date"),
        Some("source_sigungu_code"),
    ],
    member_matches: |name| name.starts_with("AL_D003_") && name.ends_with(".csv"),
    pnu_position: Some(0),
    positive_area: true,
    delimiter: None,
};

// Full event history only; CH_D157 is a change feed, not this lane.
const LAND_TRANSFER_LANE: Lane = Lane {
    env_prefix: "FOUNDATION_PLATFORM_LAND_TRANSFER",
    contract: &SILVER_LAND_TRANSFER_HISTORY,
    expected_header: &[
        "고유번호",
        "법정동코드",
        "법정동명",
        "대장구분코드",
        "대장구분명",
        "지번",
        "토지이동이력순번",
        "폐쇄순번",
        "지목코드",
        "지목",
        "토지면적",
        "토지이동사유코드",
        "토지이동사유",
        "토지이동일자",
        "토지이동말소일자",
        "토지이력순번",
        "데이터기준일자",
        "원천시도시군구코드",
    ],
    csv_columns: &[
        Some("pnu"),
        Some("legal_dong_code"),
        Some("legal_dong_name"),
        Some("ledger_kind_code"),
        Some("ledger_kind_name"),
        Some("jibun"),
        Some("transfer_history_seq"),
        Some("closure_seq"),
        Some("land_category_code"),
        Some("land_category"),
        Some("area_m2"),
        Some("reason_code"),
        Some("reason"),
        Some("moved_at"),
        Some("erased_at"),
        Some("parcel_history_seq"),
        Some("data_reference_date"),
        Some("source_sigungu_code"),
    ],
    member_matches: |name| name.starts_with("AL_D157_") && name.ends_with(".csv"),
    pnu_position: Some(0),
    positive_area: false,
    delimiter: None,
};

// Full registered rights only; CH_D006 is a change feed.
const LAND_RIGHT_LANE: Lane = Lane {
    env_prefix: "FOUNDATION_PLATFORM_LAND_RIGHT",
    contract: &SILVER_LAND_RIGHT_REGISTRATION,
    expected_header: &[
        "고유번호",
        "대지권일련번호",
        "법정동코드",
        "법정동명",
        "지번",
        "대장구분코드",
        "대장구분명",
        "건축물명",
        "동명",
        "층명",
        "호명",
        "실명",
        "대지권비율",
        "폐쇄구분코드",
        "폐쇄구분명",
        "관련토지소재지코드",
        "데이터기준일자",
        "원천시도시군구코드",
    ],
    csv_columns: &[
        Some("pnu"),
        Some("right_serial_no"),
        Some("legal_dong_code"),
        Some("legal_dong_name"),
        Some("jibun"),
        Some("ledger_kind_code"),
        Some("ledger_kind_name"),
        Some("building_name"),
        Some("dong_name"),
        Some("floor_name"),
        Some("ho_name"),
        Some("room_name"),
        Some("right_ratio"),
        Some("closure_kind_code"),
        Some("closure_kind_name"),
        Some("related_parcel_code"),
        Some("data_reference_date"),
        Some("source_sigungu_code"),
    ],
    member_matches: |name| name.starts_with("AL_D006_") && name.ends_with(".csv"),
    pnu_position: Some(0),
    positive_area: false,
    delimiter: Some(b'|'),
};

// The full AL_D161 CSV; the AL_D160 SHP/DBF siblings stay in Bronze (root ADR-0359 §4, ADR-0360).
// One row per co-owner of the parcel, and per unit of a collective building standing on it. The
// file names no person; 지목·토지면적·공시지가 are dropped because 토지특성 and 개별공시지가 own them.
const LAND_OWNERSHIP_LANE: Lane = Lane {
    env_prefix: "FOUNDATION_PLATFORM_LAND_OWNERSHIP",
    contract: &SILVER_LAND_OWNERSHIP,
    expected_header: &[
        "고유번호",
        "법정동코드",
        "법정동명",
        "대장구분코드",
        "대장구분명",
        "지번",
        "집합건물일련번호",
        "건물동명",
        "건물층명",
        "건물호명",
        "건물실명",
        "공유인일련번호",
        "기준연월",
        "지목코드",
        "지목",
        "토지면적",
        "공시지가",
        "소유구분코드",
        "소유구분",
        "거주지구분코드",
        "거주지구분",
        "국가기관구분코드",
        "국가기관구분",
        "소유권변동원인코드",
        "소유권변동원인",
        "소유권변동일자",
        "공유인수",
        "데이터기준일자",
        "원천시도시군구코드",
    ],
    csv_columns: &[
        Some("pnu"),
        Some("legal_dong_code"),
        Some("legal_dong_name"),
        Some("ledger_kind_code"),
        Some("ledger_kind_name"),
        Some("jibun"),
        Some("collective_building_serial_no"),
        Some("dong_name"),
        Some("floor_name"),
        Some("ho_name"),
        Some("room_name"),
        Some("co_owner_serial_no"),
        Some("base_year_month"),
        None, // 지목코드: 토지특성 owns the land category.
        None, // 지목
        None, // 토지면적: 토지특성 owns the area.
        None, // 공시지가: 개별공시지가 owns the price.
        Some("ownership_kind_code"),
        Some("ownership_kind_name"),
        Some("residence_kind_code"),
        Some("residence_kind_name"),
        Some("state_agency_kind_code"),
        Some("state_agency_kind_name"),
        Some("ownership_change_reason_code"),
        Some("ownership_change_reason"),
        Some("ownership_changed_on"),
        Some("co_owner_count"),
        Some("data_reference_date"),
        Some("source_sigungu_code"),
    ],
    member_matches: |name| name.starts_with("AL_D161_") && name.ends_with(".csv"),
    pnu_position: Some(0),
    positive_area: false,
    delimiter: None,
};

/// Exports every parcel's owner rows through the shared handoff transport (root ADR-0360).
///
/// # Errors
/// Refuses header drift, ambiguous members, and failed IO.
pub async fn run_land_ownership() -> anyhow::Result<()> {
    run_lane(&LAND_OWNERSHIP_LANE).await
}

/// Exports every registered land right through the shared handoff transport.
///
/// # Errors
/// Refuses header drift, ambiguous members, and failed IO.
pub async fn run_land_right_registration() -> anyhow::Result<()> {
    run_lane(&LAND_RIGHT_LANE).await
}

/// Exports every cadastral transfer event through the shared handoff transport.
///
/// # Errors
/// Refuses header drift, ambiguous members, and failed IO.
pub async fn run_land_transfer_history() -> anyhow::Result<()> {
    run_lane(&LAND_TRANSFER_LANE).await
}

/// Runs the full forest-ledger CSV export using the shared handoff transport.
///
/// # Errors
/// Refuses header drift and failed IO; invalid rows are counted by reason.
pub async fn run_land_forest() -> anyhow::Result<()> {
    run_lane(&LAND_FOREST_LANE).await
}

/// Runs the `AL_D195` CSV export using the shared handoff transport.
///
/// # Errors
/// Refuses schema drift and failed reads or writes; counts invalid rows by reason.
pub async fn run_land_characteristic() -> anyhow::Result<()> {
    run_lane(&LAND_CHARACTERISTIC_LANE).await
}

/// Runs the D155 per-parcel land-use plan export.
///
/// # Errors
/// Returns an error when configuration, the source layout, decoding, or publishing fails.
pub async fn run_plan() -> anyhow::Result<()> {
    run_lane(&PLAN_LANE).await
}

/// Runs the LMIS zone code table export.
///
/// # Errors
/// Returns an error when configuration, the source layout, decoding, or publishing fails.
pub async fn run_zone_code() -> anyhow::Result<()> {
    run_lane(&ZONE_CODE_LANE).await
}

/// Runs the D151 per-parcel official land price export (root ADR-0085).
///
/// # Errors
/// Returns an error when configuration, the source layout, decoding, or publishing fails.
pub async fn run_price() -> anyhow::Result<()> {
    run_lane(&PRICE_LANE).await
}

// The 부동산중개업 lanes (root ADR-0511 §4) live beside this file; they are lanes of this module.
#[path = "real_estate_broker_lanes.rs"]
mod real_estate_broker_lanes;
pub use real_estate_broker_lanes::{run_real_estate_broker_member, run_real_estate_broker_office};
use real_estate_broker_lanes::{REAL_ESTATE_BROKER_MEMBER_LANE, REAL_ESTATE_BROKER_OFFICE_LANE};

/// What a caller that starts one of these commands as a child needs from it (the Silver refresh,
/// root ADR-0169 step 3): the environment prefix the command reads, the Silver table it writes,
/// and whether a ZIP member is the one it converts. Read from the lanes above, so the caller keeps
/// no second copy of them.
#[derive(Clone, Copy)]
pub struct ExportCommand {
    pub env_prefix: &'static str,
    pub table: &'static str,
    member_matches: fn(&str) -> bool,
}

impl ExportCommand {
    /// Whether the export would convert a ZIP member of this name.
    pub fn converts_member(&self, name: &str) -> bool {
        (self.member_matches)(name)
    }
}

/// The export behind a publisher command name, when it is one of this module's lanes.
pub fn export_command(command: &str) -> Option<ExportCommand> {
    let lane: &'static Lane = match command {
        "export-land-use-plan-silver-handoff" => &PLAN_LANE,
        "export-land-use-zone-code-silver-handoff" => &ZONE_CODE_LANE,
        "export-land-individual-price-silver-handoff" => &PRICE_LANE,
        "export-land-characteristic-silver-handoff" => &LAND_CHARACTERISTIC_LANE,
        "export-land-forest-silver-handoff" => &LAND_FOREST_LANE,
        "export-land-transfer-history-silver-handoff" => &LAND_TRANSFER_LANE,
        "export-land-right-registration-silver-handoff" => &LAND_RIGHT_LANE,
        "export-land-ownership-silver-handoff" => &LAND_OWNERSHIP_LANE,
        "export-real-estate-broker-office-silver-handoff" => &REAL_ESTATE_BROKER_OFFICE_LANE,
        "export-real-estate-broker-member-silver-handoff" => &REAL_ESTATE_BROKER_MEMBER_LANE,
        // The 용도지역지구 layers are shapefiles, not CSV: their own export, same environment
        // names and summary, so the Silver refresh runs them as it runs these (root ADR-0362).
        "export-land-use-zone-area-silver-handoff" => {
            return Some(ExportCommand {
                env_prefix: crate::land_use_zone_area_silver_export::ENV_PREFIX,
                table: lakehouse_domain::SILVER_LAND_USE_ZONE_AREA.table_name,
                member_matches: crate::land_use_zone_area_silver_export::converts_member,
            })
        }
        _ => return None,
    };
    Some(ExportCommand {
        env_prefix: lane.env_prefix,
        table: lane.contract.table_name,
        member_matches: lane.member_matches,
    })
}

async fn run_lane(lane: &'static Lane) -> anyhow::Result<()> {
    let config = ExportConfig::from_env(lane)?;

    if already_exported(&config.output).await? {
        write_already_present_summary(&config, lane)?;
        tracing::info!(
            output = %config.output.describe(),
            table = lane.contract.table_name,
            "land-use Silver handoff already exists; nothing to do"
        );
        return Ok(());
    }

    let report = export_handoff(&config, lane).await?;
    tracing::info!(
        input_row_count = report.input_row_count,
        output_row_count = report.output_row_count,
        rejected_row_count = report.rejected_row_count,
        output_bytes = report.output_bytes,
        elapsed_milliseconds = report.elapsed_milliseconds,
        input = %config.input.describe(),
        output = %config.output.describe(),
        table = lane.contract.table_name,
        "land-use Silver handoff export succeeded"
    );
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ExportConfig {
    input: InputSource,
    output: OutputSink,
    summary_path: Option<PathBuf>,
    source_snapshot_id: String,
}

impl ExportConfig {
    fn from_env(lane: &Lane) -> anyhow::Result<Self> {
        let prefix = lane.env_prefix;
        let name = |suffix: &str| format!("{prefix}_{suffix}");
        let given = settings::load_args(
            [
                "INPUT_PATH",
                "INPUT_OBJECT_KEY",
                "OUTPUT_PATH",
                "OUTPUT_OBJECT_KEY",
                "SOURCE_SNAPSHOT_ID",
                "SUMMARY_PATH",
            ]
            .map(|suffix| setting(&name(suffix))),
        )?;
        let input = one_of_path_or_key(&given, &name("INPUT_PATH"), &name("INPUT_OBJECT_KEY"))?;
        let output = one_of_path_or_key(&given, &name("OUTPUT_PATH"), &name("OUTPUT_OBJECT_KEY"))?;
        Ok(Self {
            input: match input {
                PathOrKey::Path(path) => InputSource::LocalPath(path),
                PathOrKey::Key(key) => InputSource::R2Object(key),
            },
            output: match output {
                PathOrKey::Path(path) => OutputSink::LocalPath(path),
                PathOrKey::Key(key) => OutputSink::R2Object(key),
            },
            summary_path: given.optional(&name("SUMMARY_PATH")).map(PathBuf::from),
            source_snapshot_id: given.required(&name("SOURCE_SNAPSHOT_ID"))?,
        })
    }

    /// Derived, never passed (root ADR-0068): the key this run opened is the identity the
    /// re-run guard compares.
    fn source_record_id(&self) -> String {
        match &self.input {
            InputSource::R2Object(key) => key.clone(),
            InputSource::LocalPath(path) => path.display().to_string(),
        }
    }

    const fn uses_r2(&self) -> bool {
        self.input.is_r2() || self.output.is_r2()
    }
}

async fn export_handoff(
    config: &ExportConfig,
    lane: &'static Lane,
) -> anyhow::Result<ExportReport> {
    refuse_existing_outputs(&config.output, config.summary_path.as_deref())?;

    let storage = if config.uses_r2() {
        Some(R2ObjectStorage::from_env().context("failed to configure R2 for a streamed handoff")?)
    } else {
        None
    };
    let reader = if config.input.is_r2() {
        Some(bronze_reader()?)
    } else {
        None
    };
    let source = open_source(&config.input, reader.as_ref()).await?;
    let sink = open_sink(&config.output, storage.as_ref()).await?;

    let owned = config.clone();
    // Both R2 handles block their calling thread by design; a Tokio worker must not be
    // blocked that way, so the conversion runs on the blocking pool.
    tokio::task::spawn_blocking(move || convert(source, sink, &owned, lane))
        .await
        .context("failed to join the land-use Silver handoff conversion")?
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ExportReport {
    dataset_name: String,
    input_row_count: u64,
    output_row_count: u64,
    rejected_row_count: u64,
    rejected_row_reasons: BTreeMap<String, u64>,
    output_bytes: u64,
    elapsed_milliseconds: u128,
    transcode_milliseconds: u128,
}

fn convert(
    source: SeekableSource,
    mut sink: HandoffSink,
    config: &ExportConfig,
    lane: &'static Lane,
) -> anyhow::Result<ExportReport> {
    let started = Instant::now();
    let mut archive =
        zip::ZipArchive::new(source).context("failed to open the land-use ZIP archive")?;
    let member_index = select_member(&mut archive, lane)?;
    let dataset_name = archive
        .by_index(member_index)
        .context("failed to reopen the selected ZIP member")?
        .name()
        .context("failed to decode the selected ZIP member name")?
        .into_owned();

    // DuckDB reads the member (`provider_csv`), made UTF-8 into the stage's directory first: the
    // only file the export lands on a disk, gzip level 1, about the size of the member in the ZIP.
    let stage = DuckDbParquetStage::open(&std::env::temp_dir())?;
    let member_utf8 = stage.directory().join("member.csv.gz");
    {
        let mut member = archive
            .by_index(member_index)
            .context("failed to open the selected ZIP member")?;
        let file = fs::File::create(&member_utf8).context("failed to make the UTF-8 member")?;
        let mut gzip = GzEncoder::new(
            std::io::BufWriter::new(file),
            GzipCompression::new(MEMBER_GZIP_LEVEL),
        );
        provider_csv::transcode_lossy(&mut member, encoding_rs::EUC_KR, &mut gzip)?;
        gzip.finish()
            .context("failed to finish the UTF-8 member")?
            .flush()
            .context("failed to write the UTF-8 member")?;
    }
    let transcode_milliseconds = started.elapsed().as_millis();

    let compress = config.output.is_compressed();
    let stream_report = {
        let mut writer = std::io::BufWriter::new(&mut sink);
        if compress {
            let mut gzip = GzEncoder::new(&mut writer, GzipCompression::new(GZIP_LEVEL));
            let report = stream_rows(&stage, &member_utf8, &mut gzip, config, lane)?;
            // Explicit: a dropped encoder cannot report a failed trailer, and a truncated
            // gzip member reads as a short file rather than as an error.
            gzip.finish().context("failed to finish the gzip stream")?;
            report
        } else {
            let report = stream_rows(&stage, &member_utf8, &mut writer, config, lane)?;
            writer.flush().context("failed to flush land-use JSONL")?;
            report
        }
    };
    drop(stage);
    let output_bytes = sink.finish()?;

    let report = ExportReport {
        dataset_name,
        input_row_count: stream_report.input_row_count,
        output_row_count: stream_report.output_row_count,
        rejected_row_count: stream_report.rejected_row_count,
        rejected_row_reasons: stream_report.rejected_row_reasons,
        output_bytes,
        elapsed_milliseconds: started.elapsed().as_millis(),
        transcode_milliseconds,
    };
    if let Some(summary_path) = &config.summary_path {
        write_summary(summary_path, config, lane, &report)?;
    }
    Ok(report)
}

fn select_member(
    archive: &mut zip::ZipArchive<SeekableSource>,
    lane: &Lane,
) -> anyhow::Result<usize> {
    let mut matches = Vec::new();
    for index in 0..archive.len() {
        let name = archive
            .by_index(index)
            .with_context(|| format!("failed to inspect ZIP member {index}"))?
            .name()
            .with_context(|| format!("failed to decode the name of ZIP member {index}"))?
            .into_owned();
        if (lane.member_matches)(&name) {
            matches.push((index, name));
        }
    }
    match matches.as_slice() {
        [(index, _)] => Ok(*index),
        [] => bail!(
            "the ZIP holds no member this lane reads (table {})",
            lane.contract.table_name
        ),
        many => bail!(
            "the ZIP holds {} members this lane reads; refusing to pick one silently",
            many.len()
        ),
    }
}

struct StreamReport {
    input_row_count: u64,
    output_row_count: u64,
    rejected_row_count: u64,
    rejected_row_reasons: BTreeMap<String, u64>,
}

/// The rows of the member, read by `DuckDB` from its UTF-8 copy `member_utf8`
/// (`provider_csv::for_each_record`), mapped onto the lane's contract and written to `writer` as
/// JSON lines. The header must be the lane's layout exactly. A record holding U+FFFD held bytes
/// EUC-KR cannot decode and is refused as `field_encoding`, as each field's decoding refused it
/// before W126; a record of another width is refused as `field_count_<n>`.
fn stream_rows(
    stage: &DuckDbParquetStage,
    member_utf8: &Path,
    writer: &mut impl Write,
    config: &ExportConfig,
    lane: &Lane,
) -> anyhow::Result<StreamReport> {
    let ingested_at_utc = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let source_record_id = config.source_record_id();
    let mapped_columns: Vec<Option<&LakehouseColumn>> = lane
        .csv_columns
        .iter()
        .map(|name| {
            name.map(|name| {
                lane.contract
                    .columns
                    .iter()
                    .find(|c| c.name == name)
                    .with_context(|| {
                        format!("CSV column {name} is missing from the Silver contract")
                    })
            })
            .transpose()
        })
        .collect::<anyhow::Result<_>>()?;
    let mut report = StreamReport {
        input_row_count: 0,
        output_row_count: 0,
        rejected_row_count: 0,
        rejected_row_reasons: BTreeMap::new(),
    };
    let mut header_read = false;
    provider_csv::for_each_record(
        stage.connection(),
        member_utf8,
        lane.delimiter.unwrap_or(b','),
        READ_WIDTH,
        |record, fields| {
            if record == 1 {
                if fields != lane.expected_header {
                    bail!(
                        "the CSV header is not the layout this lane maps (table {}): got {:?}",
                        lane.contract.table_name,
                        fields
                    );
                }
                header_read = true;
                return Ok(());
            }
            report.input_row_count += 1;
            if fields
                .iter()
                .any(|field| field.contains(char::REPLACEMENT_CHARACTER))
            {
                reject(&mut report, "field_encoding");
                return Ok(());
            }
            if fields.len() != lane.csv_columns.len() {
                reject(&mut report, &format!("field_count_{}", fields.len()));
                return Ok(());
            }
            if let Some(position) = lane.pnu_position {
                if Pnu::parse(fields[position].trim()).is_err() {
                    reject(&mut report, &classify_rejected_pnu(fields[position].trim()));
                    return Ok(());
                }
            }
            let mut row = match map_fields(&mapped_columns, &fields, lane.positive_area) {
                Ok(row) => row,
                Err(reason) => {
                    reject(&mut report, &reason);
                    return Ok(());
                }
            };
            row.insert("source_record_id".to_owned(), json!(source_record_id));
            row.insert(
                "source_snapshot_id".to_owned(),
                json!(config.source_snapshot_id),
            );
            row.insert("ingested_at_utc".to_owned(), json!(ingested_at_utc));

            serde_json::to_writer(&mut *writer, &serde_json::Value::Object(row))
                .context("failed to write a land-use handoff row")?;
            writer
                .write_all(b"\n")
                .context("failed to end a land-use handoff row")?;
            report.output_row_count += 1;
            Ok(())
        },
    )?;
    ensure!(header_read, "the CSV member is empty");
    Ok(report)
}

fn reject(report: &mut StreamReport, reason: &str) {
    report.rejected_row_count += 1;
    *report
        .rejected_row_reasons
        .entry(reason.to_owned())
        .or_insert(0) += 1;
}

fn map_fields(
    columns: &[Option<&LakehouseColumn>],
    fields: &[String],
    positive_area: bool,
) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let mut row = serde_json::Map::new();
    for (column, value) in columns.iter().zip(fields) {
        let Some(column) = column else { continue };
        let trimmed = value.trim();
        let value = if column.name == "right_serial_no" {
            if value.is_empty() {
                return Err("blank_right_serial_no".to_owned());
            }
            if !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err("invalid_right_serial_no".to_owned());
            }
            json!(value)
        } else if matches!(
            column.name,
            "building_name" | "dong_name" | "floor_name" | "ho_name" | "room_name" | "right_ratio"
        ) {
            // Registered names and ratios are facts, including whitespace (ADR-0091).
            if value.is_empty() {
                serde_json::Value::Null
            } else {
                json!(value)
            }
        } else if trimmed.is_empty() {
            if column.required {
                return Err(format!("blank_{}", column.name));
            }
            serde_json::Value::Null
        } else if column.logical_type == "int" {
            let number = trimmed
                .parse::<i32>()
                .ok()
                .filter(|v| column.name != "co_owner_count" || *v >= 0)
                .ok_or_else(|| format!("invalid_{}", column.name))?;
            json!(number)
        } else if column.logical_type == "long" {
            let number = trimmed
                .parse::<i64>()
                .map_err(|_| format!("invalid_{}", column.name))?;
            json!(number)
        } else if column.logical_type == "double" {
            let number = trimmed
                .parse::<f64>()
                .ok()
                .filter(|v| {
                    v.is_finite() && (!positive_area || column.name != "area_m2" || *v > 0.0)
                })
                .ok_or_else(|| format!("invalid_{}", column.name))?;
            json!(number)
        } else {
            json!(trimmed)
        };
        row.insert(column.name.to_owned(), value);
    }
    Ok(row)
}

fn classify_rejected_pnu(raw: &str) -> String {
    if raw.len() != 19 {
        return format!("pnu_length_{}", raw.len());
    }
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return "pnu_non_digit".to_owned();
    }
    format!("pnu_daejang_digit_{}", &raw[10..11])
}

fn write_summary(
    summary_path: &Path,
    config: &ExportConfig,
    lane: &Lane,
    report: &ExportReport,
) -> anyhow::Result<()> {
    let summary = json!({
        "schema_version": SUMMARY_SCHEMA_VERSION,
        "outcome": OUTCOME_CONVERTED,
        "status": "ready",
        "completion_claim_allowed": false,
        "production_cutover_allowed": false,
        "national_rollout_allowed": false,
        "source": {
            "input": config.input.describe(),
            "dataset_name": report.dataset_name,
            "source_record_id": config.source_record_id(),
            "source_snapshot_id": config.source_snapshot_id,
            "input_row_count": report.input_row_count,
        },
        "output": {
            "destination": config.output.describe(),
            "contract": lane.contract.table_name,
            "row_count": report.output_row_count,
            "bytes": report.output_bytes,
        },
        "rejected_row_count": report.rejected_row_count,
        "rejected_row_reasons": report.rejected_row_reasons,
        // The part before the rows (inflating the member and making it UTF-8), so a slow export
        // says which single-core part it spent its time in (W138), and the peak (on ECS the task's).
        "performance": {
            "elapsed_milliseconds": report.elapsed_milliseconds,
            "transcode_milliseconds": report.transcode_milliseconds,
            "memory_peak_bytes": crate::process_memory::cgroup_peak_bytes(),
        },
        "evidence_limitations": summary_limitations(config),
    });
    write_summary_json(summary_path, &summary)
}

fn write_already_present_summary(config: &ExportConfig, lane: &Lane) -> anyhow::Result<()> {
    let Some(summary_path) = &config.summary_path else {
        return Ok(());
    };
    if summary_path.exists() {
        bail!("refusing to overwrite an existing land-use summary output");
    }
    let summary = json!({
        "schema_version": SUMMARY_SCHEMA_VERSION,
        "outcome": OUTCOME_ALREADY_PRESENT,
        "status": "ready",
        "completion_claim_allowed": false,
        "production_cutover_allowed": false,
        "national_rollout_allowed": false,
        "source": {
            "input": config.input.describe(),
            "source_record_id": config.source_record_id(),
            "source_snapshot_id": config.source_snapshot_id,
        },
        "output": {
            "destination": config.output.describe(),
            "contract": lane.contract.table_name,
        },
        "measurements_absent_because":
            "the handoff already exists in the bucket and this run did not rebuild it",
        "evidence_limitations": summary_limitations(config),
    });
    write_summary_json(summary_path, &summary)
}

fn summary_limitations(config: &ExportConfig) -> Vec<&'static str> {
    let mut limitations = vec![
        "does_not_write_iceberg_table",
        "does_not_approve_national_rollout",
    ];
    if !config.input.is_r2() {
        limitations.push("read_a_local_file_not_a_collected_object");
    }
    if !config.output.is_r2() {
        limitations.push("does_not_write_r2");
    }
    limitations
}

fn write_summary_json(summary_path: &Path, summary: &serde_json::Value) -> anyhow::Result<()> {
    if let Some(parent) = summary_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create summary directory {}", parent.display()))?;
    }
    fs::write(
        summary_path,
        format!("{}\n", serde_json::to_string_pretty(summary)?),
    )
    .with_context(|| format!("failed to write summary {}", summary_path.display()))
}

#[cfg(test)]
#[path = "land_characteristic_csv_tests.rs"]
pub mod characteristic_csv_tests;

#[cfg(test)]
#[path = "land_forest_csv_tests.rs"]
pub mod forest_csv_tests;

#[cfg(test)]
#[path = "land_transfer_csv_tests.rs"]
pub mod transfer_csv_tests;

#[cfg(test)]
#[path = "land_right_csv_tests.rs"]
pub mod right_csv_tests;

#[cfg(test)]
#[path = "land_ownership_csv_tests.rs"]
pub mod ownership_csv_tests;

#[cfg(test)]
#[path = "real_estate_broker_csv_tests.rs"]
pub mod real_estate_broker_csv_tests;

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    /// The CSV-position mapping is the one new fact this module owns; everything else about
    /// the row shape must come from the contract. This holds them together so a contract
    /// column added without a mapping (or the reverse) refuses here rather than at load time.
    #[test]
    fn lane_mappings_cover_their_contracts_exactly() {
        for lane in [
            &REAL_ESTATE_BROKER_OFFICE_LANE,
            &REAL_ESTATE_BROKER_MEMBER_LANE,
            &LAND_OWNERSHIP_LANE,
            &LAND_RIGHT_LANE,
            &PLAN_LANE,
            &ZONE_CODE_LANE,
            &PRICE_LANE,
            &LAND_CHARACTERISTIC_LANE,
            &LAND_FOREST_LANE,
            &LAND_TRANSFER_LANE,
        ] {
            assert_eq!(lane.expected_header.len(), lane.csv_columns.len());
            let mapped: Vec<&str> = lane
                .csv_columns
                .iter()
                .copied()
                .flatten()
                .chain(LINEAGE_COLUMNS)
                .collect();
            // A removal marker's column is written by the release compare, never by the source
            // (root ADR-0275); the export leaves it out and the load reads it as null.
            let removal = lane
                .contract
                .current_row_latest()
                .and_then(|latest| latest.removal_column);
            let declared: Vec<&str> = lane
                .contract
                .columns
                .iter()
                .map(|column| column.name)
                .filter(|name| Some(*name) != removal)
                .collect();
            assert_eq!(
                mapped, declared,
                "lane {} drifted",
                lane.contract.table_name
            );
        }
    }

    fn euc_kr(text: &str) -> Vec<u8> {
        let (bytes, _, malformed) = encoding_rs::EUC_KR.encode(text);
        assert!(!malformed);
        bytes.into_owned()
    }

    fn plan_zip(rows: &[&str]) -> Vec<u8> {
        plan_zip_bytes(&rows.iter().map(|row| euc_kr(row)).collect::<Vec<_>>())
    }

    fn plan_zip_bytes(rows: &[Vec<u8>]) -> Vec<u8> {
        let mut csv = euc_kr(&PLAN_LANE.expected_header.join(","));
        csv.push(b'\n');
        for row in rows {
            csv.extend_from_slice(row);
            csv.push(b'\n');
        }
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            writer
                .start_file::<_, ()>(
                    "AL_D155_36_20260609.csv",
                    zip::write::FileOptions::default(),
                )
                .expect("zip member");
            writer.write_all(&csv).expect("zip body");
            writer.finish().expect("zip finish");
        }
        cursor.into_inner()
    }

    #[test]
    fn plan_rows_become_contract_shaped_jsonl_and_the_adjacent_row_is_refused_with_a_name() {
        let temp = std::env::temp_dir().join(format!("land-use-export-{}", Uuid::new_v4()));
        fs::create_dir_all(&temp).expect("temp dir");
        let zip_path = temp.join("plan.zip");
        fs::write(
            &zip_path,
            plan_zip(&[
                "9999938029104450003,9999938029,세종특별자치시 금남면 도암리,1,토지대장,445-3,1380000,3,접함,UEA110,농업진흥구역,2026-06-04,2026-06-06,99999,",
                "99999380291044500,9999938029,세종특별자치시 금남면 도암리,1,토지대장,445-3,1380000,1,포함,UQB300,보전관리지역,2026-06-04,2026-06-06,99999,",
            ]),
        )
        .expect("fixture zip");
        let out_path = temp.join("plan.jsonl");
        let summary_path = temp.join("plan.summary.json");

        let config = ExportConfig {
            input: InputSource::LocalPath(zip_path),
            output: OutputSink::LocalPath(out_path.clone()),
            summary_path: Some(summary_path.clone()),
            source_snapshot_id: "iceberg:test-vintage-20260609".to_owned(),
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let report = runtime
            .block_on(export_handoff(&config, &PLAN_LANE))
            .expect("export");

        assert_eq!(report.input_row_count, 2);
        assert_eq!(report.output_row_count, 1);
        assert_eq!(report.rejected_row_count, 1);
        assert_eq!(report.rejected_row_reasons.get("pnu_length_17"), Some(&1));

        let body = fs::read_to_string(&out_path).expect("handoff body");
        let row: serde_json::Value = serde_json::from_str(body.trim()).expect("row json");
        assert_eq!(row["pnu"], "9999938029104450003");
        assert_eq!(row["zone_code"], "UEA110");
        assert_eq!(row["zone_name"], "농업진흥구역");
        assert_eq!(row["inclusion_code"], "3");
        assert_eq!(row["remark"], serde_json::Value::Null);
        assert_eq!(row["source_snapshot_id"], "iceberg:test-vintage-20260609");
        let summary: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&summary_path).expect("summary"))
                .expect("summary json");
        assert_eq!(summary["output"]["contract"], "silver.land_use_plan");
        assert_eq!(summary["rejected_row_count"], 1);

        fs::remove_dir_all(&temp).expect("cleanup");
    }

    #[test]
    fn a_drifted_header_refuses_instead_of_shifting_columns() {
        let temp = std::env::temp_dir().join(format!("land-use-header-{}", Uuid::new_v4()));
        fs::create_dir_all(&temp).expect("temp dir");
        let mut csv = euc_kr("고유번호,법정동코드,새로생긴열");
        csv.push(b'\n');
        let zip_path = temp.join("drifted.zip");
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            writer
                .start_file::<_, ()>(
                    "AL_D155_36_20260609.csv",
                    zip::write::FileOptions::default(),
                )
                .expect("zip member");
            writer.write_all(&csv).expect("zip body");
            writer.finish().expect("zip finish");
        }
        fs::write(&zip_path, cursor.into_inner()).expect("fixture zip");

        let config = ExportConfig {
            input: InputSource::LocalPath(zip_path),
            output: OutputSink::LocalPath(temp.join("out.jsonl")),
            summary_path: None,
            source_snapshot_id: "iceberg:test".to_owned(),
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let error = runtime
            .block_on(export_handoff(&config, &PLAN_LANE))
            .expect_err("a drifted header must refuse");
        assert!(error.to_string().contains("layout"), "{error}");

        fs::remove_dir_all(&temp).expect("cleanup");
    }

    /// A record holding a pair code page 949 does not map is refused as `field_encoding`, as each
    /// field's strict decoding refused it before `DuckDB` read the records (W126); the records
    /// around it are read as they were.
    #[test]
    fn a_record_with_a_bad_cp949_pair_is_refused_as_field_encoding_and_the_others_are_kept() {
        // 0xC9 0xA1: a lead and a trail byte of the user-defined row, which code page 949 leaves
        // unmapped.
        assert!(encoding_rs::EUC_KR
            .decode_without_bom_handling_and_without_replacement(b"\xc9\xa1")
            .is_none());
        let row = "9999938029104450003,9999938029,세종특별자치시 금남면 도암리,1,토지대장,445-3,1380000,3,접함,UEA110,농업진흥구역,2026-06-04,2026-06-06,99999,";
        let mut bad = euc_kr(row);
        bad.extend_from_slice(b"\xc9\xa1");
        let temp = std::env::temp_dir().join(format!("land-use-encoding-{}", Uuid::new_v4()));
        fs::create_dir_all(&temp).expect("temp dir");
        let zip_path = temp.join("plan.zip");
        fs::write(
            &zip_path,
            plan_zip_bytes(&[euc_kr(row), bad, euc_kr(&row.replace("445-3", "445-4"))]),
        )
        .expect("fixture zip");
        let out_path = temp.join("plan.jsonl");
        let config = ExportConfig {
            input: InputSource::LocalPath(zip_path),
            output: OutputSink::LocalPath(out_path.clone()),
            summary_path: None,
            source_snapshot_id: "iceberg:test".to_owned(),
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let report = runtime
            .block_on(export_handoff(&config, &PLAN_LANE))
            .expect("export");

        assert_eq!(report.input_row_count, 3);
        assert_eq!(report.output_row_count, 2);
        assert_eq!(report.rejected_row_count, 1);
        assert_eq!(report.rejected_row_reasons.get("field_encoding"), Some(&1));
        let body = fs::read_to_string(&out_path).expect("handoff body");
        assert!(!body.contains(char::REPLACEMENT_CHARACTER));
        assert_eq!(body.lines().count(), 2);

        fs::remove_dir_all(&temp).expect("cleanup");
    }
}
