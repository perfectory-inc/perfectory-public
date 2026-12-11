//! sqlx `PgRow` ↔ Catalog domain entity 변환 + 공통 sqlx 에러 매핑.
//!
//! `repository` 와 `unit_of_work` 가 공유한다 — wire format 검증/변환 SSOT 는 도메인의
//! `IndustrialComplexKind::from_wire` / `ParcelKind::from_wire` 가 담당.

use catalog_domain::{
    Blueprint, BlueprintKind, CatalogError, ComplexNotice, DigitalTwinAsset, DigitalTwinAssetKind,
    FileAsset, FileAssetVisibility, IndustrialComplex, IndustrialComplexDevelopmentStage,
    IndustrialComplexKind, IndustrialComplexLotSalesStatus, IndustrialComplexStatus,
    IndustryAssignmentKind, IndustryCodeSystem, IndustryGroup, IndustryGroupMember, NoticeType,
    ParcelIndustryAssignment, SpatialLayer, SpatialLayerKind,
};
use chrono::{DateTime, Utc};
use foundation_shared_kernel::ids::{
    BlueprintId, BuildingId, ComplexId, DigitalTwinAssetId, FileAssetId, IndustryAssignmentId,
    IndustryGroupId, NoticeId, ParcelId, SourceRecordId, SpatialLayerId,
};
use foundation_shared_kernel::ObjectKey;
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

/// Every `catalog.industrial_complex` column [`row_to_complex`] reads, as a SQL projection list.
///
/// Nine `SELECT`/`RETURNING` clauses across three modules used to spell this list out, and all nine
/// were identical — which is what made them a defect rather than nine choices. Widening the row
/// would have had to touch every one, and a column reaching the reader but not one of the nine
/// fails at runtime with a missing-column error, not at compile time. The list lives beside its only
/// consumer because the reader is what decides which columns a canonical complex needs.
/// `development_progress_percent` is projected as text, not as a number. The column is
/// `numeric(5,2)` and this workspace has adopted no decimal type, so the alternative would be an
/// `f64` that cannot hold `59.9` — a progress figure republished as one nobody stated. Postgres
/// renders the exact decimal and the row carries that text unchanged.
pub const INDUSTRIAL_COMPLEX_COLUMNS: &str = "id, official_complex_code, \
     name, kind, primary_bjdong_code, area_m2, status, sido_code, sigungu_code, address_text, \
     management_agency_name, developer_name, designated_date, construction_start_date, \
     completion_date, development_progress_percent::text AS development_progress_percent, \
     lot_sales_status, business_period_raw, business_period_start_month, \
     business_period_end_month, designation_basis_law_raw, development_method_raw, \
     development_purpose_raw, invited_industries_raw, kind_raw, status_raw, lot_sales_status_raw, \
     development_stage, \
     created_at, updated_at, archived_at, version";

