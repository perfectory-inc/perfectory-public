#![allow(clippy::expect_used)]

use axum_client_ip::ClientIpSource;
use product_identity_infrastructure::verifier::Verifier;

use crate::photo_upload::ListingPhotoUploadConfigError;

use super::{
    build_parcel_lookup_from_edge_base_url, build_photo_download_issuer_from_config_result,
    build_photo_object_verifier_from_config_result, build_photo_upload_issuer_from_config_result,
    build_verifier, client_ip_source_from, foundation_webhook_secret_from, required_setting,
    StartupError,
};

#[test]
fn required_setting_returns_typed_error_when_missing_or_blank() {
    const NAME: &str = "GONGZZANG_TEST_REQUIRED_SETTING";

    let missing = required_setting(None, NAME);
    let blank = required_setting(Some("  ".to_owned()), NAME);

    assert!(matches!(missing, Err(StartupError::MissingEnv { name }) if name == NAME));
    assert!(matches!(blank, Err(StartupError::EmptyEnv { name }) if name == NAME));
    assert_eq!(
        required_setting(Some(" value ".to_owned()), NAME)
            .ok()
            .as_deref(),
        Some("value")
    );
}

#[test]
fn production_rejects_auth_dev_mode() {
    let result = build_verifier(true, true);

    assert!(
        matches!(result, Err(StartupError::ProductionConfig { reason }) if reason.contains("AUTH_DEV_MODE"))
    );
}

#[test]
fn non_production_allows_auth_dev_mode() {
    let result = build_verifier(true, false);

    assert!(result.is_ok(), "expected dev verifier");
    if let Ok(verifier) = result {
        assert!(matches!(verifier.as_ref(), Verifier::Dev));
    }
}

#[test]
fn production_rejects_missing_listing_photo_upload_r2_config() {
    let result = build_photo_upload_issuer_from_config_result(
        true,
        Err(ListingPhotoUploadConfigError::MissingEnv(
            "LISTING_PHOTO_R2_BUCKET",
        )),
    );

    assert!(
        matches!(result, Err(StartupError::ProductionConfig { reason })
            if reason.contains("listing photo upload")
                && reason.contains("LISTING_PHOTO_R2_BUCKET"))
    );
}

#[test]
fn production_rejects_missing_listing_photo_object_verifier_r2_config() {
    let result = build_photo_object_verifier_from_config_result(
        true,
        Err(ListingPhotoUploadConfigError::MissingEnv(
            "LISTING_PHOTO_R2_BUCKET",
        )),
    );

    assert!(
        matches!(result, Err(StartupError::ProductionConfig { reason })
            if reason.contains("listing photo object verifier")
                && reason.contains("LISTING_PHOTO_R2_BUCKET"))
    );
}

#[test]
fn non_production_allows_disabled_listing_photo_object_verifier() {
    let result = build_photo_object_verifier_from_config_result(
        false,
        Err(ListingPhotoUploadConfigError::MissingEnv(
            "LISTING_PHOTO_R2_BUCKET",
        )),
    );

    assert!(result.is_ok());
}

#[test]
fn production_rejects_missing_foundation_parcel_edge_base_url() {
    let result = build_parcel_lookup_from_edge_base_url(true, None);

    assert!(
        matches!(result, Err(StartupError::ProductionConfig { reason })
            if reason.contains("FOUNDATION_PLATFORM_CATALOG_EDGE_BASE_URL"))
    );
}

#[test]
fn non_production_allows_missing_foundation_parcel_edge_base_url() {
    let result = build_parcel_lookup_from_edge_base_url(false, None);

    assert!(result.is_ok());
}

#[test]
fn production_accepts_foundation_parcel_edge_base_url_without_a_token() {
    // The R2 edge is a public CDN (root ADR-0109): a base URL alone is enough,
    // no workload identity token is configured for it.
    let result =
        build_parcel_lookup_from_edge_base_url(true, Some("https://catalog.example".to_owned()));

    assert!(result.is_ok());
}

#[test]
fn production_rejects_missing_listing_photo_download_r2_config() {
    let result = build_photo_download_issuer_from_config_result(
        true,
        Err(ListingPhotoUploadConfigError::MissingEnv(
            "LISTING_PHOTO_R2_BUCKET",
        )),
    );

    assert!(
        matches!(result, Err(StartupError::ProductionConfig { reason })
            if reason.contains("listing photo download")
                && reason.contains("LISTING_PHOTO_R2_BUCKET"))
    );
}

#[test]
fn production_requires_an_explicit_client_ip_source() {
    let result = client_ip_source_from(true, None);

    assert!(
        matches!(result, Err(StartupError::ProductionConfig { reason }) if reason.contains("CLIENT_IP_SOURCE"))
    );
}

#[test]
fn non_production_defaults_the_client_ip_source_to_the_socket_peer() {
    let source = client_ip_source_from(false, None).expect("source");

    assert_eq!(source, ClientIpSource::ConnectInfo);
}

#[test]
fn client_ip_source_names_the_front_door() {
    let source = client_ip_source_from(true, Some("CfConnectingIp")).expect("source");

    assert_eq!(source, ClientIpSource::CfConnectingIp);
    assert!(client_ip_source_from(false, Some("LeftmostXForwardedFor")).is_err());
}

#[test]
fn the_foundation_webhook_secret_is_its_own_and_production_requires_it() {
    // W125 NV-10: the receiver took the web BFF's INTERNAL_AUTH_SECRET.
    let internal = "production-internal-auth-secret-32-valid";
    assert!(foundation_webhook_secret_from(true, None, internal).is_err());
    assert!(foundation_webhook_secret_from(true, Some(internal.to_owned()), internal).is_err());
    assert!(foundation_webhook_secret_from(false, Some(internal.to_owned()), internal).is_err());
    let own = foundation_webhook_secret_from(
        true,
        Some("synthetic-webhook-secret-0123456789".to_owned()),
        internal,
    )
    .expect("its own secret starts");
    assert_eq!(&*own, "synthetic-webhook-secret-0123456789");
    assert!(foundation_webhook_secret_from(false, None, internal).is_ok());
}
