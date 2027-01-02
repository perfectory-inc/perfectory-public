//! What a service asks over HTTP: the hosts its own `service.json` names, and no other.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use anyhow::Context as _;
use reqwest::{
    dns::{Addrs, Name, Resolve, Resolving},
    redirect::Policy,
    retry, Client, ClientBuilder, IntoUrl, Method, RequestBuilder,
};
use serde::Deserialize;

use crate::request;

/// How long a connection may take to open. A copy that has gone answers nothing at all, and its address is still told
/// for a few seconds after it.
const CONNECTS_WITHIN: Duration = Duration::from_secs(2);

/// What a service says of itself (`service.json`): each host it calls, one with a dot outside the VPC, and the most
/// seconds one answer of it may take. None is said (`null`) of what does not ask it through [`outward`].
#[derive(Deserialize)]
struct Service {
    calls: BTreeMap<String, Option<u64>>,
}

/// The way to `call`, one of the hosts outside that the service of `service_json` says it calls.
///
/// Its answer is waited for as long as its line says; a question may say less of itself, as someone waits on it. No
/// other public host is reached, and an answer that sends it elsewhere is not followed: an address is only ever the
/// settings'. A question that reached no one is asked once more of the address its name has then, and one that only
/// reads also when its answer was cut off. What a service asks through an AWS SDK does not come this way.
///
/// # Errors
/// `service_json` does not say how long `call` may take, or `call` is a service of ours ([`inward`]).
pub fn outward(service_json: &str, call: &str) -> anyhow::Result<ClientBuilder> {
    anyhow::ensure!(
        call.contains('.'),
        "{call} is a service of ours: ask it through `inward`"
    );
    way(service_json, call)
}

/// The way to `call`, a service of ours that the service of `service_json` says it calls. As [`outward`], and each question
/// carries the number of the request it is asked for.
///
/// # Errors
/// `service_json` does not say how long `call` may take, `call` is a host outside, or the client cannot be built.
pub fn inward(service_json: &str, call: &str) -> anyhow::Result<Inward> {
    anyhow::ensure!(
        !call.contains('.'),
        "{call} is not a service of ours: it is not told a request's number"
    );
    Ok(Inward(way(service_json, call)?.build()?))
}

/// What asks one of our own services.
#[derive(Clone, Debug)]
pub struct Inward(Client);

impl Inward {
    /// A question to read `url`.
    pub fn get(&self, url: impl IntoUrl) -> RequestBuilder {
        let asked = self.0.get(url);
        match request::answering() {
            Some(number) => asked.header(request::HEADER, number),
            None => asked,
        }
    }
}

fn way(service_json: &str, call: &str) -> anyhow::Result<ClientBuilder> {
    let Service { calls } =
        serde_json::from_str(service_json).context("service.json names no calls")?;
    let seconds = calls.get(call).copied().flatten();
    let seconds =
        seconds.with_context(|| format!("service.json does not say how long {call} may take"))?;
    Ok(asked_again(Named(call.to_owned())).timeout(Duration::from_secs(seconds)))
}

/// A client that finds hosts by `names`, and asks once more what did not get through.
fn asked_again(names: impl Resolve + 'static) -> ClientBuilder {
    let once_more = retry::for_host(AnyHost).max_retries_per_request(1);
    let once_more = once_more.classify_fn(|asked| {
        let error = asked
            .error()
            .and_then(<dyn std::error::Error>::downcast_ref);
        let again = error.is_some_and(|error: &reqwest::Error| {
            error.is_connect() || (asked.method() == Method::GET && !error.is_timeout())
        });
        if again {
            asked.retryable()
        } else {
            asked.success()
        }
    });
    reqwest::Client::builder()
        .redirect(Policy::none())
        .connect_timeout(CONNECTS_WITHIN)
        .retry(once_more)
        .dns_resolver(Arc::new(names))
}

/// Every host a client asks: [`Named`] says which that is.
struct AnyHost;

impl PartialEq<&str> for AnyHost {
    fn eq(&self, _: &&str) -> bool {
        true
    }
}

/// Looks up the name of this call alone.
struct Named(String);

impl Named {
    /// Whether `host` is the call, or a name no public DNS has: one word, or the VPC's own (`.internal`).
    fn asks(&self, host: &str) -> bool {
        !host.contains('.') || host.ends_with(".internal") || self.0 == host
    }
}

