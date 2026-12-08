use super::*;
use crate::runtime_environment::RUNTIME_ENVIRONMENT_ENV;
#[test]
fn static_guard_requires_explicit_environment_and_public_staging_address() {
    const CHILD: &str = "STATIC_URL_GUARD_TEST_CHILD";
    if let Ok(environment) = std::env::var(CHILD) {
        let result = guard_static_promotion_url(
            "static_pmtiles",
            "http://127.0.0.1:3111/parcels-test/{z}/{x}/{y}",
        );
        assert_eq!(
            result.is_ok(),
            matches!(environment.as_str(), "local" | "ci")
        );
        if environment == "missing" {
            assert!(result
                .unwrap_err()
                .to_string()
                .contains(RUNTIME_ENVIRONMENT_ENV));
        }
        return;
    }
    for environment in ["missing", "staging", "production", "local", "ci", "invalid"] {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "static_release_url::tests::static_guard_requires_explicit_environment_and_public_staging_address", "--nocapture"])
            .env(CHILD, environment)
            .env_remove(RUNTIME_ENVIRONMENT_ENV);
        if environment != "missing" {
            command.env(RUNTIME_ENVIRONMENT_ENV, environment);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{environment}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
#[test]
fn public_tile_address_refuses_what_a_browser_cannot_reach() {
    for refused in [
        "http://tiles.example.com",
        "https://127.0.0.1:3111",
        "https://localhost/tiles",
        "https://localhost./tiles",
        "https://tiles.localhost",
        "https://tiles.localhost./tiles",
        "https://169.254.1.1",
        "https://0.0.0.0",
        "https://[::1]:3111",
        "https://martin-static:3000",
        "https://operator:secret@tiles.example.com",
        "https://tiles.example.com/?cache=0",
        "ftp://tiles.example.com",
    ] {
        assert!(
            public_tiles_base_url(refused).is_err(),
            "{refused} must be refused as a public tile address"
        );
    }
    // The private ranges are built from octets: this repository is public and keeps no
    // private-network address in its text.
    for private in [
        std::net::Ipv4Addr::new(10, 0, 0, 5),
        std::net::Ipv4Addr::new(172, 16, 4, 1),
        std::net::Ipv4Addr::new(192, 168, 1, 1),
    ] {
        let refused = format!("https://{private}:3111");
        assert!(
            public_tiles_base_url(&refused).is_err(),
            "{refused} must be refused as a public tile address"
        );
        assert!(public_tiles_base_url(&format!("https://[{}]", private.to_ipv6_mapped())).is_err());
    }
    for address in [
        std::net::Ipv4Addr::LOCALHOST.to_ipv6_mapped(),
        std::net::Ipv6Addr::new(0xfd12, 0, 0, 0, 0, 0, 0, 1),
        std::net::Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1),
    ] {
        assert!(public_tiles_base_url(&format!("https://[{address}]")).is_err());
    }
    assert_eq!(
        public_tiles_base_url("https://tiles.example.com/v1/")
            .ok()
            .as_deref(),
        Some("https://tiles.example.com/v1")
    );
}

#[test]
fn production_guard_refuses_static_loopback_but_keeps_local_proofs() {
    let template = "http://127.0.0.1:3111/parcels-test/{z}/{x}/{y}";
    assert!(validate_static_promotion_url(
        RuntimeEnvironment::Production,
        "static_pmtiles",
        template
    )
    .is_err());
    for environment in [RuntimeEnvironment::Local, RuntimeEnvironment::Ci] {
        assert!(validate_static_promotion_url(environment, "static_pmtiles", template).is_ok());
    }
    assert!(validate_static_promotion_url(
        RuntimeEnvironment::Production,
        "dynamic_postgis",
        template
    )
    .is_ok());
    assert!(validate_static_promotion_url(
        RuntimeEnvironment::Production,
        "static_pmtiles",
        "https://tiles.example.com/parcels-test/{z}/{x}/{y}"
    )
    .is_ok());
}
