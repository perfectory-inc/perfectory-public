//! What a service asks over HTTP: the hosts its own `service.json` names, and no other.

use std::sync::Arc;

use anyhow::Context as _;
use reqwest::{
    dns::{Addrs, Name, Resolve, Resolving},
    redirect::Policy,
    ClientBuilder,
};
use serde::Deserialize;

/// What a service says of itself (`service.json`): a call with a dot is a host outside the VPC.
#[derive(Deserialize)]
struct Service {
    calls: Vec<String>,
}

/// The way to every host the service of `service_json` says it calls, and to those inside the VPC.
///
/// A name it does not say is not looked up, and an answer that sends it elsewhere is not followed: an address is only
/// ever the settings'. What it asks through an AWS SDK does not come this way.
///
/// # Errors
/// `service_json` names no calls.
pub fn outward(service_json: &str) -> anyhow::Result<ClientBuilder> {
    let Service { calls } =
        serde_json::from_str(service_json).context("service.json names no calls")?;
    Ok(reqwest::Client::builder()
        .redirect(Policy::none())
        .dns_resolver(Arc::new(Named(calls))))
}

/// Looks up the names of these calls alone.
struct Named(Vec<String>);

impl Named {
    /// Whether `host` is one of the calls, or a name no public DNS has: one word, or the VPC's own (`.internal`).
    fn asks(&self, host: &str) -> bool {
        !host.contains('.') || host.ends_with(".internal") || self.0.iter().any(|call| call == host)
    }
}

impl Resolve for Named {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        let asks = self.asks(&host);
        Box::pin(async move {
            if !asks {
                return Err(format!("{host} is not in this service's service.json").into());
            }
            let found = tokio::net::lookup_host((host, 0)).await?;
            Ok::<Addrs, Box<dyn std::error::Error + Send + Sync>>(Box::new(found))
        })
    }
}

#[cfg(test)]
mod tests {
    use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

    use super::{outward, Named};

    #[test]
    fn a_host_is_asked_by_its_whole_name() {
        let named = Named(vec!["member-api".to_owned(), "api.example.com".to_owned()]);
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

    #[tokio::test]
    async fn no_other_host_is_reached_and_no_answer_sends_it_elsewhere() -> anyhow::Result<()> {
        let there = MockServer::start().await;
        Mock::given(path("/moved"))
            .respond_with(ResponseTemplate::new(302).insert_header("location", "/elsewhere"))
            .mount(&there)
            .await;
        let client = outward(r#"{ "calls": ["data-api"] }"#)?.build()?;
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
        assert!(format!("{:#}", anyhow::Error::from(refused)).contains("service.json"));
        Ok(())
    }
}
