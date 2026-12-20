//! Zitadel's user service (`/v2/users`), as one machine user's token reaches it: the import's and the sign-in links'.
//!
//! Zitadel answers by the instance its `Host` names (the issuer's), and as if the request came over HTTPS: TLS ends at
//! Cloudflare, so neither the import's own Zitadel nor the service's private name (Cloud Map) carries them.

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
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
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
