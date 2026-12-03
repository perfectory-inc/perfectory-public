//! The crosswalk the export tests compose through: a build of `silver.sigungu_crosswalk` that
//! reproduces the baseline fixture's pairs, read by the same code path and checks as a real one
//! (root ADR-0143 §5, ADR-0145, ADR-0635). The exports themselves refuse to run without a real build.

use foundation_publisher_silver::sigungu_crosswalk::{
    baseline_fixture_json, hub_sigungu_crosswalk_from_rows,
};
use foundation_shared_kernel::pnu::SigunguCrosswalk;
use serde_json::{json, Map, Value};

const RECORD: &str = "bronze/source=codegokr__legal_dong_code/regcode-test.html";

pub(crate) fn seed() -> anyhow::Result<SigunguCrosswalk> {
    // The fixture runs old → new like the table, so its 시도 and pairs go in as they are.
    let baseline: Value = serde_json::from_str(baseline_fixture_json())?;
    let row = |level: &str, old_code: &Value, new_code: &Value| -> Map<String, Value> {
        json!({
            "build_id": "test", "level": level, "old_code": old_code, "new_code": new_code,
            "legal_dong_snapshot_date": "2099-01-01", "legal_dong_snapshot_record": RECORD,
            "change_table_snapshot_id": "test", "built_at_utc": "2099-01-01T00:00:00Z",
        })
        .as_object()
        .cloned()
        .unwrap_or_default()
    };
    let mut rows = Vec::new();
    for sido in baseline["sido"].as_array().into_iter().flatten() {
        for old in sido["old_codes"].as_array().into_iter().flatten() {
            rows.push(row("sido", old, &sido["new_code"]));
        }
    }
    for pair in baseline["sigungu"].as_array().into_iter().flatten() {
        rows.push(row("sigungu", &pair["old_code"], &pair["new_code"]));
    }
    hub_sigungu_crosswalk_from_rows(&rows)
}
