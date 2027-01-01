//! hub.go.kr bulk TXT source-row parsing for building-register floor Silver normalization.

use foundation_shared_kernel::pnu::SigunguCrosswalk;

use super::{
    BuildingRegisterFloorFacts, BuildingRegisterFloorSilverPlanError,
    BuildingRegisterFloorSourceRow,
};
use crate::building_register_line::{RegisterLine, MGM_BLDRGST_PK_INDEX};

/// Four columns before the other registers': the floor file writes no 대장구분 and 대장종류.
const LOT_COLUMNS: [usize; 5] = [4, 5, 6, 7, 8];
const FLOOR_TYPE_CODE_INDEX: usize = 18;
const FLOOR_TYPE_NAME_INDEX: usize = 19;
const FLOOR_NUMBER_INDEX: usize = 20;
const FLOOR_LABEL_INDEX: usize = 21;
/// Up to 면적제외여부, the last of [`BuildingRegisterFloorFacts`].
const MIN_FIELD_COUNT: usize = 32;

/// Parses one hub.go.kr building-register floor-overview TXT line into a Silver source row.
///
/// Floor attributes are preserved as raw provider values even when empty so the deterministic
/// normalizer can route incomplete rows to proposal review instead of dropping the batch.
///
/// # Errors
/// Returns `BuildingRegisterFloorSilverPlanError` when lineage is invalid, the line has fewer
/// fields than the official floor columns require, its management key is empty, or a parcel code
/// is malformed.
pub fn parse_building_register_floor_source_row_from_hub_bulk_text_line(
    sigungu_crosswalk: &SigunguCrosswalk,
    line: &str,
    bronze_object_key: &str,
    one_based_line_number: u64,
) -> Result<BuildingRegisterFloorSourceRow, BuildingRegisterFloorSilverPlanError> {
    let fields = RegisterLine::read(
        "building-register floor",
        MIN_FIELD_COUNT,
        LOT_COLUMNS,
        line,
        bronze_object_key,
        one_based_line_number,
    )
    .map_err(BuildingRegisterFloorSilverPlanError::InvalidInput)?;
    let written = |column: usize| Some(fields.text(column)).filter(|text| !text.is_empty());

    Ok(BuildingRegisterFloorSourceRow {
        source_record_id: bronze_object_key.to_owned(),
        mgm_bldrgst_pk: fields.text(MGM_BLDRGST_PK_INDEX),
        pnu: fields
            .pnu(sigungu_crosswalk)
            .map_err(BuildingRegisterFloorSilverPlanError::InvalidInput)?,
        floor_type_code_raw: fields.text(FLOOR_TYPE_CODE_INDEX),
        floor_type_name_raw: fields.text(FLOOR_TYPE_NAME_INDEX),
        floor_number_raw: fields.text(FLOOR_NUMBER_INDEX),
        floor_label_raw: written(FLOOR_LABEL_INDEX),
        facts: BuildingRegisterFloorFacts::read(written),
        source_line_number: Some(one_based_line_number),
    })
}
