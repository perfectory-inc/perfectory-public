//! Parity test: the public source-endpoint catalog's `bronze.source_slug` is a DERIVED projection
//! of the single generator `collection_domain::source_slug(provider, dataset_slug)` (ADR 0014 D3).
//!
//! For every entry with an approved provider domain this asserts
//! `entry.bronze.source_slug == source_slug(entry.provider, entry.dataset_slug)`, which makes the
//! catalog file unable to drift away from the generator. `mixed_public_source` / POI entries
//! are the only named non-provider sentinel (none is left since ADR-0401): they keep their legacy slug and carry no `dataset_slug`
//! (Phase 2 scope boundary). Every other unregistered label fails.

use std::{error::Error, path::Path, path::PathBuf};

use collection_domain::{
    building_register_dataset_slug, file_data_dataset_slug, lh_land_notice_dataset_slug,
    onbid_dataset_slug, open_api_snapshot_dataset_slug, provider_id, real_transaction_dataset_slug,
    source_slug, standard_code_dataset_slug, vworld_ned_dataset_slug,
};
use serde_json::Value;

type TestResult = Result<(), Box<dyn Error>>;

const LEGACY_NON_PROVIDER_SENTINELS: [&str; 1] = ["mixed_public_source"];
/// Every `docs/catalog/*.json` that carries a provider label, discovered rather than listed.
///
/// A hand-written list is the defect this crate exists to remove: a fifth catalog document that
/// grows a `provider` key would be silently unscanned. The directory is the collector, so the set
/// widens on its own. Documents with no provider label at all are skipped here and asserted
/// non-empty only for those that do carry one.
fn provider_documents() -> Result<Vec<PathBuf>, Box<dyn Error>> {
    let dir = workspace_root()?.join("docs/catalog");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&dir)? {
        let path = entry?.path();
        if path.extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        found.push(path);
    }
    found.sort();
    if found.is_empty() {
        return Err(format!("no catalog JSON documents under {}", dir.display()).into());
    }
    Ok(found)
}