pub fn row_to_complex(row: &PgRow) -> Result<IndustrialComplex, CatalogError> {
    let kind_code: String = row.try_get("kind").map_err(map_sqlx)?;
    let kind = IndustrialComplexKind::from_wire(&kind_code)
        .map_err(|e| CatalogError::Infrastructure(e.to_string()))?;
    let area_i64: i64 = row.try_get("area_m2").map_err(map_sqlx)?;
    let area = i64_to_u64(area_i64)?;
    // A stored status outside the domain is a corrupted row, not a missing value, so it fails the
    // read rather than being folded into `None`.
    let status = row
        .try_get::<Option<String>, _>("status")
        .map_err(map_sqlx)?
        .map(|raw| IndustrialComplexStatus::from_wire(raw.as_str()))
        .transpose()
        .map_err(|error| CatalogError::Infrastructure(error.to_string()))?;
    // Same rule as `status`: a stored value outside the domain is a corrupted row, and folding it
    // into `None` would report a broken write as a source that said nothing.
    let lot_sales_status = row
        .try_get::<Option<String>, _>("lot_sales_status")
        .map_err(map_sqlx)?
        .map(|raw| IndustrialComplexLotSalesStatus::from_wire(raw.as_str()))
        .transpose()
        .map_err(|error| CatalogError::Infrastructure(error.to_string()))?;
    let development_stage = row
        .try_get::<Option<String>, _>("development_stage")
        .map_err(map_sqlx)?
        .map(|raw| IndustrialComplexDevelopmentStage::from_wire(raw.as_str()))
        .transpose()
        .map_err(|error| CatalogError::Infrastructure(error.to_string()))?;
    Ok(IndustrialComplex {
        id: ComplexId::new(row.try_get::<Uuid, _>("id").map_err(map_sqlx)?),
        official_complex_code: row.try_get("official_complex_code").map_err(map_sqlx)?,
        name: row.try_get("name").map_err(map_sqlx)?,
        kind,
        primary_bjdong_code: row.try_get("primary_bjdong_code").map_err(map_sqlx)?,
        area_m2: area,
        status,
        sido_code: row.try_get("sido_code").map_err(map_sqlx)?,
        sigungu_code: row.try_get("sigungu_code").map_err(map_sqlx)?,
        address_text: row.try_get("address_text").map_err(map_sqlx)?,
        management_agency_name: row.try_get("management_agency_name").map_err(map_sqlx)?,
        developer_name: row.try_get("developer_name").map_err(map_sqlx)?,
        designated_date: row.try_get("designated_date").map_err(map_sqlx)?,
        construction_start_date: row.try_get("construction_start_date").map_err(map_sqlx)?,
        completion_date: row.try_get("completion_date").map_err(map_sqlx)?,
        development_progress_percent: row
            .try_get("development_progress_percent")
            .map_err(map_sqlx)?,
        lot_sales_status,
        business_period_raw: row.try_get("business_period_raw").map_err(map_sqlx)?,
        business_period_start_month: row
            .try_get("business_period_start_month")
            .map_err(map_sqlx)?,
        business_period_end_month: row.try_get("business_period_end_month").map_err(map_sqlx)?,
        designation_basis_law_raw: row.try_get("designation_basis_law_raw").map_err(map_sqlx)?,
        development_method_raw: row.try_get("development_method_raw").map_err(map_sqlx)?,
        development_purpose_raw: row.try_get("development_purpose_raw").map_err(map_sqlx)?,
        invited_industries_raw: row.try_get("invited_industries_raw").map_err(map_sqlx)?,
        development_stage,
        kind_raw: row.try_get("kind_raw").map_err(map_sqlx)?,
        status_raw: row.try_get("status_raw").map_err(map_sqlx)?,
        lot_sales_status_raw: row.try_get("lot_sales_status_raw").map_err(map_sqlx)?,
        created_at: row
            .try_get::<DateTime<Utc>, _>("created_at")
            .map_err(map_sqlx)?,
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(map_sqlx)?,
        archived_at: row.try_get("archived_at").map_err(map_sqlx)?,
        version: row.try_get("version").map_err(map_sqlx)?,
    })
}

pub fn row_to_file_asset(row: &PgRow) -> Result<FileAsset, CatalogError> {
    let object_key_raw: String = row.try_get("object_key").map_err(map_sqlx)?;
    let object_key = ObjectKey::parse(&object_key_raw)
        .map_err(|e| CatalogError::Infrastructure(e.to_string()))?;
    let visibility_raw: String = row.try_get("visibility").map_err(map_sqlx)?;
    let visibility = FileAssetVisibility::from_wire(&visibility_raw)
        .map_err(|e| CatalogError::Infrastructure(e.to_string()))?;
    let size_i64: i64 = row.try_get("size_bytes").map_err(map_sqlx)?;
    let size_bytes = i64_to_u64(size_i64)?;
    Ok(FileAsset {
        id: FileAssetId::new(row.try_get::<Uuid, _>("id").map_err(map_sqlx)?),
        object_key,
        mime_type: row.try_get("mime_type").map_err(map_sqlx)?,
        size_bytes,
        checksum_sha256: row.try_get("checksum_sha256").map_err(map_sqlx)?,
        title: row.try_get("title").map_err(map_sqlx)?,
        source_record_id: row
            .try_get::<Option<Uuid>, _>("source_record_id")
            .map_err(map_sqlx)?
            .map(SourceRecordId::new),
        visibility,
        created_at: row
            .try_get::<DateTime<Utc>, _>("created_at")
            .map_err(map_sqlx)?,
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(map_sqlx)?,
        version: row.try_get("version").map_err(map_sqlx)?,
    })
}

