//! Land-attribute ZIP to Silver Parquet handoff commands.
//!
//! Seven lanes share this module: the D155 per-parcel land-use plan attribute CSV (`silver.land_use_plan`), the LMIS zone code table
//! (`silver.land_use_zone_code`), and the D151 per-parcel official land price CSV (`silver.land_individual_price`), plus the named
//! AL_D003 forest ledger CSV (`silver.land_forest_register`), and the AL_D157 event
//! timeline and AL_D006 land rights, and the AL_D401 land ownership (`silver.land_ownership`), and the AL_D171 register of brokerage
//! offices (`silver.real_estate_broker_office`) and the AL_D172 roster of their people (`silver.real_estate_broker_member`). Either
//! end may be a local path or an R2 object key; an R2 source is read by ranged request. The member is made UTF-8 by `encoding_rs` into
//! the stage's directory (`provider_csv`, W126), and `DuckDB` maps its records onto the contract in one `SELECT` on every thread the
//! engine has and writes the handoff as Parquet (W138, 2026-12-11: a land-use plan edition took four hours, its records mapped and
//! gzipped one at a time on one core). The row shape is the lakehouse contract's column list — the CSV position mapping below is the
//! only new fact, and a test holds it against the contract so the two cannot drift apart. Transport plumbing lives in
//! `silver_handoff_io`, shared with the shapefile lane.

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Instant,
};

use anyhow::{bail, ensure, Context};
use chrono::Utc;
use foundation_outbox::{object_storage::WorkStoreSettings, R2ObjectStorage};
use foundation_publisher_core::lakehouse_data_commit::{row_account::UNREAD_VALUES, Cells};
use lakehouse_domain::{
    FolderLane, LakehouseColumn, LakehouseTableContract, FOLDER_LANES, SILVER_LAND_FOREST_REGISTER,
    SILVER_LAND_INDIVIDUAL_PRICE, SILVER_LAND_OWNERSHIP, SILVER_LAND_RIGHT_REGISTRATION,
    SILVER_LAND_TRANSFER, SILVER_LAND_USE_PLAN, SILVER_LAND_USE_ZONE_CODES,
};
use serde_json::json;

use crate::duckdb_parquet_stage::{literal, sql_path, DuckDbParquetStage};
use crate::juso_road_address_silver_export as juso;
use crate::provider_csv;
use crate::silver_handoff_io::{
    already_exported_in, bronze_reader, listed_objects, one_of_path_or_key, open_sink, open_source,
    refuse_existing_outputs, HandoffSink, InputSource, OutputSink, PathOrKey, SeekableSource,
};
use foundation_shared_kernel::settings::{self, setting};

/// The version of the rows these exports write.
///
/// Raise it in the change that changes a row any of them writes: the lanes that load them count it,
/// and each its own header and columns, not this module's every byte.
pub const CODE_VERSION: &str = "1";

/// What a handoff of these lanes is named with: Parquet in the table's types, which the release
/// append reads (`release_compare_stage::copy_release`, W138).
const HANDOFF_SUFFIX: &str = ".parquet";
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

/// The ZIP member a lane reads.
#[derive(Clone, Copy)]
enum Member {
    /// The one of this name, where a part in braces is each file's own.
    Named(&'static str),
    /// One its own export knows.
    Known(fn(&str) -> bool),
}

impl Member {
    fn is(self, name: &str) -> bool {
        match self {
            Self::Named(member) => {
                let (start, rest) = member.split_once('{').unwrap_or((member, ""));
                let end = rest.rsplit_once('}').map(|(_, end)| end);
                end.map_or(name == start, |end| {
                    name.starts_with(start) && name.ends_with(end)
                })
            }
            Self::Known(is) => is(name),
        }
    }
}

/// One lane = one source layout bound to one Silver contract.
struct Lane {
    env_prefix: &'static str,
    contract: &'static LakehouseTableContract,
    /// Exact header the provider ships, decoded. A drifted layout must refuse, not shift.
    expected_header: &'static [&'static str],
    /// Contract column for each CSV position; `None` explicitly discards a source field.
    csv_columns: &'static [Option<&'static str>],
    /// The member that is the lane's (the prefix also holds other datasets).
    member: Member,
    /// Which CSV position carries a PNU that must parse, if any.
    pnu_position: Option<usize>,
    /// Defaults to comma; provider-specific separators only change field boundaries.
    delimiter: Option<u8>,
    /// The provider's daily change files, for a lane that lays them on its full ones.
    changes: Option<land_changes::Changes>,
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
    member: Member::Named("AL_D155_{region}_{vintage}.csv"),
    pnu_position: Some(0),
    delimiter: None,
    changes: None,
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
    member: Member::Named("LART_LMISZONE.csv"),
    pnu_position: None,
    delimiter: None,
    changes: None,
};

/// The D151 prefix also carries D150 shapefiles. Their prices are the same years' D151 files'.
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
    member: Member::Named("AL_D151_{region}_{vintage}.csv"),
    pnu_position: Some(0),
    delimiter: None,
    changes: None,
};