#[test]
fn catalog_source_slug_is_derived_from_generator() -> TestResult {
    let raw = std::fs::read_to_string(catalog_path()?)?;
    let catalog: Value = serde_json::from_str(&raw)?;
    let endpoints = catalog["endpoints"]
        .as_array()
        .ok_or("endpoints must be a JSON array")?;

    let mut checked = 0_usize;
    let mut skipped = 0_usize;
    for entry in endpoints {
        let provider = entry["provider"]
            .as_str()
            .ok_or("entry.provider must be a string")?;

        // The named non-provider sentinel keeps its legacy slug. Any other unregistered label is a
        // hard failure rather than a silent skip.
        if provider_id(provider).is_none() {
            assert_registered_provider_or_sentinel(provider)?;
            assert!(
                entry.get("dataset_slug").is_none(),
                "legacy non-provider sentinel {provider:?} must not carry a dataset_slug"
            );
            skipped += 1;
            continue;
        }

        let dataset_slug = entry["dataset_slug"].as_str().ok_or_else(|| {
            format!("in-scope entry for provider {provider:?} must carry a string dataset_slug")
        })?;
        let actual = entry["bronze"]["source_slug"]
            .as_str()
            .ok_or("entry.bronze.source_slug must be a string")?;

        let expected = source_slug(provider, dataset_slug)?;
        assert_eq!(
            actual, expected,
            "catalog bronze.source_slug drifted from generator for provider={provider:?} \
             dataset_slug={dataset_slug:?}"
        );
        checked += 1;
    }

    // Guardrail: the in-scope / out-of-scope split must stay as authored (189 in-scope).
    // The three ILIS entries joined when the industrial-complex address source got a collector;
    // the 124th is the data.go.kr getStanReginCdList 법정동코드 endpoint (ADR-0103 Wave 1); the
    // 125th is the code.go.kr 법정동 full table (root ADR-0143; ADR-0144 dropped the notice board); the
    // 126th is VWorld 필지고유번호변동연혁 (MK/30527), the official step of the pairing (root ADR-0150); the
    // 127th–130th are the four data.go.kr 차세대 온비드 public-auction APIs (root ADR-0280). The
    // factoryon.go.kr 공장등록현황 placeholder became the data.go.kr file it is fetched as (same count); the
    // 131st–132nd are the two courtauction.go.kr list searches (root ADR-0281); the 133rd is the
    // data.go.kr 차세대 온비드 물건상세 getRlstDtlInf2 (15157247), registered as a source by ADR-0296 §1
    // (its collector wiring is Stage B, not yet built); the 134th–135th are 물건상세 입찰정보
    // getCltrBidInf2 (15157251) and 공고상세 getPbancDtlInf2 (15157218), root ADR-0340 §3; the
    // 136th–147th are the twelve rt.molit.go.kr 실거래가 bulk exports (root ADR-0348); the
    // 148th–154th are seven of the other public bulk files, whose real provider is the data.go.kr
    // file data (root ADR-0401; the two mois.go.kr ones were already in scope); the 155th–157th are
    // the three 표준데이터 the same collector asks through the public-data OpenAPI (ADR-0401); the
    // 158th is the courtauction.go.kr 물건상세, asked after the list searches in the same run (root ADR-0384);
    // the 159th is the ILIS 산업단지 고시 상세, whose attachments are collected whole (root ADR-0484);
    // the 160th is the courtauction.go.kr 공통코드, asked once a run for the codes' names (root ADR-0540 §5);
    // the 161st is the juso.go.kr 도로명주소 전자지도 base, one 월전체 landed once per 시도 zip (root ADR-0494);
    // the 162nd–164th are the court auction 사건상세, 현황조사 and 감정평가, asked per case due (root ADR-0540 §1);
    // the 165th is the 감정평가서 PDF the site's 감정평가 screen opens (root ADR-0540 §1);
    // the 166th is the 매각물건명세서 PDF, asked once per version (root ADR-0575);
    // the 167th is its 문건·송달, asked with the case documents (root ADR-0575 §4);
    // the 168th is its 현황조사서, for the 임대차 list (root ADR-0575 §6);
    // the 169th is its 매각공고, every court's this month and next (root ADR-0575 §6);
    // the 170th is its 배당요구종기공고, every court department's (root ADR-0575 §6);
    // the 171st–173rd are three more data.go.kr files the same collector lands: 표준지공시지가,
    // 승강기 설치 현황 and 전국지식산업센터현황; the 174th is VWorld 일별 연속지적도형정보 (NA/23), the
    // provider's daily parcel change files and monthly full sets, Bronze only for now; the
    // 175th–181st are the industrial land sale notices (root ADR-0603): the ILIS 분양공고 list and
    // detail, the kicox.or.kr board post, the factoryon.go.kr 분양 및 처분신청 공고 (the owner's decision,
    // §8), and the three data.go.kr LH land notice services; the 182nd–183rd are the two workplace
    // registers the data.go.kr file collector lands with every earlier edition (root ADR-0604); the 184th is
    // VWorld 토지이동정리전/후 (MK/30588), the before and after of each land movement, Bronze only (W134); the
    // 185th–189th are the data.go.kr OpenAPI snapshot group (root ADR-0646): KRX 상장종목 and the urban
    // inundation depth statistics the snapshot collector reads; the two flood-map WMS services and 워크넷 강소기업
    // it records and never asks.
    assert_eq!(checked, 189, "expected 189 in-scope catalog entries");
    assert_eq!(
        skipped, 0,
        "expected no skipped mixed_public_source entries"
    );
    Ok(())
}

#[test]
fn every_provider_document_uses_registered_labels_or_named_sentinel() -> TestResult {
    let mut documents_with_labels = 0usize;
    for path in provider_documents()? {
        let raw = std::fs::read_to_string(&path)?;
        let document: Value = serde_json::from_str(&raw)?;
        let file_name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("<unnamed>");
        let mut providers = Vec::new();
        collect_provider_labels(&document, &mut providers)?;
        if providers.is_empty() {
            continue;
        }
        documents_with_labels += 1;
        for provider in providers {
            assert_registered_provider_or_sentinel(provider).map_err(|error| {
                format!("{file_name} contains an invalid provider label: {error}")
            })?;
        }
    }
    // The discovery must not silently match nothing: a drop to zero would make this test vacuous
    // rather than failing. The count is not pinned; `docs/catalog` owns which documents exist.
    assert!(
        documents_with_labels > 0,
        "expected catalog documents carrying provider labels, found none"
    );
    Ok(())
}