pub fn row_to_complex_notice(row: &PgRow) -> Result<ComplexNotice, CatalogError> {
    let notice_type_raw: String = row.try_get("notice_type").map_err(map_sqlx)?;
    let notice_type = NoticeType::from_wire(&notice_type_raw)
        .map_err(|e| CatalogError::Infrastructure(e.to_string()))?;
    Ok(ComplexNotice {
        id: NoticeId::new(row.try_get::<Uuid, _>("id").map_err(map_sqlx)?),
        complex_id: ComplexId::new(row.try_get::<Uuid, _>("complex_id").map_err(map_sqlx)?),
        notice_type,
        title: row.try_get("title").map_err(map_sqlx)?,
        summary: row.try_get("summary").map_err(map_sqlx)?,
        published_at: row.try_get("published_at").map_err(map_sqlx)?,
        source_record_id: row
            .try_get::<Option<Uuid>, _>("source_record_id")
            .map_err(map_sqlx)?
            .map(SourceRecordId::new),
        created_at: row
            .try_get::<DateTime<Utc>, _>("created_at")
            .map_err(map_sqlx)?,
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(map_sqlx)?,
        version: row.try_get("version").map_err(map_sqlx)?,
    })
}

pub fn row_to_blueprint(row: &PgRow) -> Result<Blueprint, CatalogError> {
    let kind_raw: String = row.try_get("blueprint_kind").map_err(map_sqlx)?;
    let blueprint_kind = BlueprintKind::from_wire(&kind_raw)
        .map_err(|e| CatalogError::Infrastructure(e.to_string()))?;
    Ok(Blueprint {
        id: BlueprintId::new(row.try_get::<Uuid, _>("id").map_err(map_sqlx)?),
        complex_id: ComplexId::new(row.try_get::<Uuid, _>("complex_id").map_err(map_sqlx)?),
        file_asset_id: FileAssetId::new(row.try_get::<Uuid, _>("file_asset_id").map_err(map_sqlx)?),
        blueprint_kind,
        coordinate_system: row.try_get("coordinate_system").map_err(map_sqlx)?,
        scale: row.try_get("scale").map_err(map_sqlx)?,
        source_record_id: row
            .try_get::<Option<Uuid>, _>("source_record_id")
            .map_err(map_sqlx)?
            .map(SourceRecordId::new),
        created_at: row
            .try_get::<DateTime<Utc>, _>("created_at")
            .map_err(map_sqlx)?,
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(map_sqlx)?,
        version: row.try_get("version").map_err(map_sqlx)?,
    })
}

pub fn row_to_spatial_layer(row: &PgRow) -> Result<SpatialLayer, CatalogError> {
    let kind_raw: String = row.try_get("layer_kind").map_err(map_sqlx)?;
    let layer_kind = SpatialLayerKind::from_wire(&kind_raw)
        .map_err(|e| CatalogError::Infrastructure(e.to_string()))?;
    let geometry_object_key = row
        .try_get::<Option<String>, _>("geometry_object_key")
        .map_err(map_sqlx)?
        .map(|raw| ObjectKey::parse(&raw))
        .transpose()
        .map_err(|e| CatalogError::Infrastructure(e.to_string()))?;
    Ok(SpatialLayer {
        id: SpatialLayerId::new(row.try_get::<Uuid, _>("id").map_err(map_sqlx)?),
        complex_id: ComplexId::new(row.try_get::<Uuid, _>("complex_id").map_err(map_sqlx)?),
        parcel_id: row
            .try_get::<Option<Uuid>, _>("parcel_id")
            .map_err(map_sqlx)?
            .map(ParcelId::new),
        blueprint_id: row
            .try_get::<Option<Uuid>, _>("blueprint_id")
            .map_err(map_sqlx)?
            .map(BlueprintId::new),
        layer_kind,
        geometry_object_key,
        source_record_id: row
            .try_get::<Option<Uuid>, _>("source_record_id")
            .map_err(map_sqlx)?
            .map(SourceRecordId::new),
        created_at: row
            .try_get::<DateTime<Utc>, _>("created_at")
            .map_err(map_sqlx)?,
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(map_sqlx)?,
        version: row.try_get("version").map_err(map_sqlx)?,
    })
}

pub fn row_to_digital_twin_asset(row: &PgRow) -> Result<DigitalTwinAsset, CatalogError> {
    let kind_raw: String = row.try_get("asset_kind").map_err(map_sqlx)?;
    let asset_kind = DigitalTwinAssetKind::from_wire(&kind_raw)
        .map_err(|e| CatalogError::Infrastructure(e.to_string()))?;
    Ok(DigitalTwinAsset {
        id: DigitalTwinAssetId::new(row.try_get::<Uuid, _>("id").map_err(map_sqlx)?),
        complex_id: ComplexId::new(row.try_get::<Uuid, _>("complex_id").map_err(map_sqlx)?),
        parcel_id: row
            .try_get::<Option<Uuid>, _>("parcel_id")
            .map_err(map_sqlx)?
            .map(ParcelId::new),
        building_id: row
            .try_get::<Option<Uuid>, _>("building_id")
            .map_err(map_sqlx)?
            .map(BuildingId::new),
        file_asset_id: FileAssetId::new(row.try_get::<Uuid, _>("file_asset_id").map_err(map_sqlx)?),
        asset_kind,
        coordinate_transform: row.try_get("coordinate_transform").map_err(map_sqlx)?,
        source_record_id: row
            .try_get::<Option<Uuid>, _>("source_record_id")
            .map_err(map_sqlx)?
            .map(SourceRecordId::new),
        created_at: row
            .try_get::<DateTime<Utc>, _>("created_at")
            .map_err(map_sqlx)?,
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(map_sqlx)?,
        version: row.try_get("version").map_err(map_sqlx)?,
    })
}