const LAND_FOREST_LANE: Lane = Lane {
    env_prefix: "FOUNDATION_PLATFORM_LAND_FOREST",
    contract: &SILVER_LAND_FOREST_REGISTER,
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
    member: Member::Named("AL_D003_{region}_{vintage}.csv"),
    pnu_position: Some(0),
    delimiter: None,
    changes: Some(land_changes::Changes {
        member_prefix: "CH_D003_",
        renamed: Some(("지목명", "지목")),
        ended_when: "false",
        named_by: &[],
    }),
};

const LAND_TRANSFER_LANE: Lane = Lane {
    env_prefix: "FOUNDATION_PLATFORM_LAND_TRANSFER",
    contract: &SILVER_LAND_TRANSFER,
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
    member: Member::Named("AL_D157_{region}_{vintage}.csv"),
    pnu_position: Some(0),
    delimiter: None,
    changes: Some(land_changes::Changes {
        member_prefix: "CH_D157_",
        renamed: None,
        ended_when: "false",
        // The provider ends an event by its own number, without the parcel.
        named_by: &["source_sigungu_code", "transfer_history_seq"],
    }),
};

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
    member: Member::Named("AL_D006_{region}_{vintage}.csv"),
    pnu_position: Some(0),
    delimiter: Some(b'|'),
    changes: Some(land_changes::Changes {
        member_prefix: "CH_D006_",
        renamed: None,
        // The full files hold the rights in force: not a closed one, nor one of a closed ledger.
        ended_when: "closure_kind_code <> '0' OR ledger_kind_code = '8'",
        named_by: &[],
    }),
};

// The monthly AL_D401 CSV; the AL_D400 SHP/DBF siblings and the yearly AL_D161 stay in Bronze.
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
        Some("state_agency_kind_code"),
        Some("state_agency_kind_name"),
        Some("ownership_change_reason_code"),
        Some("ownership_change_reason"),
        Some("ownership_changed_on"),
        Some("co_owner_count"),
        Some("data_reference_date"),
        Some("source_sigungu_code"),
    ],
    member: Member::Named("AL_D401_{region}_{vintage}.csv"),
    pnu_position: Some(0),
    delimiter: None,
    changes: None,
};

/// Exports every parcel's owner rows through the shared handoff transport.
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

/// Runs the D151 per-parcel official land price export.
///
/// # Errors
/// Returns an error when configuration, the source layout, decoding, or publishing fails.
pub async fn run_price() -> anyhow::Result<()> {
    run_lane(&PRICE_LANE).await
}

#[path = "land_changes.rs"]
mod land_changes;
pub use land_changes::KEY_NOT_GIVEN;

// The 부동산중개업 lanes live beside this file; they are lanes of this module.
#[path = "real_estate_broker_lanes.rs"]
mod real_estate_broker_lanes;
pub use real_estate_broker_lanes::{run_real_estate_broker_member, run_real_estate_broker_office};
use real_estate_broker_lanes::{REAL_ESTATE_BROKER_MEMBER_LANE, REAL_ESTATE_BROKER_OFFICE_LANE};

/// What a caller that starts one of these commands as a child needs from it (the Silver refresh): the environment prefix the command reads, the Silver table it writes,
/// and whether a ZIP member is the one it converts. Read from the lanes above, so the caller keeps
/// no second copy of them.
#[derive(Clone, Copy)]
pub struct ExportCommand {
    pub env_prefix: &'static str,
    pub table: &'static str,
    /// What its handoff is named with: the format it writes, which the lane's contract states.
    pub handoff_suffix: &'static str,
    member: Member,
    /// The export reads every member it converts, not the one there may be of a ZIP.
    pub reads_every_member: bool,
    /// Its table keeps what an ended key last was, so the changes are read from the source's first day.
    pub keeps_ended: bool,
    changes: Option<&'static land_changes::Changes>,
}

impl ExportCommand {
    fn of_juso(table: &juso::Table, is: fn(&str) -> bool) -> Self {
        Self {
            env_prefix: table.env_prefix,
            table: table.contract.table_name.as_str(),
            handoff_suffix: juso::HANDOFF_SUFFIX,
            member: Member::Known(is),
            reads_every_member: true,
            keeps_ended: table.keeps_ended,
            changes: None,
        }
    }

    /// Whether the lane's own source holds daily change files the export reads.
    pub const fn reads_changes(&self) -> bool {
        self.changes.is_some()
    }

    /// What a change that ends a row without its key names the row by.
    pub fn named_by(&self) -> &'static [&'static str] {
        self.changes.map_or(&[], |changes| changes.named_by)
    }

    /// The day a ZIP of these members changes, when it is one of the lane's daily change files.
    pub fn change_day(&self, members: &[String]) -> Option<chrono::NaiveDate> {
        self.changes.and_then(|changes| changes.day(members))
    }

    /// Whether the export would convert a ZIP member of this name.
    pub fn converts_member(&self, name: &str) -> bool {
        self.member.is(name)
    }
}

