//! Shared address policy for immutable static tile publication.
use anyhow::{ensure, Context as _};

/// The base of the tile URL written into the release. That URL is immutable once published and
/// is what browsers are told to fetch (changing a serving address is a new publication),
/// so it must be an address a browser outside this host can reach. The
/// publish gate must refuse plain HTTP, loopback included; the first national bake recorded
/// `http://127.0.0.1:3111` because nothing did.
pub fn public_tiles_base_url(raw: &str) -> anyhow::Result<String> {
    let value = base_url(raw)?;
    let url = reqwest::Url::parse(&value).context("not a URL")?;
    ensure!(url.scheme() == "https", "must use https");
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "must not carry credentials"
    );
    let host = url
        .host_str()
        .context("has no host")?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let internal = match host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
    {
        Ok(ip) => internal_ip(ip),
        Err(_) => host == "localhost" || host.ends_with(".localhost") || !host.contains('.'),
    };
    ensure!(
        !internal,
        "must name a host reachable from outside, not {value}"
    );
    ensure!(
        url.query().is_none() && url.fragment().is_none(),
        "must not carry a query or fragment"
    );
    Ok(value)
}

fn internal_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => {
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_broadcast()
        }
        std::net::IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or_else(
            || {
                ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_unicast_link_local()
                    || ip.is_multicast()
                    || (ip.segments()[0] & 0xfe00) == 0xfc00
            },
            |ipv4| internal_ip(std::net::IpAddr::V4(ipv4)),
        ),
    }
}

pub fn base_url(raw: &str) -> anyhow::Result<String> {
    let value = raw.trim_end_matches('/');
    ensure!(
        value.starts_with("http://") || value.starts_with("https://"),
        "tile base URLs must use http or https"
    );
    Ok(value.to_owned())
}

#[cfg(test)]
mod tests;
