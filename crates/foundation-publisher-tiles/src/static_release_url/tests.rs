use super::*;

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
