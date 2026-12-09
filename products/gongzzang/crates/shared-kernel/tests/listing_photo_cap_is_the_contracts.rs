//! 매물 사진 상한 `LISTING_PHOTO_MAX_BYTES` 는 레이크하우스 등록 계약의 값이다(W125 NV-15):
//! `lakehouse-registry-policy.v1.json` 의 `gongzzang.gold.listing_photo_media.max_object_bytes`.
//! 파일은 컴파일 때가 아니라 시험 때 읽는다(root ADR-0556).

#![allow(clippy::expect_used)]

use shared_kernel::media::{LISTING_PHOTO_MAX_BYTES, LISTING_PHOTO_MEDIA_PREFIX};

#[test]
fn the_listing_photo_cap_and_prefix_are_the_registry_contracts() {
    // cargo runs a test with the package root as its working directory.
    let text = std::fs::read_to_string(
        "../../docs/architecture/platform-integration/lakehouse-registry-policy.v1.json",
    )
    .expect("the lakehouse registry policy");
    let policy: serde_json::Value = serde_json::from_str(&text).expect("valid JSON");
    let asset = policy["governed_assets"]
        .as_array()
        .and_then(|assets| {
            assets
                .iter()
                .find(|asset| asset["qualified_name"] == "gongzzang.gold.listing_photo_media")
        })
        .expect("the listing photo media asset");
    assert_eq!(
        asset["max_object_bytes"].as_u64(),
        Some(LISTING_PHOTO_MAX_BYTES)
    );
    assert_eq!(
        asset["allowed_object_prefixes"][0].as_str(),
        Some(format!("{LISTING_PHOTO_MEDIA_PREFIX}/").as_str())
    );
}