/// The export behind a publisher command name, when it is one of this module's lanes.
pub fn export_command(command: &str) -> Option<ExportCommand> {
    let lane: &'static Lane = match command {
        "export-land-use-plan-silver-handoff" => &PLAN_LANE,
        "export-land-use-zone-code-silver-handoff" => &ZONE_CODE_LANE,
        "export-land-individual-price-silver-handoff" => &PRICE_LANE,
        "export-land-forest-silver-handoff" => &LAND_FOREST_LANE,
        "export-land-transfer-history-silver-handoff" => &LAND_TRANSFER_LANE,
        "export-land-right-registration-silver-handoff" => &LAND_RIGHT_LANE,
        "export-land-ownership-silver-handoff" => &LAND_OWNERSHIP_LANE,
        "export-real-estate-broker-office-silver-handoff" => &REAL_ESTATE_BROKER_OFFICE_LANE,
        "export-real-estate-broker-member-silver-handoff" => &REAL_ESTATE_BROKER_MEMBER_LANE,
        // The 용도지역지구 layers are shapefiles, not CSV: their own export, same environment
        // names and summary, so the Silver refresh runs them as it runs these.
        "export-land-use-zone-area-silver-handoff" => {
            return Some(ExportCommand {
                env_prefix: crate::land_use_zone_area_silver_export::ENV_PREFIX,
                table: lakehouse_domain::SILVER_REGULATION_ZONE.table_name.as_str(),
                handoff_suffix: crate::land_use_zone_area_silver_export::HANDOFF_SUFFIX,
                member: Member::Known(crate::land_use_zone_area_silver_export::converts_member),
                reads_every_member: false,
                keeps_ended: false,
                changes: None,
            })
        }
        // The two tables of 도로명주소 한글, each a file a 시도 in one national ZIP: their own export, same
        // environment names and summary.
        "export-juso-road-address-silver-handoff" => {
            return Some(ExportCommand::of_juso(&juso::ROAD_ADDRESS, |name| {
                juso::ROAD_ADDRESS.converts_member(name)
            }))
        }
        "export-juso-related-lot-silver-handoff" => {
            return Some(ExportCommand::of_juso(&juso::RELATED_LOT, |name| {
                juso::RELATED_LOT.converts_member(name)
            }))
        }
        other => of_folders()
            .iter()
            .find(|(export, _)| *export == other)
            .map(|(_, lane)| lane)?,
    };
    Some(ExportCommand {
        env_prefix: lane.env_prefix,
        table: lane.contract.table_name.as_str(),
        handoff_suffix: HANDOFF_SUFFIX,
        member: lane.member,
        reads_every_member: false,
        keeps_ended: false,
        changes: lane.changes.as_ref(),
    })
}

