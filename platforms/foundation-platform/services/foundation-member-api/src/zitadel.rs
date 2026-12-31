//! Zitadel's user service (`/v2/users`), as one machine user's token reaches it: the import's and the sign-in links'.
//!
//! Zitadel answers by the instance its `Host` names (the issuer's), and as if the request came over HTTPS: TLS ends at
//! Cloudflare, so neither the import's own Zitadel nor the service's private name (Cloud Map) carries them.

use serde_json::{json, Value};

/// The domain of the e-mail Zitadel is given for a member (it requires one): reserved, never delivered (RFC 2606).
const NO_EMAIL_DOMAIN: &str = "no-email.invalid";

/// The number a new user is.
#[must_use]
pub fn new_number() -> String {
    uuid::Uuid::now_v7().as_u128().to_string()
}

/// The `AddHumanUser` body of a member in `organization`: the number `id` and nothing of the person.
///
/// Zitadel keeps what it was told for good (its events), and what a member is lives in our store.
#[must_use]
pub fn numbered_user(id: &str, organization: &str) -> Value {
    json!({
        "userId": id,
        "username": id,
        "organization": { "orgId": organization },
        "profile": { "givenName": "회원", "familyName": "회원", "displayName": "회원" },
        // The code comes back to us and is dropped: no mail goes out.
        "email": { "email": format!("{id}@{NO_EMAIL_DOMAIN}"), "returnCode": {} },
    })
}

/// One machine user's way to Zitadel's user service.
pub struct Api {
    client: reqwest::Client,
    url: String,
    issuer_host: String,
    token: String,
}

impl Api {
    /// Zitadel at `url`, found by its issuer `issuer_host`, as the machine user `token` is.
    ///
    /// # Errors
    /// The HTTP client cannot be built.
    pub fn new(url: String, issuer_host: String, token: String) -> anyhow::Result<Self> {
        let client = service_shell::outward(crate::SERVICE)?
            .timeout(std::time::Duration::from_secs(30))
            // A Zitadel that stops ends the connections kept to it unannounced, under a request that is on its way.
            .pool_max_idle_per_host(0)
            .build()?;
        Ok(Self {
            client,
            url,
            issuer_host,
            token,
        })
    }

    /// A request of `method` to `path` under the user service's URL.
    pub fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.url))
            .bearer_auth(&self.token)
            .header("Host", &self.issuer_host)
            .header("X-Forwarded-Proto", "https")
    }
}
