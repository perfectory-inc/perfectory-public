//! Foundation Platform Catalog-backed parcel lookup adapter.
//!
//! `parcel-lookup` owns only the Gongzzang port. This module owns the HTTP
//! integration because Foundation Platform is an external runtime dependency of the
//! API service, not a domain crate concern.
//!
//! Parcel detail is read from the public R2 edge (the connection contract's `parcel_by_pnu_gateway`), not the
//! `catalog/v1` API: root ADR-0109 makes the R2 edge the single serving surface for
//! parcel detail and retires foundation-api's postgres detail path. The wire object
//! is the same [`CatalogParcelResponse`]; only the transport changed.

#![allow(clippy::disallowed_types, clippy::module_name_repetitions)]

use std::sync::Arc;

use async_trait::async_trait;
use parcel_lookup::{
    GosiYearMonth, LookupError, ParcelCharacteristics, ParcelForestLedger, ParcelInfo,
    ParcelInfoLookup, ParcelLandRight, ParcelSource, ParcelTransferEvent,
};
use reqwest::StatusCode;
use shared_kernel::admin_division::{AdminDivision, EupmyeondongCode, SidoCode, SigunguCode};
use shared_kernel::land_use_type::LandUseType;
use shared_kernel::money::MoneyKrw;
use shared_kernel::pnu::Pnu;
use shared_kernel::zoning::Zoning;
use thiserror::Error;
use tracing::instrument;

use foundation_platform_client::{
    CatalogParcelEdgeClient, CatalogParcelPrice, CatalogParcelResponse, CatalogParcelZoning,
    FoundationCatalogClientConfigError,
};

/// R2-edge HTTP-backed parcel lookup adapter (root ADR-0109).
pub struct FoundationPlatformParcelInfoLookup {
    catalog_client: CatalogParcelEdgeClient,
}

impl FoundationPlatformParcelInfoLookup {
    /// Build a parcel lookup from the public R2 edge base URL.
    ///
    /// The edge is a public CDN, so no workload auth is attached (root ADR-0109).
    ///
    /// # Errors
    ///
    /// Returns a config error when the URL is empty, invalid, or the HTTP
    /// client cannot be constructed.
    pub fn new(base_url: &str) -> Result<Self, FoundationPlatformParcelLookupConfigError> {
        let catalog_client = CatalogParcelEdgeClient::new(base_url)?;
        Ok(Self { catalog_client })
    }
}

#[async_trait]
impl ParcelInfoLookup for FoundationPlatformParcelInfoLookup {
    #[instrument(skip(self), fields(pnu = %pnu.as_str()))]
    async fn lookup_by_pnu(&self, pnu: &Pnu) -> Result<Option<ParcelInfo>, LookupError> {
        let response = self
            .catalog_client
            .get_parcel_by_pnu_response(pnu.as_str())
            .await
            .map_err(|error| {
                LookupError::Backend(format!("Foundation Platform parcel lookup failed: {error}"))
            })?;

        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(LookupError::Backend(format!(
                "Foundation Platform parcel lookup returned {}",
                response.status()
            )));
        }

        let parcel = response
            .json::<CatalogParcelResponse>()
            .await
            .map_err(|error| LookupError::Parse(error.to_string()))?;

        parcel_info_from_response(pnu, &parcel).map(Some)
    }
}

/// Build a Foundation Platform lookup behind the trait-object port.
///
/// # Errors
///
/// Returns a config error when `base_url` is invalid.
pub fn build_foundation_platform_parcel_info_lookup(
    base_url: &str,
) -> Result<Arc<dyn ParcelInfoLookup>, FoundationPlatformParcelLookupConfigError> {
    Ok(Arc::new(FoundationPlatformParcelInfoLookup::new(base_url)?))
}

