// Fixture for tools/semgrep/rules/one-jwks-verifier.yml (`opengrep scan --test`). Not compiled.

struct Discovery {
    // ruleid: one-jwks-verifier
    jwks_uri: String,
}

// ruleid: one-jwks-verifier
struct Jwks {
    keys: Vec<Key>,
}

async fn keys(http: &Client, discovery: &Discovery) -> Result<JwkSet, Error> {
    http.get(&discovery.jwks_uri)
        .send()
        .await?
        // ruleid: one-jwks-verifier
        .json::<JwkSet>()
        .await
}

fn key(n: &str, e: &str) -> Result<DecodingKey, Error> {
    // ruleid: one-jwks-verifier
    DecodingKey::from_rsa_components(n, e)
}

// ok: one-jwks-verifier
async fn verified(keys: &OidcSigningKeys, kid: &str) -> Result<DecodingKey, SigningKeyError> {
    keys.decoding_key(kid).await
}
