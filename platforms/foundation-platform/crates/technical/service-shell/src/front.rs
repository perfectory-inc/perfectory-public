//! What is done for a request the front brought, before its door: which browsers may read the answer, whose partner's key
//! it carries, and how often one visitor may ask.
//!
//! The front brought it when it carries [`VIEWER`]. Our own services ask by a private name, past the front, and are
//! counted by nobody but the person they ask for (`api.rs`).

use std::{
    collections::{BTreeMap, HashMap},
    net::{IpAddr, Ipv6Addr},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use anyhow::Context as _;
use axum::{
    extract::Request,
    http::{
        header::{
            ACCEPT, AUTHORIZATION, CONTENT_TYPE, ETAG, IF_MATCH, IF_NONE_MATCH, LOCATION,
            RETRY_AFTER,
        },
        HeaderMap, HeaderName, HeaderValue, Method, StatusCode,
    },
    middleware::Next,
    response::{IntoResponse as _, Response},
};
use foundation_shared_kernel::settings;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use tower_http::cors::CorsLayer;

use crate::Problem;

/// Where `CloudFront` names the visitor, `address:port`, over whatever a client sent.
const VIEWER: HeaderName = HeaderName::from_static("cloudfront-viewer-address");

/// The one setting of all this, JSON the stack writes for a service with a door (infra/aws `load-balancer.tf`). Without it no
/// browser of another site may read and no key is a partner's; visitors are counted all the same.
const SETTING: &str = "FOUNDATION_PLATFORM_FRONT";

/// How many requests one address, person or partner may make of one server in [`WINDOW`]: far more than anyone makes by
/// hand. A server counts for itself. That keeps one visitor from taking the whole of any server, which is what it is for;
/// what they may ask of all servers together is this times their number.
// orchestration/tests/test_api_edge_worker.py holds it to the API edge's (contract api_edge.rate_limit).
const AT_MOST: u32 = 1200;
const WINDOW: Duration = Duration::from_secs(10);

/// How much of an IPv6 address is one visitor, by the rule the edge counts by (`visitor_rate_limit.ipv6_prefix_bits`; the
/// same test holds it).
const IPV6_PREFIX_BITS: u32 = 64;

/// The setting, as the stack writes it.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    /// The sites whose browsers may read every answer.
    browser_origins: Vec<String>,
    /// Where our own servers ask from, an IPv6 network by its first address: the many visitors they ask for are not one
    /// visitor. Our load test runs there too.
    our_addresses: Vec<IpAddr>,
    partners: Option<Partners>,
}

/// The partners' keys (`config/api-keys.contract.json`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Partners {
    /// The header a key comes in.
    header: String,
    /// The header API Gateway adds the key's own id in, which no partner is told: a key sent past it, and past the
    /// month's quota it counts, is refused.
    id_header: String,
    /// The active keys by their SHA-256.
    keys: BTreeMap<String, Partner>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Partner {
    id: String,
    gateway_key: String,
}

/// What a service knows of the front.
pub struct Front {
    settings: Settings,
    browser_origins: Vec<HeaderValue>,
    /// Who asked how often since the window opened. The next window starts with an empty one, so it holds no more than
    /// one window's visitors.
    asked: Mutex<(Instant, HashMap<String, u32>)>,
}

impl Front {
    /// As the stack set it.
    ///
    /// # Errors
    /// The setting does not read.
    pub fn set() -> anyhow::Result<Self> {
        settings::one(SETTING)?
            .map_or_else(|| Self::new(Settings::default()), |set| Self::read(&set))
    }

    fn read(set: &str) -> anyhow::Result<Self> {
        Self::new(serde_json::from_str(set).with_context(|| format!("{SETTING} does not read"))?)
    }

    fn new(settings: Settings) -> anyhow::Result<Self> {
        let origins = settings.browser_origins.iter();
        Ok(Self {
            browser_origins: origins
                .map(|origin| HeaderValue::from_str(origin))
                .collect::<Result<_, _>>()
                .with_context(|| format!("{SETTING} names a site that is none"))?,
            settings,
            asked: Mutex::new((Instant::now(), HashMap::new())),
        })
    }

    /// Lets the browsers of our own sites read, and answers what they ask before they ask. None when there is no site.
    pub fn browsers(&self) -> Option<CorsLayer> {
        (!self.browser_origins.is_empty()).then(|| {
            CorsLayer::new()
                .allow_origin(self.browser_origins.clone())
                .allow_methods([
                    Method::GET,
                    Method::HEAD,
                    Method::POST,
                    Method::PUT,
                    Method::PATCH,
                    Method::DELETE,
                ])
                .allow_headers([ACCEPT, AUTHORIZATION, CONTENT_TYPE, IF_MATCH, IF_NONE_MATCH])
                .expose_headers([ETAG, LOCATION, RETRY_AFTER])
                .max_age(Duration::from_hours(24))
        })
    }