/// Configuration errors for the Foundation Platform parcel lookup adapter.
#[derive(Debug, Error)]
pub enum FoundationPlatformParcelLookupConfigError {
    /// Foundation Platform Catalog client configuration failed.
    #[error(transparent)]
    CatalogClient(#[from] FoundationCatalogClientConfigError),
}

fn parcel_info_from_response(
    requested_pnu: &Pnu,
    response: &CatalogParcelResponse,
) -> Result<ParcelInfo, LookupError> {
    let response_pnu = Pnu::try_new(&response.pnu)
        .map_err(|error| LookupError::Parse(format!("invalid response PNU: {error}")))?;
    if response_pnu.as_str() != requested_pnu.as_str() {
        return Err(LookupError::Parse(format!(
            "response PNU mismatch: requested={}, response={}",
            requested_pnu.as_str(),
            response_pnu.as_str()
        )));
    }

    let land_use_type = response
        .characteristics
        .as_ref()
        .and_then(|value| value.land_category.as_deref())
        .map(land_use_type_from_foundation_platform_category)
        .map(Ok)
        .or_else(|| {
            response
                .kind
                .as_deref()
                .map(land_use_type_from_foundation_platform_kind)
        })
        .transpose()?;

    Ok(ParcelInfo {
        admin: admin_from_pnu(requested_pnu)?,
        land_use_type,
        zoning: zoning_from_foundation_platform_zonings(&response.zonings)?,
        official_land_price_per_m2: response
            .price
            .as_ref()
            .map(price_from_foundation_platform_price)
            .transpose()?,
        gosi_year_month: response
            .price
            .as_ref()
            .map(gosi_year_month_from_foundation_platform_price)
            .transpose()?,
        characteristics: response.characteristics.as_ref().map(|characteristics| {
            ParcelCharacteristics {
                land_category: characteristics.land_category.clone(),
                area_m2: characteristics.area_m2,
                land_use_situation: characteristics.land_use_situation.clone(),
                terrain_height: characteristics.terrain_height.clone(),
                terrain_shape: characteristics.terrain_shape.clone(),
                road_contact: characteristics.road_contact.clone(),
            }
        }),
        forest_ledger: response
            .forest_ledger
            .as_ref()
            .map(|ledger| ParcelForestLedger {
                land_category: ledger.land_category.clone(),
                area_m2: ledger.area_m2,
                ownership_kind: ledger.ownership_kind.clone(),
                co_owner_count: ledger.co_owner_count,
            }),
        transfer_history: response
            .transfer_history
            .iter()
            .map(|event| ParcelTransferEvent {
                reason: event.reason.clone(),
                reason_code: event.reason_code.clone(),
                moved_at: event.moved_at.clone(),
                erased_at: event.erased_at.clone(),
                land_category: event.land_category.clone(),
                area_m2: event.area_m2,
                history_seq: event.history_seq,
                closure_seq: event.closure_seq.clone(),
            })
            .collect(),
        land_rights: response
            .land_rights
            .iter()
            .map(|right| ParcelLandRight {
                right_serial_no: right.right_serial_no.clone(),
                building_name: right.building_name.clone(),
                dong_name: right.dong_name.clone(),
                floor_name: right.floor_name.clone(),
                ho_name: right.ho_name.clone(),
                room_name: right.room_name.clone(),
                right_ratio: right.right_ratio.clone(),
                closure_kind: right.closure_kind.clone(),
                closure_kind_code: right.closure_kind_code.clone(),
            })
            .collect(),
        land_right_total: response.land_right_total,
        source: response
            .schema_version
            .clone()
            .zip(response.source.as_ref())
            .map(|(contract, source)| ParcelSource {
                contract,
                snapshot_id: source.iceberg_snapshot_id.clone(),
            }),
    })
}

fn land_use_type_from_foundation_platform_category(category: &str) -> LandUseType {
    match category {
        "대" => LandUseType::Building,
        "전" => LandUseType::Field,
        "답" => LandUseType::Paddy,
        "임야" => LandUseType::Forest,
        "공장용지" => LandUseType::FactorySite,
        "창고용지" => LandUseType::WarehouseSite,
        "도로" => LandUseType::Road,
        "공원" => LandUseType::Park,
        _ => LandUseType::Other,
    }
}

/// Maps Foundation's assessment integer into the product money type (root ADR-0085 §3).
///
/// Foundation carries the source's integer verbatim; a negative value cannot be money and
/// refuses here rather than rendering as a nonsense price.
fn price_from_foundation_platform_price(
    price: &CatalogParcelPrice,
) -> Result<MoneyKrw, LookupError> {
    MoneyKrw::try_new(price.price_per_m2).map_err(|error| {
        LookupError::Parse(format!(
            "invalid Foundation Platform land price {}: {error}",
            price.price_per_m2
        ))
    })
}

/// Maps Foundation's (`base_year`, `base_month`) into the panel's 기준연월 lineage.
fn gosi_year_month_from_foundation_platform_price(
    price: &CatalogParcelPrice,
) -> Result<GosiYearMonth, LookupError> {
    let year = u16::try_from(price.base_year).map_err(|_| {
        LookupError::Parse(format!(
            "invalid Foundation Platform assessment year: {}",
            price.base_year
        ))
    })?;
    let month = u8::try_from(price.base_month)
        .ok()
        .filter(|month| (1..=12).contains(month))
        .ok_or_else(|| {
            LookupError::Parse(format!(
                "invalid Foundation Platform assessment month: {}",
                price.base_month
            ))
        })?;
    Ok(GosiYearMonth { year, month })
}

/// Picks the representative zoning from Foundation's verdicts (root ADR-0083 §5).
///
/// Foundation orders the array 포함 before 저촉 then by zone code, and the representative is
/// the first row — the strongest designation wins, and ties resolve the same way every time.
/// An empty array is the honest "the ledger names no zone here" and stays `None`.
fn zoning_from_foundation_platform_zonings(
    zonings: &[CatalogParcelZoning],
) -> Result<Option<Zoning>, LookupError> {
    zonings
        .first()
        .map(|zoning| zoning_from_foundation_platform_anchor(&zoning.anchor_code))
        .transpose()
}

fn zoning_from_foundation_platform_anchor(anchor: &str) -> Result<Zoning, LookupError> {
    match anchor {
        "UQA100" => Ok(Zoning::Residential),
        "UQA200" => Ok(Zoning::Commercial),
        "UQA300" => Ok(Zoning::Industrial),
        "UQA400" => Ok(Zoning::Green),
        // 도시 미세분(UQA001)·관리(UQB001)·농림(UQC001)·자연환경보전(UQD001) — the product
        // vocabulary folds these into 기타 (shared-kernel `Zoning::Other`).
        "UQA001" | "UQB001" | "UQC001" | "UQD001" => Ok(Zoning::Other),
        other => Err(LookupError::Parse(format!(
            "unknown Foundation Platform zoning anchor: {other}"
        ))),
    }
}

fn admin_from_pnu(pnu: &Pnu) -> Result<AdminDivision, LookupError> {
    let sido = SidoCode::try_new(pnu.sido_code())
        .map_err(|error| LookupError::Parse(format!("invalid PNU sido code: {error}")))?;
    let sigungu = SigunguCode::try_new(pnu.sigungu_code())
        .map_err(|error| LookupError::Parse(format!("invalid PNU sigungu code: {error}")))?;
    let eupmyeondong = EupmyeondongCode::try_new(pnu.eupmyeondong_code())
        .map_err(|error| LookupError::Parse(format!("invalid PNU eupmyeondong code: {error}")))?;

    AdminDivision::try_new(sido, sigungu, eupmyeondong)
        .map_err(|error| LookupError::Parse(format!("invalid PNU admin hierarchy: {error}")))
}

fn land_use_type_from_foundation_platform_kind(kind: &str) -> Result<LandUseType, LookupError> {
    match kind {
        "factory" => Ok(LandUseType::FactorySite),
        "support" => Ok(LandUseType::Building),
        "public" | "river" | "other" => Ok(LandUseType::Other),
        other => Err(LookupError::Parse(format!(
            "unknown Foundation Platform parcel kind: {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{self, Receiver};
    use std::thread;
    use std::time::Duration;

    use shared_kernel::land_use_type::LandUseType;

    use super::*;

    const REQUEST_PNU: &str = "9999900501107370000";
    const OTHER_PNU: &str = "9999900101100010000";

    #[test]
    fn constructor_enforces_foundation_endpoint_security() {
        assert!(FoundationPlatformParcelInfoLookup::new("https://foundation.example").is_ok());
        assert!(FoundationPlatformParcelInfoLookup::new("http://127.0.0.1:8080").is_ok());
        for invalid in [
            "http://foundation.example",
            "https://user:password@foundation.example",
            "https://foundation.example?tenant=other",
            "https://foundation.example#fragment",
        ] {
            assert!(FoundationPlatformParcelInfoLookup::new(invalid).is_err());
        }
    }

    #[tokio::test]
    async fn lookup_success_maps_foundation_platform_kind_and_pnu_admin() {
        let base_url = spawn_foundation_platform_response(
            REQUEST_PNU,
            "HTTP/1.1 200 OK",
            &foundation_platform_parcel_json(REQUEST_PNU, "factory"),
        );
        let lookup = FoundationPlatformParcelInfoLookup::new(&base_url).expect("valid base url");
        let pnu = Pnu::try_new(REQUEST_PNU).unwrap();

        let info = lookup.lookup_by_pnu(&pnu).await.unwrap().unwrap();

        assert_eq!(info.admin.sido.as_str(), "99");
        assert_eq!(info.admin.sigungu.as_str(), "99999");
        assert_eq!(info.admin.eupmyeondong.as_str(), "99999005");
        assert_eq!(info.land_use_type, Some(LandUseType::FactorySite));
        assert!(info.zoning.is_none());
        assert!(info.official_land_price_per_m2.is_none());
        assert!(info.gosi_year_month.is_none());
        assert!(
            info.source.is_none(),
            "a document naming no snapshot has no source"
        );
    }

    #[tokio::test]
    async fn lookup_carries_the_edge_documents_contract_and_gold_snapshot() {
        // Root ADR-0223: the as-of is the Gold snapshot the edge baked, not the fetch time.
        let body = format!(
            r#"{{"schema_version":"foundation-platform.example_by_pnu.v1","pnu":"{REQUEST_PNU}","source":{{"table":"gold.parcel_panel","iceberg_snapshot_id":"999990000000000002","metadata_location":"s3://lakehouse/metadata/v1.json","manifest_list_location":"s3://lakehouse/metadata/snap-1.avro"}},"kind":null,"area_m2":null,"zonings":[],"price":null,"characteristics":null,"forest_ledger":null,"transfer_history":[],"land_rights":[],"land_right_total":0}}"#
        );
        let base_url = spawn_foundation_platform_response(REQUEST_PNU, "HTTP/1.1 200 OK", &body);
        let lookup = FoundationPlatformParcelInfoLookup::new(&base_url).expect("valid base url");

        let info = lookup
            .lookup_by_pnu(&Pnu::try_new(REQUEST_PNU).unwrap())
            .await
            .unwrap()
            .unwrap();

        assert_eq!(
            info.source,
            Some(ParcelSource {
                contract: "foundation-platform.example_by_pnu.v1".to_owned(),
                snapshot_id: "999990000000000002".to_owned(),
            })
        );
    }

    #[tokio::test]
    async fn lookup_maps_the_first_zoning_verdict_to_the_product_vocabulary() {
        // Root ADR-0083 §5: Foundation orders 포함 before 저촉 then by zone code, and the
        // representative is the first row. 일반공업지역(UQA320 → anchor UQA300) beats the
        // 저촉 관리지역 row because 포함 sorts first upstream.
        let body = format!(
            r#"{{"id":"018f2ec8-7f3a-79db-8f7f-3d65f4277f00","pnu":"{REQUEST_PNU}","kind":null,"area_m2":null,"version":1,"updated_at":"2026-09-01T00:00:00Z","zonings":[{{"zone_code":"UQA320","zone_name":"일반공업지역","anchor_code":"UQA300","inclusion_code":"1"}},{{"zone_code":"UQB300","zone_name":"보전관리지역","anchor_code":"UQB001","inclusion_code":"2"}}]}}"#
        );
        let base_url = spawn_foundation_platform_response(REQUEST_PNU, "HTTP/1.1 200 OK", &body);
        let lookup = FoundationPlatformParcelInfoLookup::new(&base_url).expect("valid base url");
        let pnu = Pnu::try_new(REQUEST_PNU).unwrap();

        let info = lookup.lookup_by_pnu(&pnu).await.unwrap().unwrap();

        assert_eq!(info.zoning, Some(Zoning::Industrial));
    }

    #[tokio::test]
    async fn lookup_maps_the_price_assessment_into_money_and_gosi_lineage() {
        // Root ADR-0085 §3: Foundation carries the newest assessment's integers verbatim
        // and the product folds them into MoneyKrw + 기준연월.
        let body = format!(
            r#"{{"id":"018f2ec8-7f3a-79db-8f7f-3d65f4277f00","pnu":"{REQUEST_PNU}","kind":null,"area_m2":null,"version":1,"updated_at":"2026-09-01T00:00:00Z","zonings":[],"price":{{"price_per_m2":81700,"base_year":2026,"base_month":1,"announced_date":"2026-04-30"}}}}"#
        );
        let base_url = spawn_foundation_platform_response(REQUEST_PNU, "HTTP/1.1 200 OK", &body);
        let lookup = FoundationPlatformParcelInfoLookup::new(&base_url).expect("valid base url");
        let pnu = Pnu::try_new(REQUEST_PNU).unwrap();

        let info = lookup.lookup_by_pnu(&pnu).await.unwrap().unwrap();

        assert_eq!(
            info.official_land_price_per_m2.map(MoneyKrw::as_i64),
            Some(81700)
        );
        assert_eq!(
            info.gosi_year_month,
            Some(GosiYearMonth {
                year: 2026,
                month: 1
            })
        );
    }

    #[tokio::test]
    async fn lookup_prefers_the_cadastral_land_category_over_legacy_kind() {
        let body = format!(
            r#"{{"id":"018f2ec8-7f3a-79db-8f7f-3d65f4277f00","pnu":"{REQUEST_PNU}","kind":"support","area_m2":null,"version":1,"updated_at":"2026-09-01T00:00:00Z","characteristics":{{"land_category":"공장용지","area_m2":812.5,"land_use_situation":null,"terrain_height":"평지","terrain_shape":null,"road_contact":null}}}}"#
        );
        let base_url = spawn_foundation_platform_response(REQUEST_PNU, "HTTP/1.1 200 OK", &body);
        let lookup = FoundationPlatformParcelInfoLookup::new(&base_url).expect("valid base url");
        let pnu = Pnu::try_new(REQUEST_PNU).unwrap();

        let info = lookup.lookup_by_pnu(&pnu).await.unwrap().unwrap();

        assert_eq!(info.land_use_type, Some(LandUseType::FactorySite));
        assert_eq!(
            info.characteristics.expect("characteristics"),
            ParcelCharacteristics {
                land_category: Some("공장용지".to_owned()),
                area_m2: 812.5,
                land_use_situation: None,
                terrain_height: Some("평지".to_owned()),
                terrain_shape: None,
                road_contact: None,
            }
        );
    }

    #[tokio::test]
    async fn lookup_carries_forest_ledger_facts_without_interpreting_ownership() {
        let body = format!(
            r#"{{"id":"018f2ec8-7f3a-79db-8f7f-3d65f4277f00","pnu":"{REQUEST_PNU}","kind":null,"area_m2":null,"version":1,"updated_at":"2026-09-01T00:00:00Z","forest_ledger":{{"land_category":"임야","area_m2":812.5,"ownership_kind":"02","co_owner_count":3}}}}"#
        );
        let base_url = spawn_foundation_platform_response(REQUEST_PNU, "HTTP/1.1 200 OK", &body);
        let lookup = FoundationPlatformParcelInfoLookup::new(&base_url).expect("valid base url");
        let pnu = Pnu::try_new(REQUEST_PNU).unwrap();

        let info = lookup.lookup_by_pnu(&pnu).await.unwrap().unwrap();

        assert_eq!(
            info.forest_ledger.expect("forest ledger"),
            ParcelForestLedger {
                land_category: Some("임야".to_owned()),
                area_m2: Some(812.5),
                ownership_kind: Some("02".to_owned()),
                co_owner_count: Some(3),
            }
        );
    }

    #[tokio::test]
    async fn lookup_carries_transfer_history_raw_and_in_provider_order() {
        let body = format!(
            r#"{{"id":"018f2ec8-7f3a-79db-8f7f-3d65f4277f00","pnu":"{REQUEST_PNU}","kind":null,"area_m2":null,"version":1,"updated_at":"2026-09-01T00:00:00Z","transfer_history":[{{"reason":"구획정리 시행신고","reason_code":"31","moved_at":"20050608","erased_at":null,"land_category":"공장용지","area_m2":812.5,"history_seq":2,"closure_seq":"0"}},{{"reason":"95번에서 분할","reason_code":"16","moved_at":"20020523","erased_at":"20050608","land_category":"전","area_m2":900.0,"history_seq":1,"closure_seq":null}}]}}"#
        );
        let base_url = spawn_foundation_platform_response(REQUEST_PNU, "HTTP/1.1 200 OK", &body);
        let lookup = FoundationPlatformParcelInfoLookup::new(&base_url).expect("valid base url");
        let pnu = Pnu::try_new(REQUEST_PNU).unwrap();

        let info = lookup.lookup_by_pnu(&pnu).await.unwrap().unwrap();

        assert_eq!(
            info.transfer_history,
            vec![
                ParcelTransferEvent {
                    reason: Some("구획정리 시행신고".to_owned()),
                    reason_code: Some("31".to_owned()),
                    moved_at: Some("20050608".to_owned()),
                    erased_at: None,
                    land_category: Some("공장용지".to_owned()),
                    area_m2: Some(812.5),
                    history_seq: 2,
                    closure_seq: Some("0".to_owned()),
                },
                ParcelTransferEvent {
                    reason: Some("95번에서 분할".to_owned()),
                    reason_code: Some("16".to_owned()),
                    moved_at: Some("20020523".to_owned()),
                    erased_at: Some("20050608".to_owned()),
                    land_category: Some("전".to_owned()),
                    area_m2: Some(900.0),
                    history_seq: 1,
                    closure_seq: None,
                },
            ]
        );
    }

    #[tokio::test]
    async fn lookup_carries_land_right_strings_and_provider_order() {
        let body = format!(
            r#"{{"id":"018f2ec8-7f3a-79db-8f7f-3d65f4277f00","pnu":"{REQUEST_PNU}","kind":null,"area_m2":null,"version":1,"updated_at":"2026-09-01T00:00:00Z","land_rights":[{{"right_serial_no":"0010","building_name":"공장 A","dong_name":"101동","floor_name":"2층","ho_name":"201호","room_name":"작업실","right_ratio":"3분의1","closure_kind":"폐쇄","closure_kind_code":"02"}},{{"right_serial_no":"0100","building_name":null,"dong_name":null,"floor_name":null,"ho_name":null,"room_name":null,"right_ratio":null,"closure_kind":null,"closure_kind_code":null}}]}}"#
        );
        let base_url = spawn_foundation_platform_response(REQUEST_PNU, "HTTP/1.1 200 OK", &body);
        let lookup = FoundationPlatformParcelInfoLookup::new(&base_url).expect("valid base url");
        let pnu = Pnu::try_new(REQUEST_PNU).unwrap();

        let info = lookup.lookup_by_pnu(&pnu).await.unwrap().unwrap();

        assert_eq!(
            info.land_rights,
            vec![
                ParcelLandRight {
                    right_serial_no: "0010".to_owned(),
                    building_name: Some("공장 A".to_owned()),
                    dong_name: Some("101동".to_owned()),
                    floor_name: Some("2층".to_owned()),
                    ho_name: Some("201호".to_owned()),
                    room_name: Some("작업실".to_owned()),
                    right_ratio: Some("3분의1".to_owned()),
                    closure_kind: Some("폐쇄".to_owned()),
                    closure_kind_code: Some("02".to_owned()),
                },
                ParcelLandRight {
                    right_serial_no: "0100".to_owned(),
                    building_name: None,
                    dong_name: None,
                    floor_name: None,
                    ho_name: None,
                    room_name: None,
                    right_ratio: None,
                    closure_kind: None,
                    closure_kind_code: None,
                },
            ]
        );
    }

    #[test]
    fn an_out_of_range_assessment_month_refuses_instead_of_guessing() {
        let price = CatalogParcelPrice {
            price_per_m2: 81700,
            base_year: 2026,
            base_month: 13,
            announced_date: None,
        };
        let error =
            gosi_year_month_from_foundation_platform_price(&price).expect_err("must refuse");
        assert!(error.to_string().contains("13"), "{error}");
    }

    #[test]
    fn an_unknown_anchor_refuses_instead_of_guessing() {
        let error = zoning_from_foundation_platform_anchor("UQZ999").expect_err("must refuse");
        assert!(error.to_string().contains("UQZ999"), "{error}");
    }

    #[tokio::test]
    async fn lookup_accepts_a_parcel_whose_source_states_no_kind() {
        // Root ADR-0070: the boundary source carries neither use nor area, so `kind: null`
        // is the honest national answer — measured 2026-09-05 when every real parcel row
        // 502'd because this client still promised a string.
        let body = format!(
            r#"{{"id":"018f2ec8-7f3a-79db-8f7f-3d65f4277f00","pnu":"{REQUEST_PNU}","kind":null,"area_m2":null,"version":1,"updated_at":"2026-09-01T00:00:00Z"}}"#
        );
        let base_url = spawn_foundation_platform_response(REQUEST_PNU, "HTTP/1.1 200 OK", &body);
        let lookup = FoundationPlatformParcelInfoLookup::new(&base_url).expect("valid base url");
        let pnu = Pnu::try_new(REQUEST_PNU).unwrap();

        let info = lookup.lookup_by_pnu(&pnu).await.unwrap().unwrap();

        assert_eq!(info.land_use_type, None);
    }

    #[tokio::test]
    async fn lookup_404_returns_none() {
        let base_url = spawn_foundation_platform_response(
            REQUEST_PNU,
            "HTTP/1.1 404 Not Found",
            r#"{"error":"not found"}"#,
        );
        let lookup = FoundationPlatformParcelInfoLookup::new(&base_url).expect("valid base url");
        let pnu = Pnu::try_new(REQUEST_PNU).unwrap();

        assert!(lookup.lookup_by_pnu(&pnu).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn lookup_rejects_mismatched_response_pnu() {
        let base_url = spawn_foundation_platform_response(
            REQUEST_PNU,
            "HTTP/1.1 200 OK",
            &foundation_platform_parcel_json(OTHER_PNU, "factory"),
        );
        let lookup = FoundationPlatformParcelInfoLookup::new(&base_url).expect("valid base url");
        let pnu = Pnu::try_new(REQUEST_PNU).unwrap();

        match lookup.lookup_by_pnu(&pnu).await.unwrap_err() {
            LookupError::Parse(message) => assert!(message.contains("response PNU mismatch")),
            other @ LookupError::Backend(_) => panic!("expected parse error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn edge_lookup_sends_no_authorization_header() {
        // The R2 edge is a public CDN (root ADR-0109); this client authenticates nothing.
        let (base_url, requests) = spawn_foundation_platform_response_capture(
            REQUEST_PNU,
            "HTTP/1.1 200 OK",
            &foundation_platform_parcel_json(REQUEST_PNU, "factory"),
        );
        let lookup = FoundationPlatformParcelInfoLookup::new(&base_url).expect("valid base url");
        let pnu = Pnu::try_new(REQUEST_PNU).unwrap();

        lookup.lookup_by_pnu(&pnu).await.unwrap();

        let request = requests
            .recv_timeout(Duration::from_secs(2))
            .expect("captured request");
        assert!(
            !request.to_ascii_lowercase().contains("\r\nauthorization:"),
            "edge request must carry no auth header: {request}"
        );
    }

    fn spawn_foundation_platform_response(
        expected_pnu: &str,
        status_line: &str,
        body: &str,
    ) -> String {
        let (base_url, _requests) =
            spawn_foundation_platform_response_capture(expected_pnu, status_line, body);
        base_url
    }

    fn spawn_foundation_platform_response_capture(
        expected_pnu: &str,
        status_line: &str,
        body: &str,
    ) -> (String, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let addr = listener.local_addr().expect("test server addr");
        let expected_path = format!("GET /parcels/by-pnu/{expected_pnu} ");
        let status_line = status_line.to_owned();
        let body = body.to_owned();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept request");
            let mut request = [0_u8; 2048];
            let read = stream.read(&mut request).expect("read request");
            let request = String::from_utf8_lossy(&request[..read]);
            assert!(
                request.starts_with(&expected_path),
                "request path mismatch: {request}"
            );
            let _ = tx.send(request.to_string());
            let response = format!(
                "{status_line}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            stream
                .write_all(response.as_bytes())
                .expect("write response");
        });

        (format!("http://{addr}"), rx)
    }

    fn foundation_platform_parcel_json(pnu: &str, kind: &str) -> String {
        format!(
            r#"{{
                "id":"018f2ec8-7f3a-79db-8f7f-3d65f4277f00",
                "complex_id":"018f2ec8-7f3a-79db-8f7f-3d65f4277f01",
                "pnu":"{pnu}",
                "kind":"{kind}",
                "area_m2":1200,
                "version":3,
                "updated_at":"2026-05-28T00:00:00Z"
            }}"#
        )
    }
}