/// The lanes of the folders whose files have a header, each by its export.
fn of_folders() -> &'static [(&'static str, Lane)] {
    static LANES: OnceLock<Vec<(&'static str, Lane)>> = OnceLock::new();
    LANES.get_or_init(|| {
        let lanes = FOLDER_LANES.iter().filter(|lane| !lane.header.is_empty());
        lanes.map(|lane| (lane.export, of_folder(lane))).collect()
    })
}

fn of_folder(lane: &FolderLane) -> Lane {
    Lane {
        env_prefix: lane.env_prefix,
        contract: lane.table,
        expected_header: lane.header,
        csv_columns: lane.columns,
        member: Member::Named(lane.member),
        pnu_position: lane
            .columns
            .iter()
            .position(|column| *column == Some("pnu")),
        delimiter: lane.delimiter.bytes().next(),
        changes: lane.changes.as_ref().map(|changes| land_changes::Changes {
            member_prefix: changes.member_prefix,
            renamed: changes.renamed,
            ended_when: changes.ended_when,
            named_by: changes.named_by,
        }),
    }
}

/// Runs the export `export` of a folder's lane.
///
/// # Errors
/// No folder has it; or as the other exports here: header drift, ambiguous members and failed IO.
pub async fn run_folder(export: &str) -> anyhow::Result<()> {
    let mut lanes = of_folders().iter();
    let (_, lane) = lanes
        .find(|(of, _)| *of == export)
        .with_context(|| format!("no folder's lane is exported by {export}"))?;
    run_lane(lane).await
}

async fn run_lane(lane: &'static Lane) -> anyhow::Result<()> {
    let (config, changes) = ExportConfig::from_env(lane)?;

    // The handoff lives in the work store (W140): the run that wrote it reads it back, inside AWS.
    let work = match &config.output {
        OutputSink::R2Object(_) => Some(
            R2ObjectStorage::work_store(&WorkStoreSettings::from_env()?)
                .await
                .context("failed to configure the work store for the handoff")?,
        ),
        OutputSink::LocalPath(_) => None,
    };
    if let Some(work) = &work {
        if already_exported_in(&config.output, work).await? {
            write_already_present_summary(&config, lane)?;
            tracing::info!(
                output = %config.output.describe(),
                table = lane.contract.table_name.as_str(),
                "land-use Silver handoff already exists; nothing to do"
            );
            return Ok(());
        }
    }

    let report = if changes.is_empty() {
        export_handoff(&config, lane, work.as_ref()).await?
    } else {
        export_changes(&config, changes, lane, work.as_ref()).await?
    };
    tracing::info!(
        input_row_count = report.input_row_count,
        output_row_count = report.output_row_count,
        rejected_row_count = report.rejected_row_count,
        output_bytes = report.output_bytes,
        elapsed_milliseconds = report.elapsed_milliseconds,
        input = %config.input.describe(),
        output = %config.output.describe(),
        table = lane.contract.table_name.as_str(),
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
    /// The run's configuration, and the daily change files it reads instead of one full file, oldest first; the last
    /// of them is then its `input`.
    fn from_env(lane: &Lane) -> anyhow::Result<(Self, Vec<InputSource>)> {
        let prefix = lane.env_prefix;
        let name = |suffix: &str| format!("{prefix}_{suffix}");
        let given = settings::load_args(
            [
                "INPUT_PATH",
                "INPUT_OBJECT_KEY",
                "CHANGE_LIST_PATH",
                "OUTPUT_PATH",
                "OUTPUT_OBJECT_KEY",
                "SOURCE_SNAPSHOT_ID",
                "SUMMARY_PATH",
            ]
            .map(|suffix| setting(&name(suffix))),
        )?;
        let changes: Vec<InputSource> = given
            .optional(&name("CHANGE_LIST_PATH"))
            .map(|list| listed_objects(Path::new(&list)))
            .transpose()?
            .unwrap_or_default();
        let input = match changes.last() {
            Some(last) => last.clone(),
            None => {
                match one_of_path_or_key(&given, &name("INPUT_PATH"), &name("INPUT_OBJECT_KEY"))? {
                    PathOrKey::Path(path) => InputSource::LocalPath(path),
                    PathOrKey::Key(key) => InputSource::R2Object(key),
                }
            }
        };
        let output = one_of_path_or_key(&given, &name("OUTPUT_PATH"), &name("OUTPUT_OBJECT_KEY"))?;
        let config = Self {
            input,
            output: match output {
                PathOrKey::Path(path) => OutputSink::LocalPath(path),
                PathOrKey::Key(key) => OutputSink::R2Object(key),
            },
            summary_path: given.optional(&name("SUMMARY_PATH")).map(PathBuf::from),
            source_snapshot_id: given.required(&name("SOURCE_SNAPSHOT_ID"))?,
        };
        Ok((config, changes))
    }

    /// Derived, never passed: the key this run opened is the identity the
    /// re-run guard compares.
    fn source_record_id(&self) -> String {
        record_id(&self.input)
    }
}

fn record_id(input: &InputSource) -> String {
    match input {
        InputSource::R2Object(key) => key.clone(),
        InputSource::LocalPath(path) => path.display().to_string(),
    }
}

/// [`export_handoff`] over a lane's daily change files.
async fn export_changes(
    config: &ExportConfig,
    changes: Vec<InputSource>,
    lane: &'static Lane,
    work: Option<&R2ObjectStorage>,
) -> anyhow::Result<ExportReport> {
    refuse_existing_outputs(&config.output, config.summary_path.as_deref())?;
    let reader = if changes.iter().any(InputSource::is_r2) {
        Some(bronze_reader()?)
    } else {
        None
    };
    let mut sources = Vec::with_capacity(changes.len());
    for input in &changes {
        sources.push((record_id(input), open_source(input, reader.as_ref()).await?));
    }
    let sink = open_sink(&config.output, work).await?;
    let owned = config.clone();
    let report =
        tokio::task::spawn_blocking(move || land_changes::convert(sources, sink, &owned, lane))
            .await
            .context("failed to join the land changes conversion")??;
    if let Some(summary_path) = &config.summary_path {
        write_summary(summary_path, config, lane, &report)?;
    }
    Ok(report)
}

async fn export_handoff(
    config: &ExportConfig,
    lane: &'static Lane,
    work: Option<&R2ObjectStorage>,
) -> anyhow::Result<ExportReport> {
    refuse_existing_outputs(&config.output, config.summary_path.as_deref())?;

    let reader = if config.input.is_r2() {
        Some(bronze_reader()?)
    } else {
        None
    };
    let source = open_source(&config.input, reader.as_ref()).await?;
    let sink = open_sink(&config.output, work).await?;

    let owned = config.clone();
    // Both R2 handles block their calling thread by design; a Tokio worker must not be
    // blocked that way, so the conversion runs on the blocking pool.
    tokio::task::spawn_blocking(move || convert(source, sink, &owned, lane))
        .await
        .context("failed to join the land-use Silver handoff conversion")?
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct ExportReport {
    dataset_name: String,
    input_row_count: u64,
    output_row_count: u64,
    rejected_row_count: u64,
    rejected_row_reasons: BTreeMap<String, u64>,
    unread_values: BTreeMap<String, Cells>,
    output_bytes: u64,
    elapsed_milliseconds: u128,
    transcode_milliseconds: u128,
}

fn convert(
    source: SeekableSource,
    sink: HandoffSink,
    config: &ExportConfig,
    lane: &'static Lane,
) -> anyhow::Result<ExportReport> {
    let started = Instant::now();
    ensure!(
        config.output.describe().ends_with(HANDOFF_SUFFIX),
        "a land-use handoff is Parquet ({HANDOFF_SUFFIX}), not {}",
        config.output.describe()
    );
    // The member, made UTF-8 by `encoding_rs` (`provider_csv` says why not `DuckDB`'s encodings
    // extension), is the one file the export lands on the stage's disk; `DuckDB` reads it on
    // every thread the engine has (W138).
    let stage = DuckDbParquetStage::open(&std::env::temp_dir())?;
    let member_utf8 = stage.directory().join("member.csv");
    let dataset_name = member_as_utf8(
        &stage,
        source,
        &member_utf8,
        |name| lane.member.is(name),
        lane.expected_header,
        lane,
    )?;
    let transcode_milliseconds = started.elapsed().as_millis();

    let handoff = stage.directory().join("handoff.parquet");
    let mapped = map_member(&stage, &member_utf8, &handoff, config, lane)?;
    fs::remove_file(&member_utf8).context("failed to remove the UTF-8 member")?;
    let output_bytes = write_handoff(&handoff, sink)?;
    drop(stage);

    let report = ExportReport {
        dataset_name,
        input_row_count: mapped.input_row_count,
        output_row_count: mapped.output_row_count,
        rejected_row_count: mapped.rejected_row_count,
        rejected_row_reasons: mapped.rejected_row_reasons,
        unread_values: mapped.unread_values,
        output_bytes,
        elapsed_milliseconds: started.elapsed().as_millis(),
        transcode_milliseconds,
    };
    if let Some(summary_path) = &config.summary_path {
        write_summary(summary_path, config, lane, &report)?;
    }
    Ok(report)
}

/// Writes the one member of the ZIP that `matches` to `path` as UTF-8, refused unless its header is `header`; its name.
fn member_as_utf8(
    stage: &DuckDbParquetStage,
    source: SeekableSource,
    path: &Path,
    matches: impl Fn(&str) -> bool,
    expected_header: &[&str],
    lane: &Lane,
) -> anyhow::Result<String> {
    let mut archive =
        zip::ZipArchive::new(source).context("failed to open the land-use ZIP archive")?;
    let member_index = select_member(&mut archive, matches, lane)?;
    let mut member = archive
        .by_index(member_index)
        .context("failed to open the selected ZIP member")?;
    let name = member
        .name()
        .context("failed to decode the selected ZIP member name")?
        .into_owned();
    let mut file =
        std::io::BufWriter::new(fs::File::create(path).context("failed to make the UTF-8 member")?);
    provider_csv::transcode_lossy(&mut member, encoding_rs::EUC_KR, &mut file)?;
    file.flush().context("failed to write the UTF-8 member")?;
    let header = provider_csv::first_record(
        stage.connection(),
        path,
        lane.delimiter.unwrap_or(b','),
        READ_WIDTH,
    )?
    .context("the CSV member is empty")?;
    if header != expected_header {
        bail!(
            "the CSV header is not the layout this lane maps (table {}): got {:?}",
            lane.contract.table_name,
            header
        );
    }
    Ok(name)
}

/// Copies the finished handoff out of the stage; its bytes.
fn write_handoff(handoff: &Path, mut sink: HandoffSink) -> anyhow::Result<u64> {
    let mut written = fs::File::open(handoff).context("failed to open the Parquet handoff")?;
    std::io::copy(&mut written, &mut sink).context("failed to write the Parquet handoff")?;
    sink.finish()
}

fn select_member(
    archive: &mut zip::ZipArchive<SeekableSource>,
    matches_member: impl Fn(&str) -> bool,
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
        if matches_member(&name) {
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

struct MappedReport {
    input_row_count: u64,
    output_row_count: u64,
    rejected_row_count: u64,
    rejected_row_reasons: BTreeMap<String, u64>,
    unread_values: BTreeMap<String, Cells>,
}

/// Maps the records of `member_utf8` past its header onto the lane's contract and writes the rows
/// that pass to `handoff` as Parquet, in one `SELECT` (`mapping_select`): every record once,
/// with the first reason it is refused for, into a file beside the handoff, whose passing rows are
/// the handoff and whose reasons are counted.
fn map_member(
    stage: &DuckDbParquetStage,
    member_utf8: &Path,
    handoff: &Path,
    config: &ExportConfig,
    lane: &Lane,
) -> anyhow::Result<MappedReport> {
    let ingested_at_utc = Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let records = provider_csv::read_csv_after_header(
        member_utf8,
        lane.delimiter.unwrap_or(b','),
        READ_WIDTH,
    )?;
    let select = mapping_select(
        lane,
        &records,
        &config.source_record_id(),
        &config.source_snapshot_id,
        &ingested_at_utc,
        "",
    )?;
    let mapped = handoff.with_extension("mapped.parquet");
    let connection = stage.connection();
    connection
        .execute_batch(&format!(
            "COPY ({select}) TO '{}' (FORMAT parquet, COMPRESSION zstd)",
            sql_path(&mapped)?
        ))
        .with_context(|| {
            format!(
                "DuckDB failed to map the member onto {}",
                lane.contract.table_name
            )
        })?;
    connection
        .execute_batch(&format!(
            "COPY (SELECT * EXCLUDE ({REASON}, {UNREAD}) FROM read_parquet('{mapped}') WHERE {REASON} IS NULL) \
             TO '{}' (FORMAT parquet, COMPRESSION zstd)",
            sql_path(handoff)?,
            mapped = sql_path(&mapped)?,
        ))
        .context("DuckDB failed to write the Parquet handoff")?;
    let mut statement = connection.prepare(&format!(
        "SELECT {REASON}, count(*) FROM read_parquet('{}') GROUP BY {REASON}",
        sql_path(&mapped)?
    ))?;
    let mut report = MappedReport {
        input_row_count: 0,
        output_row_count: 0,
        rejected_row_count: 0,
        rejected_row_reasons: BTreeMap::new(),
        unread_values: cells_of(
            connection,
            lane,
            &format!(
                "read_parquet('{}') WHERE {REASON} IS NULL",
                sql_path(&mapped)?
            ),
        )?,
    };
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let reason: Option<String> = row.get(0)?;
        let count = u64::try_from(row.get::<_, i64>(1)?)?;
        report.input_row_count += count;
        match reason {
            None => report.output_row_count += count,
            Some(reason) => {
                report.rejected_row_count += count;
                report.rejected_row_reasons.insert(reason, count);
            }
        }
    }
    drop(rows);
    drop(statement);
    fs::remove_file(&mapped).context("failed to remove the mapped records")?;
    Ok(report)
}

/// The column a mapped record carries its refusal in (`NULL` for a row the handoff holds).
const REASON: &str = "refused_for";
/// The column a mapped record names its cells in that hold no number and were left empty ([`leaves_empty`]).
const UNREAD: &str = "unread_in";

/// Whether a cell of `column` that is no number is left empty rather than its row refused: the table can do
/// without the number, and the row holds the rest of what the provider says of the parcel.
fn leaves_empty(contract: &LakehouseTableContract, column: &LakehouseColumn) -> bool {
    matches!(column.logical_type, "int" | "long" | "double")
        && !column.required
        && !keyed(contract, column.name)
}

/// Of each column [`leaves_empty`] names, the cells `rows` (mapped records) hold written and those left empty.
fn cells_of(
    connection: &duckdb::Connection,
    lane: &Lane,
    rows: &str,
) -> anyhow::Result<BTreeMap<String, Cells>> {
    let columns: Vec<&str> = lane
        .contract
        .columns
        .iter()
        .filter(|column| {
            lane.csv_columns.contains(&Some(column.name)) && leaves_empty(lane.contract, column)
        })
        .map(|column| column.name)
        .collect();
    let mut cells = BTreeMap::new();
    for name in columns {
        let (read, unread): (i64, i64) = connection.query_row(
            &format!("SELECT count({name}), count(*) FILTER (list_contains({UNREAD}, '{name}')) FROM {rows}"),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let unread = u64::try_from(unread)?;
        cells.insert(
            name.to_owned(),
            Cells {
                written: u64::try_from(read)? + unread,
                unread,
            },
        );
    }
    Ok(cells)
}

/// The cell names [`provider_csv::read_csv`] gives a record.
fn cell(position: usize) -> String {
    format!("c{position:03}")
}

/// Whether `column` is part of the key `contract` keeps versions of.
fn keyed(contract: &LakehouseTableContract, column: &str) -> bool {
    contract
        .current_row_latest()
        .is_some_and(|latest| latest.key.contains(&column))
}

fn trimmed(position: usize) -> String {
    format!("t{position:03}")
}

/// The `SELECT` that maps every record of `records` (a [`provider_csv::read_csv_after_header`])
/// onto the lane's contract: its columns, the lineage columns, [`UNREAD`] and [`REASON`], the first reason
/// it is refused for, in the order the record-at-a-time export checked them: a cell `encoding_rs`
/// could not decode (U+FFFD), a record of another width, the PNU, then each column in CSV order.
/// `carried` are columns of `records` the rows keep beside them (`, name…`).
fn mapping_select(
    lane: &Lane,
    records: &str,
    source_record_id: &str,
    source_snapshot_id: &str,
    ingested_at_utc: &str,
    carried: &str,
) -> anyhow::Result<String> {
    let all: Vec<String> = (0..READ_WIDTH).map(cell).collect();
    let mut reasons = vec![
        format!(
            "CASE WHEN contains(concat_ws('', {}), chr(65533)) THEN 'field_encoding' END",
            all.join(", ")
        ),
        format!(
            "CASE WHEN width <> {count} THEN 'field_count_' || width END",
            count = lane.csv_columns.len()
        ),
    ];
    let mut trims = std::collections::BTreeSet::new();
    if let Some(position) = lane.pnu_position {
        trims.insert(position);
        let pnu = trimmed(position);
        reasons.push(format!(
            "CASE WHEN is_pnu({pnu}) THEN NULL \
             WHEN strlen({pnu}) <> 19 THEN 'pnu_length_' || strlen({pnu}) \
             WHEN NOT regexp_full_match({pnu}, '[0-9]{{19}}') THEN 'pnu_non_digit' \
             ELSE 'pnu_daejang_digit_' || substr({pnu}, 11, 1) END"
        ));
    }
    let mut values = Vec::new();
    let mut unread = Vec::new();
    for (position, name) in lane.csv_columns.iter().enumerate() {
        let Some(name) = name else { continue };
        let column = lane
            .contract
            .columns
            .iter()
            .find(|column| column.name == *name)
            .with_context(|| format!("CSV column {name} is missing from the Silver contract"))?;
        let (raw, text) = (cell(position), trimmed(position));
        if column.name == "right_serial_no" {
            reasons.push(format!(
                "CASE WHEN {raw} = '' THEN 'blank_right_serial_no' \
                 WHEN NOT regexp_full_match({raw}, '[0-9]+') THEN 'invalid_right_serial_no' END"
            ));
            values.push(format!("{raw} AS {name}"));
            continue;
        }
        if VERBATIM_COLUMNS.contains(&column.name) {
            // Registered names and ratios are facts, including whitespace.
            values.push(format!("nullif({raw}, '') AS {name}"));
            continue;
        }
        trims.insert(position);
        if column.name == "base_month" && keyed(lane.contract, column.name) {
            // The provider's yearly files write January `01` and its monthly ones `1`: one key.
            let month = format!("TRY_CAST({text} AS INTEGER)");
            reasons.push(format!(
                "CASE WHEN {text} = '' THEN 'blank_{name}' \
                 WHEN NOT coalesce({month} BETWEEN 1 AND 12, false) THEN 'invalid_{name}' END"
            ));
            values.push(format!("CAST({month} AS VARCHAR) AS {name}"));
            continue;
        }
        if column.required {
            reasons.push(format!("CASE WHEN {text} = '' THEN 'blank_{name}' END"));
        }
        let valid = match column.logical_type {
            "int" if column.name == "co_owner_count" => Some((
                "INTEGER",
                format!(
                    "regexp_full_match({text}, '[+-]?[0-9]+') AND TRY_CAST({text} AS INTEGER) >= 0"
                ),
            )),
            "int" => Some((
                "INTEGER",
                format!("regexp_full_match({text}, '[+-]?[0-9]+') AND TRY_CAST({text} AS INTEGER) IS NOT NULL"),
            )),
            "long" => Some((
                "BIGINT",
                format!("regexp_full_match({text}, '[+-]?[0-9]+') AND TRY_CAST({text} AS BIGINT) IS NOT NULL"),
            )),
            "double" => Some((
                "DOUBLE",
                format!(
                    "regexp_full_match({text}, '[+-]?([0-9]+[.]?[0-9]*|[.][0-9]+)([eE][+-]?[0-9]+)?') \
                     AND isfinite(TRY_CAST({text} AS DOUBLE)){}",
                    // An area the provider writes 0 for stays 0: what it means is said where it is read.
                    if column.name == "area_m2" {
                        format!(" AND TRY_CAST({text} AS DOUBLE) >= 0")
                    } else {
                        String::new()
                    }
                ),
            )),
            _ => None,
        };
        let Some((read, valid)) = valid else {
            values.push(format!("nullif({text}, '') AS {name}"));
            continue;
        };
        let invalid = format!("{text} <> '' AND NOT coalesce({valid}, false)");
        let value = format!("TRY_CAST(nullif({text}, '') AS {read})");
        if leaves_empty(lane.contract, column) {
            unread.push(format!("CASE WHEN {invalid} THEN '{name}' END"));
            values.push(format!(
                "CASE WHEN {invalid} THEN NULL ELSE {value} END AS {name}"
            ));
        } else {
            reasons.push(format!("CASE WHEN {invalid} THEN 'invalid_{name}' END"));
            values.push(format!("{value} AS {name}"));
        }
    }
    let width = all
        .iter()
        .map(|cell| format!("({cell} IS NULL)::INTEGER"))
        .collect::<Vec<_>>()
        .join(" + ");
    let trims = trims
        .iter()
        .map(|&position| {
            format!(
                "{} AS {}",
                provider_csv::unicode_trim(&cell(position)),
                trimmed(position)
            )
        })
        .collect::<Vec<_>>();
    Ok(format!(
        "SELECT coalesce({reasons}) AS {REASON}, CAST([{unread}] AS VARCHAR[]) AS {UNREAD}, {values}, {record} AS source_record_id, \
         {snapshot} AS source_snapshot_id, TIMESTAMP '{ingested_at_utc}' AS ingested_at_utc{carried} \
         FROM (SELECT *, {trims}{comma}{READ_WIDTH} - ({width}) AS width FROM {records})",
        reasons = reasons.join(", "),
        unread = unread.join(", "),
        values = values.join(", "),
        record = literal(source_record_id),
        snapshot = literal(source_snapshot_id),
        trims = trims.join(", "),
        comma = if trims.is_empty() { "" } else { ", " },
    ))
}

/// Registered names and ratios: kept as written, whitespace included.
const VERBATIM_COLUMNS: [&str; 6] = [
    "building_name",
    "dong_name",
    "floor_name",
    "ho_name",
    "room_name",
    "right_ratio",
];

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
        UNREAD_VALUES: report.unread_values,
        // The part before `DuckDB` (inflating the member and making it UTF-8, one core) apart.
        "performance": {
            "elapsed_milliseconds": report.elapsed_milliseconds,
            "transcode_milliseconds": report.transcode_milliseconds,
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

/// A Parquet handoff's rows as JSON Lines, one object a row, for the tests to read as they read the
/// gzip JSON Lines before W138.
#[cfg(test)]
fn handoff_body(path: &Path) -> anyhow::Result<String> {
    let connection = duckdb::Connection::open_in_memory()?;
    let mut statement = connection.prepare(&format!(
        "SELECT CAST(to_json(h) AS VARCHAR) FROM read_parquet('{}') h",
        sql_path(path)?
    ))?;
    let lines = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(lines.iter().map(|line| format!("{line}\n")).collect())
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
            &LAND_FOREST_LANE,
            &LAND_TRANSFER_LANE,
        ]
        .into_iter()
        .chain(of_folders().iter().map(|(_, lane)| lane))
        {
            assert_eq!(lane.expected_header.len(), lane.csv_columns.len());
            let mapped: Vec<&str> = lane
                .csv_columns
                .iter()
                .copied()
                .flatten()
                .chain(LINEAGE_COLUMNS)
                .collect();
            // A removal marker's column and how often the source holds a row are written by the
            // release compare, never by the source; the export leaves them out and the load reads
            // them as null.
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
                .filter(|name| *name != crate::release_compare_stage::TIMES_COLUMN)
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
    fn plan_rows_become_contract_shaped_parquet_and_the_adjacent_row_is_refused_with_a_name() {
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
        let out_path = temp.join("plan.parquet");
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
            .block_on(export_handoff(&config, &PLAN_LANE, None))
            .expect("export");

        assert_eq!(report.input_row_count, 2);
        assert_eq!(report.output_row_count, 1);
        assert_eq!(report.rejected_row_count, 1);
        assert_eq!(report.rejected_row_reasons.get("pnu_length_17"), Some(&1));

        let body = handoff_body(&out_path).expect("handoff body");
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
            output: OutputSink::LocalPath(temp.join("out.parquet")),
            summary_path: None,
            source_snapshot_id: "iceberg:test".to_owned(),
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let error = runtime
            .block_on(export_handoff(&config, &PLAN_LANE, None))
            .expect_err("a drifted header must refuse");
        assert!(error.to_string().contains("layout"), "{error}");

        fs::remove_dir_all(&temp).expect("cleanup");
    }

    /// The provider writes January `01` in a yearly file and `1` in a monthly one: the price's key
    /// holds one of them, and no month that is none.
    #[test]
    fn a_price_month_has_one_spelling() -> anyhow::Result<()> {
        let config = ExportConfig {
            input: InputSource::LocalPath("unread.zip".into()),
            output: OutputSink::LocalPath("unwritten.parquet".into()),
            summary_path: None,
            source_snapshot_id: "vworldkr-land-individual-price:20991231".to_owned(),
        };
        let cells = (0..READ_WIDTH)
            .map(|position| {
                let value = match PRICE_LANE.csv_columns.get(position) {
                    Some(Some("pnu")) => "'9999900000100010000'",
                    Some(Some("base_month")) => "month",
                    Some(_) => "'1'",
                    None => "NULL",
                };
                format!("{value} AS {}", cell(position))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let records =
            format!("(SELECT {cells} FROM (VALUES ('01'), ('1'), ('07'), ('13'), ('')) v(month))");
        let mapped = mapping_select(
            &PRICE_LANE,
            &records,
            &config.source_record_id(),
            &config.source_snapshot_id,
            "2099-01-01",
            "",
        )?;
        let root = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(root.path())?;
        let found: String = stage.connection().query_row(
            &format!(
                "SELECT string_agg(coalesce({REASON}, base_month), ' ' ORDER BY {REASON}, base_month) \
                 FROM ({mapped})"
            ),
            [],
            |row| row.get(0),
        )?;
        assert_eq!(found, "blank_base_month invalid_base_month 1 1 7");
        Ok(())
    }

    /// The mapping `SELECT` trims what Rust's `str::trim` trimmed (an ideographic space included)
    /// and refuses a record of another width by its width, as the record-at-a-time export did.
    #[test]
    fn the_sql_mapping_trims_unicode_space_and_refuses_another_width_by_its_count() {
        let row = "9999938029104450003,9999938029,세종특별자치시 금남면 도암리,1,토지대장,445-3,1380000,3,접함,UEA110,농업진흥구역,2026-06-04,2026-06-06,99999,";
        let temp = std::env::temp_dir().join(format!("land-use-sql-{}", Uuid::new_v4()));
        fs::create_dir_all(&temp).expect("temp dir");
        let zip_path = temp.join("plan.zip");
        fs::write(
            &zip_path,
            plan_zip(&[
                &row.replace("UEA110", "\u{3000}UEA111 "),
                &format!("{row},extra"),
                &row.replace(",접함,", ","),
            ]),
        )
        .expect("fixture zip");
        let out_path = temp.join("plan.parquet");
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
            .block_on(export_handoff(&config, &PLAN_LANE, None))
            .expect("export");
        assert_eq!((report.input_row_count, report.output_row_count), (3, 1));
        assert_eq!(report.rejected_row_reasons.get("field_count_16"), Some(&1));
        assert_eq!(report.rejected_row_reasons.get("field_count_14"), Some(&1));
        let body = handoff_body(&out_path).expect("handoff body");
        let row: serde_json::Value = serde_json::from_str(body.trim()).expect("row json");
        assert_eq!(row["zone_code"], "UEA111");
        assert_eq!(row["remark"], serde_json::Value::Null);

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
        let out_path = temp.join("plan.parquet");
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
            .block_on(export_handoff(&config, &PLAN_LANE, None))
            .expect("export");

        assert_eq!(report.input_row_count, 3);
        assert_eq!(report.output_row_count, 2);
        assert_eq!(report.rejected_row_count, 1);
        assert_eq!(report.rejected_row_reasons.get("field_encoding"), Some(&1));
        let body = handoff_body(&out_path).expect("handoff body");
        assert!(!body.contains(char::REPLACEMENT_CHARACTER));
        assert_eq!(body.lines().count(), 2);

        fs::remove_dir_all(&temp).expect("cleanup");
    }
}