    /// The handler's answer, or the refusal of a visitor who asked too often or sent a key that is no partner's.
    pub async fn answer(&self, request: Request, next: Next) -> Response {
        match self.admit(request.headers()) {
            Ok(()) => next.run(request).await,
            Err(refusal) => refusal.into_response(),
        }
    }

    fn admit(&self, headers: &HeaderMap) -> Result<(), Problem> {
        let partner = self.partner(headers);
        if let Ok(Some(partner)) = &partner {
            // Every partner comes from API Gateway's addresses.
            return self.count(format!("partner:{partner}"), "이 열쇠로");
        }
        if let Some(address) = self.visitor(headers) {
            self.count(format!("address:{address}"), "같은 인터넷 주소에서")?;
        }
        partner.map(|_| ())
    }

    /// Counts a request of `name`, whom a door let in, when one of our own servers asked for them: the front's own were
    /// counted by address before.
    pub fn count_named(&self, headers: &HeaderMap, name: &str) -> Result<(), Problem> {
        if self.visitor(headers).is_some() {
            return Ok(());
        }
        self.count(name.to_owned(), "한 사람이")
    }

    fn count(&self, who: String, says: &str) -> Result<(), Problem> {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        let (opened, times) = &mut *asked;
        if opened.elapsed() >= WINDOW {
            *opened = Instant::now();
            times.clear();
        }
        let times = times.entry(who).or_default();
        if *times < AT_MOST {
            *times += 1;
            return Ok(());
        }
        // The whole second after the window's end.
        let again = WINDOW.saturating_sub(opened.elapsed()).as_secs() + 1;
        drop(asked);
        Err(Problem::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_often",
            format!(
                "{says} {}초에 {AT_MOST}번 넘게 물었습니다. {again}초 뒤에 다시 해 주세요.",
                WINDOW.as_secs()
            ),
        )
        .again_in(again))
    }

    /// The address to count a request of the front's by, none for one our own servers made. An IPv6 visitor holds
    /// [`IPV6_PREFIX_BITS`] whole.
    fn visitor(&self, headers: &HeaderMap) -> Option<IpAddr> {
        let address = match viewer(headers)? {
            IpAddr::V6(address) => IpAddr::V6(Ipv6Addr::from_bits(
                address.to_bits() & (u128::MAX << (Ipv6Addr::BITS - IPV6_PREFIX_BITS)),
            )),
            address @ IpAddr::V4(_) => address,
        };
        (!self.settings.our_addresses.contains(&address)).then_some(address)
    }

    /// Whose key `headers` carry, none without one.
    fn partner(&self, headers: &HeaderMap) -> Result<Option<&str>, Problem> {
        let Some(partners) = &self.settings.partners else {
            return Ok(None);
        };
        let Some(key) = headers.get(&partners.header) else {
            return Ok(None);
        };
        let through = headers.get(&partners.id_header).map(HeaderValue::as_bytes);
        partners
            .keys
            .get(&sha256(key))
            .filter(|partner| through == Some(partner.gateway_key.as_bytes()))
            .map(|partner| Some(partner.id.as_str()))
            .ok_or_else(|| {
                Problem::new(
                    StatusCode::UNAUTHORIZED,
                    "key_not_in_use",
                    "쓸 수 없는 열쇠이거나, 제휴사 주소로 부르지 않았습니다.",
                )
            })
    }
}

/// The visitor's address, when the front brought the request.
pub fn viewer(headers: &HeaderMap) -> Option<IpAddr> {
    let (address, _port) = headers.get(VIEWER)?.to_str().ok()?.rsplit_once(':')?;
    address.trim_matches(['[', ']']).parse().ok()
}