pub fn row_to_industry_group(row: &PgRow) -> Result<IndustryGroup, CatalogError> {
    Ok(IndustryGroup {
        id: IndustryGroupId::new(row.try_get::<Uuid, _>("id").map_err(map_sqlx)?),
        complex_id: ComplexId::new(row.try_get::<Uuid, _>("complex_id").map_err(map_sqlx)?),
        name: row.try_get("name").map_err(map_sqlx)?,
        description: row.try_get("description").map_err(map_sqlx)?,
        created_at: row
            .try_get::<DateTime<Utc>, _>("created_at")
            .map_err(map_sqlx)?,
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(map_sqlx)?,
        version: row.try_get("version").map_err(map_sqlx)?,
    })
}

pub fn row_to_industry_group_member(row: &PgRow) -> Result<IndustryGroupMember, CatalogError> {
    let code_system_raw: String = row.try_get("industry_code_system").map_err(map_sqlx)?;
    let industry_code_system = IndustryCodeSystem::from_wire(&code_system_raw)
        .map_err(|e| CatalogError::Infrastructure(e.to_string()))?;
    Ok(IndustryGroupMember {
        industry_group_id: IndustryGroupId::new(
            row.try_get::<Uuid, _>("industry_group_id")
                .map_err(map_sqlx)?,
        ),
        industry_code: row.try_get("industry_code").map_err(map_sqlx)?,
        industry_code_system,
    })
}

pub fn row_to_parcel_industry_assignment(
    row: &PgRow,
) -> Result<ParcelIndustryAssignment, CatalogError> {
    let kind_raw: String = row.try_get("assignment_kind").map_err(map_sqlx)?;
    let assignment_kind = IndustryAssignmentKind::from_wire(&kind_raw)
        .map_err(|e| CatalogError::Infrastructure(e.to_string()))?;
    Ok(ParcelIndustryAssignment {
        id: IndustryAssignmentId::new(row.try_get::<Uuid, _>("id").map_err(map_sqlx)?),
        parcel_id: ParcelId::new(row.try_get::<Uuid, _>("parcel_id").map_err(map_sqlx)?),
        industry_group_id: IndustryGroupId::new(
            row.try_get::<Uuid, _>("industry_group_id")
                .map_err(map_sqlx)?,
        ),
        assignment_kind,
        source_record_id: row
            .try_get::<Option<Uuid>, _>("source_record_id")
            .map_err(map_sqlx)?
            .map(SourceRecordId::new),
        updated_at: row
            .try_get::<DateTime<Utc>, _>("updated_at")
            .map_err(map_sqlx)?,
        version: row.try_get("version").map_err(map_sqlx)?,
    })
}

#[allow(clippy::needless_pass_by_value)]
pub fn map_sqlx(e: sqlx::Error) -> CatalogError {
    CatalogError::Infrastructure(e.to_string())
}

pub fn u64_to_i64(value: u64) -> Result<i64, CatalogError> {
    i64::try_from(value).map_err(|_| {
        CatalogError::Infrastructure(format!("area_m2 {value} overflows i64 (Postgres BIGINT)"))
    })
}

fn i64_to_u64(value: i64) -> Result<u64, CatalogError> {
    i64_to_u64_named("area_m2", value)
}

fn i64_to_u64_named(field_name: &str, value: i64) -> Result<u64, CatalogError> {
    u64::try_from(value).map_err(|_| {
        CatalogError::Infrastructure(format!(
            "{field_name} {value} is negative in DB (CHECK constraint should have caught this)"
        ))
    })
}

/// Postgres UNIQUE constraint 위반 (`SQLSTATE 23505`).
pub fn is_unique_violation_code(code: Option<&str>) -> bool {
    code == Some("23505")
}
