#![allow(clippy::expect_used)]

use axum_client_ip::ClientIpSource;
use product_identity_infrastructure::verifier::Verifier;

use super::{
    build_verifier, client_ip_source_from, db_max_connections, required_setting, StartupError,
    DEV_DB_MAX_CONNECTIONS,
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
fn the_pool_size_is_the_tasks_and_production_requires_it() {
    assert_eq!(db_max_connections(Some("3".into()), true).ok(), Some(3));
    assert!(matches!(
        db_max_connections(None, true),
        Err(StartupError::MissingEnv {
            name: "DB_MAX_CONNECTIONS"
        })
    ));
    assert_eq!(
        db_max_connections(Some(" ".into()), false).ok(),
        Some(DEV_DB_MAX_CONNECTIONS)
    );
    for wrong in ["0", "-1", "many"] {
        assert!(
            db_max_connections(Some(wrong.into()), true).is_err(),
            "{wrong}"
        );
    }
}