#[test]
fn unknown_non_sentinel_provider_is_rejected() -> TestResult {
    let error = assert_registered_provider_or_sentinel("unknown-provider.invalid")
        .err()
        .ok_or("an unregistered non-sentinel provider must fail")?;
    assert_eq!(
        error,
        "unregistered provider label \"unknown-provider.invalid\" is not an approved legacy sentinel"
    );
    Ok(())
}

/// Parity: the in-code data.go.kr `operation -> dataset_slug` maps must agree with the catalog's
/// `(operation, dataset_slug)` pairs, so the catalog JSON stays the human-facing SSOT and neither the
/// building-register nor real-transaction producer can drift its slug away from it.
#[test]
fn operation_dataset_slug_maps_match_catalog() -> TestResult {
    let raw = std::fs::read_to_string(catalog_path()?)?;
    let catalog: Value = serde_json::from_str(&raw)?;
    let endpoints = catalog["endpoints"]
        .as_array()
        .ok_or("endpoints must be a JSON array")?;

    let mut building_checked = 0_usize;
    let mut real_transaction_checked = 0_usize;
    let mut standard_code_checked = 0_usize;
    let mut onbid_checked = 0_usize;
    let mut lh_land_notice_checked = 0_usize;
    let mut open_api_snapshot_checked = 0_usize;
    let mut file_data_checked = 0_usize;
    for entry in endpoints {
        let provider = entry["provider"]
            .as_str()
            .ok_or("entry.provider must be a string")?;
        if provider != "data.go.kr" {
            continue;
        }
        let operation = entry["operation"]
            .as_str()
            .ok_or("data.go.kr entry must carry a string operation")?;
        let dataset_slug = entry["dataset_slug"]
            .as_str()
            .ok_or("data.go.kr entry must carry a string dataset_slug")?;

        if let Some(code_slug) = building_register_dataset_slug(operation) {
            assert_eq!(
                code_slug, dataset_slug,
                "building-register operation->dataset_slug map drifted from catalog for {operation:?}"
            );
            building_checked += 1;
        } else if let Some(code_slug) = real_transaction_dataset_slug(operation) {
            assert_eq!(
                code_slug, dataset_slug,
                "real-transaction operation->dataset_slug map drifted from catalog for {operation:?}"
            );
            real_transaction_checked += 1;
        } else if let Some(code_slug) = standard_code_dataset_slug(operation) {
            assert_eq!(
                code_slug, dataset_slug,
                "standard-code operation->dataset_slug map drifted from catalog for {operation:?}"
            );
            standard_code_checked += 1;
        } else if let Some(code_slug) = onbid_dataset_slug(operation) {
            assert_eq!(
                code_slug, dataset_slug,
                "onbid operation->dataset_slug map drifted from catalog for {operation:?}"
            );
            onbid_checked += 1;
        } else if let Some(code_slug) = lh_land_notice_dataset_slug(operation) {
            assert_eq!(
                code_slug, dataset_slug,
                "LH land notice operation->dataset_slug map drifted from catalog for {operation:?}"
            );
            lh_land_notice_checked += 1;
        } else if let Some(code_slug) = open_api_snapshot_dataset_slug(operation) {
            assert_eq!(
                code_slug, dataset_slug,
                "OpenAPI snapshot operation->dataset_slug map drifted from catalog for {operation:?}"
            );
            open_api_snapshot_checked += 1;
        } else if let Some(code_slug) = file_data_dataset_slug(operation) {
            assert_eq!(
                code_slug, dataset_slug,
                "file-data operation->dataset_slug map drifted from catalog for {operation:?}"
            );
            file_data_checked += 1;
        } else {
            return Err(format!(
                "catalog data.go.kr operation {operation:?} is not covered by any in-code map"
            )
            .into());
        }
    }

    assert_eq!(
        building_checked, 10,
        "expected all 10 building-register operations to match the catalog"
    );
    assert_eq!(
        real_transaction_checked, 12,
        "expected all 12 real-transaction operations to match the catalog"
    );
    assert_eq!(
        standard_code_checked, 1,
        "expected the 1 standard-code operation to match the catalog"
    );
    assert_eq!(
        onbid_checked, 7,
        "expected all 7 onbid operations to match the catalog"
    );
    assert_eq!(
        lh_land_notice_checked, 3,
        "expected the 3 LH land notice operations to match the catalog (root ADR-0603)"
    );
    assert_eq!(
        open_api_snapshot_checked, 5,
        "expected the 5 OpenAPI snapshot operations to match the catalog (root ADR-0646)"
    );
    // The registered factory, the nine other public bulk endpoints (root ADR-0401: the railway
    // station and station-line endpoints are one file), the three 표준데이터 (root ADR-0453) and
    // 표준지공시지가, 승강기 설치 현황 and 전국지식산업센터현황, and the two workplace registers (root ADR-0604).
    assert_eq!(
        file_data_checked, 18,
        "expected the 18 file-data endpoints to match the catalog"
    );
    Ok(())
}