fn sha256(value: &HeaderValue) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::Arc;

    use axum::{body::Body, http::header, routing::get, Router};
    use tower::ServiceExt as _;

    use super::*;
    use crate::{run::wrapped, Limits};

    const SITE: &str = "https://site.example";

    /// A service behind the front as the stack sets it.
    fn service() -> Router {
        let set = serde_json::json!({
            "browser_origins": [SITE],
            "our_addresses": ["198.51.100.9", "2001:db8:9:1::"],
            "partners": {
                "header": "x-api-key",
                "id_header": "x-api-key-id",
                "keys": { sha256(&HeaderValue::from_static("partner-key")): { "id": "one", "gateway_key": "gateway" } },
            },
        });
        let front = Front::read(&set.to_string()).unwrap();
        let routes = Router::new().route("/v1/word", get(|| async { "word" }));
        wrapped(routes, Limits::default(), Arc::new(front))
    }

    async fn ask(service: &Router, method: Method, headers: &[(&str, &str)]) -> Response {
        let request = Request::builder().method(method).uri("/v1/word");
        let request = headers.iter().fold(request, |request, (name, value)| {
            request.header(*name, *value)
        });
        let request = request.body(Body::empty()).unwrap();
        service.clone().oneshot(request).await.unwrap()
    }

    /// Asks as often as one may, then once more.
    async fn too_often(service: &Router, headers: &[(&str, &str)]) -> Response {
        for _ in 0..AT_MOST {
            let answer = ask(service, Method::GET, headers).await;
            assert_eq!(answer.status(), StatusCode::OK);
        }
        ask(service, Method::GET, headers).await
    }

    #[tokio::test]
    async fn one_address_that_asks_too_often_is_told_when_to_ask_again() {
        let service = service();
        let refused = too_often(
            &service,
            &[
                ("cloudfront-viewer-address", "2001:db8:1:2::3:4711"),
                ("origin", SITE),
            ],
        )
        .await;
        assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
        let again = refused.headers()[RETRY_AFTER].to_str().unwrap();
        assert!((1..=11).contains(&again.parse::<u64>().unwrap()), "{again}");
        // The page that asked can read why.
        assert_eq!(refused.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], SITE);

        let of = |address: &'static str| [("cloudfront-viewer-address", address)];
        let neighbour = ask(&service, Method::GET, &of("2001:db8:1:2:ffff::9:80")).await;
        assert_eq!(neighbour.status(), StatusCode::TOO_MANY_REQUESTS);
        let another = ask(&service, Method::GET, &of("192.0.2.7:4711")).await;
        assert_eq!(another.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn our_own_servers_are_not_one_visitor() {
        let service = service();
        let inside = too_often(&service, &[]).await;
        assert_eq!(inside.status(), StatusCode::OK);
        for ours in ["198.51.100.9:4711", "2001:db8:9:1:aa::7:4711"] {
            let answer = too_often(&service, &[("cloudfront-viewer-address", ours)]).await;
            assert_eq!(answer.status(), StatusCode::OK, "{ours}");
        }
    }

    #[tokio::test]
    async fn a_partner_s_key_counts_for_itself_and_only_through_their_address() {
        let service = service();
        let at = ("cloudfront-viewer-address", "192.0.2.7:4711");
        let key = ("x-api-key", "partner-key");
        let refused = too_often(&service, &[at, key, ("x-api-key-id", "gateway")]).await;
        assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
        // The address API Gateway asks from is not used up by it.
        let other = ask(&service, Method::GET, &[at]).await;
        assert_eq!(other.status(), StatusCode::OK);
        for sent in [&[at, key][..], &[at, ("x-api-key", "another")]] {
            let refused = ask(&service, Method::GET, sent).await;
            assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        }
    }

    #[tokio::test]
    async fn a_browser_reads_for_our_own_sites_alone() {
        let service = service();
        let asked = [
            ("origin", SITE),
            ("access-control-request-method", "PATCH"),
            ("access-control-request-headers", "authorization, if-match"),
        ];
        let preflight = ask(&service, Method::OPTIONS, &asked).await;
        assert_eq!(preflight.status(), StatusCode::OK);
        let allowed = |answer: &Response, name| answer.headers().get(name).cloned();
        let methods = allowed(&preflight, header::ACCESS_CONTROL_ALLOW_METHODS).unwrap();
        assert!(methods.to_str().unwrap().contains("PATCH"));
        for (site, reads) in [(SITE, true), ("https://another.example", false)] {
            let answer = ask(&service, Method::GET, &[("origin", site)]).await;
            let origin = allowed(&answer, header::ACCESS_CONTROL_ALLOW_ORIGIN);
            assert_eq!(origin.is_some(), reads, "{site}");
        }
    }

    #[test]
    fn a_setting_that_does_not_read_stops_the_start() {
        assert!(Front::read("{\"browser_origin\": []}").is_err());
        let site = "{\"browser_origins\": [\"https://a\\nb\"]}";
        assert!(Front::read(site).is_err());
    }
}