impl Resolve for Named {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        let asks = self.asks(&host);
        let call = self.0.clone();
        Box::pin(async move {
            if !asks {
                return Err(format!("{host} is not {call}, the call this was made for").into());
            }
            let found = tokio::net::lookup_host((host, 0)).await?;
            Ok::<Addrs, Box<dyn std::error::Error + Send + Sync>>(Box::new(found))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{
        net::SocketAddr,
        sync::{
            atomic::{AtomicU32, Ordering},
            Arc,
        },
    };

    use reqwest::dns::{Addrs, Name, Resolve, Resolving};
    use tokio::{io::AsyncReadExt as _, net::TcpListener};
    use wiremock::{
        matchers::{header, method, path},
        Mock, MockServer, ResponseTemplate,
    };

    use super::{asked_again, inward, outward, Named};

    #[test]
    fn a_host_is_asked_by_its_whole_name() {
        let named = Named("api.example.com".to_owned());
        for asked in [
            "localhost",
            "member-api.platform.internal",
            "api.example.com",
        ] {
            assert!(named.asks(asked), "{asked}");
        }
        for not in [
            "example.com",
            "x.api.example.com",
            "api.example.com.example.net",
            "internal.example.com",
        ] {
            assert!(!named.asks(not), "{not}");
        }
    }

    #[test]
    fn a_call_says_how_long_it_may_take() {
        let says =
            r#"{ "calls": { "data-api": 3, "a.example.com": 3, "login.example.com": null } }"#;
        assert!(inward(says, "data-api").is_ok());
        assert!(outward(says, "a.example.com").is_ok());
        assert!(outward(says, "login.example.com").is_err());
        assert!(inward(says, "member-api").is_err());
        // One of ours is told the request's number, and no one else is.
        assert!(outward(says, "data-api").is_err());
        assert!(inward(says, "a.example.com").is_err());
    }

    #[tokio::test]
    async fn a_service_of_ours_is_told_the_number_of_the_request_it_is_asked_for(
    ) -> anyhow::Result<()> {
        let there = MockServer::start().await;
        Mock::given(header("x-request-id", "the-number"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&there)
            .await;
        let client = inward(r#"{ "calls": { "data-api": 3 } }"#, "data-api")?;
        let url = format!("http://localhost:{}/", there.address().port());
        let asked = crate::request::as_if_answering("the-number", client.get(&url).send());
        // The question is made outside the request: it has no number.
        assert_eq!(asked.await?.status(), 404);
        let asked =
            crate::request::as_if_answering("the-number", async { client.get(&url).send().await });
        assert_eq!(asked.await?.status(), 200);
        Ok(())
    }

    #[tokio::test]
    async fn no_other_host_is_reached_and_no_answer_sends_it_elsewhere() -> anyhow::Result<()> {
        let there = MockServer::start().await;
        Mock::given(path("/moved"))
            .respond_with(ResponseTemplate::new(302).insert_header("location", "/elsewhere"))
            .mount(&there)
            .await;
        let client = outward(r#"{ "calls": { "a.example.com": 3 } }"#, "a.example.com")?.build()?;
        let port = there.address().port();
        let moved = client
            .get(format!("http://localhost:{port}/moved"))
            .send()
            .await?;
        assert_eq!(moved.status(), 302);

        let refused = client.get("http://api.example.com/").send().await;
        let Err(refused) = refused else {
            anyhow::bail!("a host nobody named answered");
        };
        assert!(refused.is_connect());
        assert!(
            format!("{:#}", anyhow::Error::from(refused)).contains("the call this was made for")
        );
        Ok(())
    }

    /// A name that has the address of a copy that has gone the first time it is asked, and a standing one's after.
    #[derive(Default)]
    struct Moves(AtomicU32);

    impl Resolve for Moves {
        fn resolve(&self, _: Name) -> Resolving {
            let last = if self.0.fetch_add(1, Ordering::Relaxed) == 0 {
                2
            } else {
                1
            };
            let found = std::iter::once(SocketAddr::from(([127, 0, 0, last], 0)));
            Box::pin(async move { Ok(Box::new(found) as Addrs) })
        }
    }

    #[tokio::test]
    async fn what_reached_no_one_is_asked_again_where_its_name_points_then() -> anyhow::Result<()> {
        let there = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&there)
            .await;
        let client = asked_again(Moves::default()).build()?;
        let asked = client.post(format!("http://data-api:{}/", there.address().port()));
        assert_eq!(asked.body("said").send().await?.status(), 200);
        Ok(())
    }

    #[tokio::test]
    async fn a_write_whose_answer_was_cut_off_is_not_asked_again() -> anyhow::Result<()> {
        let cuts = TcpListener::bind("127.0.0.1:0").await?;
        let to = format!("http://{}/", cuts.local_addr()?);
        let heard = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&heard);
        tokio::spawn(async move {
            while let Ok((mut asked, _)) = cuts.accept().await {
                count.fetch_add(1, Ordering::Relaxed);
                let _ = asked.read(&mut [0; 1024]).await;
            }
        });
        let client = asked_again(Named(String::new())).build()?;
        assert!(client.post(&to).body("said").send().await.is_err());
        assert_eq!(heard.swap(0, Ordering::Relaxed), 1);
        assert!(client.get(&to).send().await.is_err());
        assert_eq!(heard.load(Ordering::Relaxed), 2);
        Ok(())
    }
}