/// Parity: every `dataset_slug` the in-code V-World NED `operation -> dataset_slug` map produces must
/// exist as a `VWorld` `dataset_slug` in the catalog, so the map (whose provider-native operations
/// drive the Bronze object-key operation collapse, ADR 0016 T1.2 / D-C) cannot point at a dataset the
/// catalog does not define. The catalog's V-World `operation` field is the canonical `snake_case`
/// dataset name (== `dataset_slug`), distinct from the provider-native API operation in the code map,
/// so this parity is keyed on the resolved `dataset_slug`, not the operation string.
#[test]
fn vworld_ned_dataset_slug_map_targets_exist_in_catalog() -> TestResult {
    let raw = std::fs::read_to_string(catalog_path()?)?;
    let catalog: Value = serde_json::from_str(&raw)?;
    let endpoints = catalog["endpoints"]
        .as_array()
        .ok_or("endpoints must be a JSON array")?;

    let vworld_dataset_slugs: Vec<&str> = endpoints
        .iter()
        .filter(|entry| entry["provider"].as_str() == Some("vworld.kr"))
        .filter_map(|entry| entry["dataset_slug"].as_str())
        .collect();

    // The seven provider-native V-World NED operations the code map covers.
    let provider_operations = [
        "ladfrlList",
        "getLandCharacteristic",
        "getIndvdLandPriceAttr",
        "getPossessionAttr",
        "getLandUseAttr",
        "getLandMoveAttr",
        "ldaregList",
    ];
    for operation in provider_operations {
        let dataset_slug =
            vworld_ned_dataset_slug(operation).ok_or("V-World NED operation must resolve")?;
        assert!(
            vworld_dataset_slugs.contains(&dataset_slug),
            "V-World NED map dataset_slug {dataset_slug:?} (operation {operation:?}) is absent from the catalog"
        );
    }
    Ok(())
}

fn catalog_path() -> Result<PathBuf, &'static str> {
    Ok(workspace_root()?.join("docs/catalog/public-source-endpoint-catalog.v1.json"))
}

fn workspace_root() -> Result<PathBuf, &'static str> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .map(Path::to_path_buf)
        .ok_or("collection-domain manifest must live under crates/collection/collection-domain")
}

fn collect_provider_labels<'a>(value: &'a Value, providers: &mut Vec<&'a str>) -> TestResult {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                if key == "provider" {
                    providers.push(child.as_str().ok_or("provider field must be a string")?);
                } else {
                    collect_provider_labels(child, providers)?;
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_provider_labels(item, providers)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn assert_registered_provider_or_sentinel(provider: &str) -> Result<(), String> {
    if provider_id(provider).is_some() || LEGACY_NON_PROVIDER_SENTINELS.contains(&provider) {
        return Ok(());
    }
    Err(format!(
        "unregistered provider label {provider:?} is not an approved legacy sentinel"
    ))
}
