//! The identity verification agency NICE, by its 통합인증 API v1.0 (NICE's own guide, not the TTA standard API).
//!
//! A verification is two steps and keeps nothing between them. `start` asks NICE for a verification window and hands
//! the web a handle: NICE's request and transaction numbers, the caller and the time, sealed with a key only this
//! service derives. The web opens the window, NICE sends the person back to the web's return URL with a
//! `web_transaction_id`, and the web sends `<handle>.<web_transaction_id>` with its request. `verify` opens the handle,
//! refuses it for another caller or past ten minutes, asks NICE for the result, checks its integrity value and decrypts
//! it. Nothing of the result is kept here: the caller seals all of it with the member's key.

use std::{
    num::NonZeroU32,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use aes_gcm::{
    aead::{consts::U16, generic_array::GenericArray, Aead, KeyInit},
    aes::Aes256,
    AesGcm,
};
use async_trait::async_trait;
use aws_lc_rs::{
    aead::{Aad, Nonce, RandomizedNonceKey, AES_256_GCM, NONCE_LEN},
    hkdf, hmac, pbkdf2,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::identity::{IdentityError, IdentityVerifier, Started, VerifiedPerson};

/// NICE's API host (the guide's 2.1).
pub const NICE_URL: &str = "https://auth.niceid.co.kr";

/// The longest a member waits for NICE: past it the verification is unavailable, never refused.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);

/// How long a started verification may be finished, in seconds: the TTA standard's ten minutes.
const FINISH_WITHIN_S: i64 = 10 * 60;

/// A token is renewed this long before NICE's expiry, so no request goes out on one about to lapse.
const RENEW_BEFORE_MS: i64 = 10 * 60 * 1000;

/// The result codes that say something of the member's own window: no such verification (3029), not finished or past its
/// time (3032), its result given already (3033). Any other is NICE's trouble or our set-up's, and no refusal of a person.
const REFUSALS: [&str; 3] = ["3029", "3032", "3033"];

/// The result codes of a token NICE no longer takes: the call is worth one more with a new one.
const TOKEN_ENDED: [&str; 10] = [
    "1003", "1004", "1012", "1013", "3041", "3042", "3043", "3044", "3045", "3046",
];

/// What a handle is sealed to, so no other sealed value of the service opens as one.
const HANDLE_AAD: &[u8] = b"member identity verification handle v1";

/// The client NICE issued at the contract: the secret's two values.
#[derive(Deserialize)]
pub struct NiceClient {
    /// The client's id.
    pub client_id: String,
    /// The client's secret: also the key handles are sealed under.
    pub client_secret: String,
}

/// The client in the secret's JSON: none for `{}` (no contract yet: verification answers 503), both values or an
/// error, never one alone.
///
/// # Errors
/// The JSON is not an object of both non-blank values or none.
pub fn client(secret: &str) -> anyhow::Result<Option<NiceClient>> {
    let value: serde_json::Value =
        serde_json::from_str(secret).map_err(|_| anyhow::anyhow!("the NICE secret is not JSON"))?;
    if value.as_object().is_some_and(serde_json::Map::is_empty) {
        return Ok(None);
    }
    let client: NiceClient = serde_json::from_value(value).map_err(|_| {
        anyhow::anyhow!("the NICE secret holds client_id and client_secret, or nothing")
    })?;
    anyhow::ensure!(
        !client.client_id.trim().is_empty() && !client.client_secret.trim().is_empty(),
        "the NICE secret's client_id and client_secret are not blank"
    );
    Ok(Some(client))
}

/// An access token and the key material NICE encrypts a result with for it (the guide's 3.1).
#[derive(Clone)]
struct Token {
    bearer: String,
    ticket: String,
    iterators: NonZeroU32,
    /// Epoch milliseconds.
    expires_in: i64,
}

#[derive(Deserialize)]
struct Answer {
    result_code: String,
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    ticket: Option<String>,
    #[serde(default)]
    iterators: Option<u32>,
    #[serde(default)]
    auth_url: Option<String>,
    #[serde(default)]
    transaction_id: Option<String>,
    #[serde(default)]
    enc_data: Option<String>,
    #[serde(default)]
    integrity_value: Option<String>,
}

/// The fields of a decrypted result this service reads (the guide's 4); the whole is kept sealed as NICE wrote it.
#[derive(Deserialize)]
struct Person {
    ci: String,
    name: String,
    /// Of a phone verification, and only when the contract opens the item.
    #[serde(default)]
    mobile_no: Option<String>,
}

/// What a handle carries: whose verification it is, NICE's numbers for it, and when it started (epoch seconds).
#[derive(Serialize, Deserialize)]
struct Handle {
    subject: String,
    request_no: String,
    transaction_id: String,
    started_at: i64,
}

/// NICE.
pub struct Nice {
    http: reqwest::Client,
    url: String,
    client: NiceClient,
    /// Seals handles: derived from the client secret, so a new secret ends the verifications under way, nothing else.
    handles: RandomizedNonceKey,
    /// The origins a window may send the person back to (contract `browser_origins`).
    return_origins: Vec<String>,
    token: Mutex<Option<Token>>,
}

/// The handle key's length, for HKDF.
struct HandleKeyLen;

impl hkdf::KeyType for HandleKeyLen {
    fn len(&self) -> usize {
        32
    }
}

impl Nice {
    /// NICE at `url` (`NICE_URL`; a test's server) for `client`, sending people back to `return_origins` alone.
    ///
    /// # Errors
    /// No origin is given, the handle key cannot be derived, or the HTTP client cannot be built.
    pub fn new(url: &str, client: NiceClient, return_origins: Vec<String>) -> anyhow::Result<Self> {
        anyhow::ensure!(
            !return_origins.is_empty(),
            "no origin a verification may return to"
        );
        let mut key = [0_u8; 32];
        hkdf::Salt::new(hkdf::HKDF_SHA256, HANDLE_AAD)
            .extract(client.client_secret.as_bytes())
            .expand(&[b"handle key"], HandleKeyLen)
            .and_then(|okm| okm.fill(&mut key))
            .map_err(|_| anyhow::anyhow!("the handle key cannot be derived"))?;
        let handles = RandomizedNonceKey::new(&AES_256_GCM, &key)
            .map_err(|_| anyhow::anyhow!("the handle key is not 32 bytes"))?;
        Ok(Self {
            http: service_shell::outward(crate::SERVICE)?
                .timeout(ANSWER_WITHIN)
                .build()?,
            url: url.trim_end_matches('/').to_owned(),
            client,
            handles,
            return_origins,
            token: Mutex::new(None),
        })
    }

    fn seal(&self, handle: &Handle) -> Result<String, IdentityError> {
        let unsealable = || IdentityError::Unavailable("a handle could not be sealed".to_owned());
        let mut body = serde_json::to_vec(handle).map_err(|_| unsealable())?;
        let nonce = self
            .handles
            .seal_in_place_append_tag(Aad::from(HANDLE_AAD), &mut body)
            .map_err(|_| unsealable())?;
        let mut sealed = nonce.as_ref().to_vec();
        sealed.extend(body);
        Ok(URL_SAFE_NO_PAD.encode(sealed))
    }

    /// The handle `text` seals, when this service sealed it.
    fn open_handle(&self, text: &str) -> Option<Handle> {
        let sealed = URL_SAFE_NO_PAD.decode(text).ok()?;
        if sealed.len() < NONCE_LEN {
            return None;
        }
        let (nonce, body) = sealed.split_at(NONCE_LEN);
        let mut body = body.to_vec();
        let plain = self
            .handles
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce).ok()?,
                Aad::from(HANDLE_AAD),
                &mut body,
            )
            .ok()?;
        serde_json::from_slice(plain).ok()
    }

    /// POSTs `body` to the API `operation` with `authorization`: NICE's answer when its result code is 0000, `Ok(Err)`
    /// with the code when it is another.
    async fn ask(
        &self,
        operation: &str,
        authorization: String,
        body: serde_json::Value,
    ) -> Result<Result<Answer, String>, IdentityError> {
        let response = self
            .http
            .post(format!("{}/ido/intc/v1.0/auth/{operation}", self.url))
            .header(reqwest::header::AUTHORIZATION, authorization)
            .header("X-Intc-DevLang", "Linux/Rust")
            .json(&body)
            .send()
            .await
            .map_err(|error| {
                IdentityError::Unavailable(format!(
                    "NICE {operation} could not be reached (timeout: {})",
                    error.is_timeout()
                ))
            })?;
        // A result code comes with an error status too (1xxx).
        let status = response.status();
        let answer: Answer = response.json().await.map_err(|_| {
            IdentityError::Unavailable(format!("NICE {operation} answered {status} and no result"))
        })?;
        Ok(if answer.result_code == "0000" {
            Ok(answer)
        } else {
            Err(answer.result_code)
        })
    }

    /// `ask` with a token, and once more with a new one when NICE no longer takes it: the answer and the token it is
    /// for, or the result code.
    async fn ask_with_token(
        &self,
        operation: &str,
        body: serde_json::Value,
    ) -> Result<Result<(Answer, Token), String>, IdentityError> {
        let token = self.token(None).await?;
        let first = self
            .ask(operation, format!("Bearer {}", token.bearer), body.clone())
            .await?;
        match first {
            Err(code) if TOKEN_ENDED.contains(&code.as_str()) => {
                let token = self.token(Some(&token.bearer)).await?;
                let again = self
                    .ask(operation, format!("Bearer {}", token.bearer), body)
                    .await?;
                Ok(again.map(|answer| (answer, token)))
            }
            first => Ok(first.map(|answer| (answer, token))),
        }
    }

    /// A token good for the next request, waited for no longer than NICE's own answer: those behind one who waits for a
    /// stalled NICE are not each made to wait it out in turn.
    async fn token(&self, ended: Option<&str>) -> Result<Token, IdentityError> {
        tokio::time::timeout(ANSWER_WITHIN, self.held_or_new_token(ended))
            .await
            .map_err(|_| {
                IdentityError::Unavailable("NICE token was not answered in time".to_owned())
            })?
    }

    /// The token held while it is good and not the `ended` one, a new one past it (24 hours each).
    async fn held_or_new_token(&self, ended: Option<&str>) -> Result<Token, IdentityError> {
        let mut held = self.token.lock().await;
        let now = epoch_ms();
        if let Some(token) = held
            .as_ref()
            .filter(|t| t.expires_in - RENEW_BEFORE_MS > now && ended != Some(t.bearer.as_str()))
        {
            return Ok(token.clone());
        }
        let basic = URL_SAFE_NO_PAD.encode(format!(
            "{}:{}",
            self.client.client_id, self.client.client_secret
        ));
        let answer = self
            .ask(
                "token",
                format!("Basic {basic}"),
                json!({ "grant_type": "client_credentials", "request_no": request_no() }),
            )
            .await?
            .map_err(|code| not_set_up("token", &code))?;
        let (Some(access_token), Some(expires_in), Some(ticket), Some(iterators)) = (
            answer.access_token,
            answer.expires_in,
            answer.ticket,
            answer.iterators.and_then(NonZeroU32::new),
        ) else {
            return Err(IdentityError::Unavailable(
                "NICE token answered without its token or key material".to_owned(),
            ));
        };
        let token = Token {
            bearer: access_token,
            ticket,
            iterators,
            expires_in,
        };
        *held = Some(token.clone());
        drop(held);
        Ok(token)
    }
}

#[async_trait]
impl IdentityVerifier for Nice {
    async fn start(&self, subject: &str, return_url: &str) -> Result<Started, IdentityError> {
        // The window sends its id to return_url: only to an app of ours.
        let origin = reqwest::Url::parse(return_url).map(|url| url.origin().ascii_serialization());
        if !origin.is_ok_and(|origin| self.return_origins.contains(&origin)) {
            return Err(IdentityError::Refused);
        }
        let request_no = request_no();
        let (answer, _) = self
            .ask_with_token(
                "url",
                // Phone verification alone (M), the 본인확인 bought; the window offers what svc_types names.
                json!({
                    "request_no": request_no,
                    "return_url": return_url,
                    "svc_types": ["M"],
                    "method_type": "GET",
                }),
            )
            .await?
            .map_err(|code| not_set_up("url", &code))?;
        let (Some(auth_url), Some(transaction_id)) = (answer.auth_url, answer.transaction_id)
        else {
            return Err(IdentityError::Unavailable(
                "NICE url answered without its window or transaction".to_owned(),
            ));
        };
        let handle = self.seal(&Handle {
            subject: subject.to_owned(),
            request_no,
            transaction_id,
            started_at: epoch_ms() / 1000,
        })?;
        Ok(Started { auth_url, handle })
    }

    async fn verify(&self, subject: &str, token: &str) -> Result<VerifiedPerson, IdentityError> {
        // A window's id is worth a result only to whoever opened it, within ten minutes; NICE gives one result a window.
        let (handle, web_transaction_id) = token.split_once('.').ok_or(IdentityError::Refused)?;
        let handle = self.open_handle(handle).ok_or(IdentityError::Refused)?;
        let age = epoch_ms() / 1000 - handle.started_at;
        if handle.subject != subject || !(0..=FINISH_WITHIN_S).contains(&age) {
            return Err(IdentityError::Refused);
        }
        // NICE encrypts for the token of this request, so its ticket opens the answer.
        let (answer, access) = self
            .ask_with_token(
                "result",
                json!({
                    "web_transaction_id": web_transaction_id,
                    "transaction_id": handle.transaction_id,
                    "request_no": handle.request_no,
                }),
            )
            .await?
            .map_err(|code| {
                if REFUSALS.contains(&code.as_str()) {
                    tracing::info!(code, "NICE refused a verification");
                    IdentityError::Refused
                } else {
                    not_set_up("result", &code)
                }
            })?;
        let (Some(enc_data), Some(integrity_value)) = (answer.enc_data, answer.integrity_value)
        else {
            return Err(IdentityError::Unavailable(
                "NICE result answered without its data".to_owned(),
            ));
        };
        let plain = open(
            &key_string(&access.ticket, &handle.transaction_id, access.iterators),
            &enc_data,
            &integrity_value,
        )
        .ok_or_else(|| {
            IdentityError::Unavailable("NICE's result does not open with its key".to_owned())
        })?;
        let person: Person = serde_json::from_slice(&plain).map_err(|_| {
            IdentityError::Unavailable("NICE's result names no CI or name".to_owned())
        })?;
        let given = String::from_utf8(plain)
            .map_err(|_| IdentityError::Unavailable("NICE's result is not text".to_owned()))?;
        Ok(VerifiedPerson {
            agency: "nice",
            ci: person.ci,
            name: person.name,
            phone: person.mobile_no,
            given,
        })
    }
}

/// NICE's `code` for `operation`, which is no answer about a person.
fn not_set_up(operation: &str, code: &str) -> IdentityError {
    IdentityError::Unavailable(format!("NICE {operation} answered result code {code}"))
}

/// A request number NICE echoes: 20 to 50 bytes, unique (32 hex digits).
fn request_no() -> String {
    Uuid::new_v4().simple().to_string()
}

fn epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The key string both keys are cut from: PBKDF2-HMAC-SHA256 of the ticket, salted with the transaction id, 512 bits,
/// in unpadded URL-safe base64 (the guide's 3.1 [1]).
fn key_string(ticket: &str, transaction_id: &str, iterators: NonZeroU32) -> String {
    let mut derived = [0_u8; 64];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iterators,
        transaction_id.as_bytes(),
        ticket.as_bytes(),
        &mut derived,
    );
    URL_SAFE_NO_PAD.encode(derived)
}

/// The result `enc_data` holds, when `integrity_value` is its HMAC: the symmetric key is the key string's first 32
/// characters and the HMAC key its 48th to 80th, as text (the guide's 3.1 [2]); `enc_data` is the IV, 16 bytes, then
/// AES-256-GCM's ciphertext and 128-bit tag (3.3). None for anything that does not check.
fn open(key_string: &str, enc_data: &str, integrity_value: &str) -> Option<Vec<u8>> {
    let (key, hmac_key) = (key_string.get(..32)?, key_string.get(48..80)?);
    let tag = URL_SAFE_NO_PAD
        .decode(integrity_value.trim_end_matches('='))
        .ok()?;
    hmac::verify(
        &hmac::Key::new(hmac::HMAC_SHA256, hmac_key.as_bytes()),
        enc_data.as_bytes(),
        &tag,
    )
    .ok()?;
    let sealed = URL_SAFE_NO_PAD
        .decode(enc_data.trim_end_matches('='))
        .ok()?;
    if sealed.len() < 32 {
        return None;
    }
    let (iv, ciphertext) = sealed.split_at(16);
    AesGcm::<Aes256, U16>::new_from_slice(key.as_bytes())
        .ok()?
        .decrypt(GenericArray::from_slice(iv), ciphertext)
        .ok()
}

#[cfg(test)]
mod tests {
    use wiremock::{
        matchers::{body_partial_json, header, method, path},
        Mock, MockServer, ResponseTemplate,
    };

    use super::*;

    /// What NICE sends for `plain` under `key_string`: the IV, then the sealed text, and its integrity value.
    fn seal_result(key_string: &str, plain: &[u8]) -> anyhow::Result<(String, String)> {
        let iv = [7_u8; 16];
        let mut sealed = iv.to_vec();
        sealed.extend(
            AesGcm::<Aes256, U16>::new_from_slice(&key_string.as_bytes()[..32])
                .map_err(|e| anyhow::anyhow!("{e}"))?
                .encrypt(GenericArray::from_slice(&iv), plain)
                .map_err(|e| anyhow::anyhow!("{e}"))?,
        );
        let enc_data = URL_SAFE_NO_PAD.encode(sealed);
        let tag = hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, &key_string.as_bytes()[48..80]),
            enc_data.as_bytes(),
        );
        Ok((enc_data, URL_SAFE_NO_PAD.encode(tag.as_ref())))
    }

    fn iterators(n: u32) -> NonZeroU32 {
        NonZeroU32::new(n).unwrap_or(NonZeroU32::MIN)
    }

    fn client() -> NiceClient {
        NiceClient {
            client_id: "an-id".to_owned(),
            client_secret: "a-secret".to_owned(),
        }
    }

    #[test]
    fn the_key_string_is_pbkdf2_of_the_ticket_salted_with_the_transaction() {
        // RFC 7914 §11's PBKDF2-HMAC-SHA256 vector (P="passwd", S="salt", c=1, dkLen=64), in NICE's encoding.
        assert_eq!(
            key_string("passwd", "salt", iterators(1)),
            "VawEblbjCJ_sFpHCJUS2BflBhSFt3gRl5oudV8INrLxJypzM8Xm2RZkWZLOdd-8xfHG4RbHjC9UJESBB06GXgw"
        );
    }

    #[test]
    fn a_result_opens_only_with_its_integrity_value() -> anyhow::Result<()> {
        let key = key_string("a-ticket", "a-transaction", iterators(66));
        let plain = r#"{"name":"홍길동","ci":"c-i","di":"d-i","birthdate":"18000101"}"#.as_bytes();
        let (enc_data, integrity) = seal_result(&key, plain)?;
        assert_eq!(open(&key, &enc_data, &integrity).as_deref(), Some(plain));
        let other = key_string("a-ticket", "another-transaction", iterators(66));
        assert_eq!(open(&other, &enc_data, &integrity), None);
        let (_, wrong) = seal_result(&key, b"something else")?;
        assert_eq!(open(&key, &enc_data, &wrong), None);
        Ok(())
    }

    #[test]
    fn the_secret_is_both_values_or_none() -> anyhow::Result<()> {
        assert!(super::client("{}")?.is_none());
        let both = super::client(r#"{"client_id":"id","client_secret":"secret"}"#)?
            .ok_or_else(|| anyhow::anyhow!("both values give a client"))?;
        assert_eq!(
            (both.client_id.as_str(), both.client_secret.as_str()),
            ("id", "secret")
        );
        assert!(super::client(r#"{"client_id":"id"}"#).is_err());
        assert!(super::client(r#"{"client_id":"id","client_secret":" "}"#).is_err());
        assert!(super::client("not json").is_err());
        Ok(())
    }

    const RESULT: &str = r#"{"name":"홍길동","ci":"c-i","di":"d-i","mobile_no":"01000000000"}"#;

    /// NICE as its guide answers: a token, a window, and the result sealed for that token.
    async fn nice() -> anyhow::Result<MockServer> {
        let server = MockServer::start().await;
        let basic = URL_SAFE_NO_PAD.encode("an-id:a-secret");
        Mock::given(method("POST"))
            .and(path("/ido/intc/v1.0/auth/token"))
            .and(header("authorization", format!("Basic {basic}").as_str()))
            .and(body_partial_json(
                json!({ "grant_type": "client_credentials" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "result_code": "0000", "access_token": "a-token", "token_type": "Bearer",
                "expires_in": epoch_ms() + 86_400_000, "ticket": "a-ticket", "iterators": 66,
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/ido/intc/v1.0/auth/url"))
            .and(header("authorization", "Bearer a-token"))
            .and(body_partial_json(json!({ "svc_types": ["M"], "method_type": "GET" })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "result_code": "0000", "auth_url": "https://window.test/S1", "transaction_id": "a-transaction",
            })))
            .mount(&server)
            .await;
        let key = key_string("a-ticket", "a-transaction", iterators(66));
        let (enc_data, integrity_value) = seal_result(&key, RESULT.as_bytes())?;
        Mock::given(method("POST"))
            .and(path("/ido/intc/v1.0/auth/result"))
            .and(body_partial_json(
                json!({ "web_transaction_id": "w-1", "transaction_id": "a-transaction" }),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "result_code": "0000", "enc_data": enc_data, "integrity_value": integrity_value,
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/ido/intc/v1.0/auth/result"))
            .and(body_partial_json(json!({ "web_transaction_id": "w-used" })))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "result_code": "3033" })),
            )
            .mount(&server)
            .await;
        // Not of the person: a parameter it does not take, an answer that is none, one its key does not open.
        for (window, answer) in [
            (
                "w-setup",
                ResponseTemplate::new(400).set_body_json(json!({ "result_code": "1002" })),
            ),
            (
                "w-down",
                ResponseTemplate::new(502).set_body_string("no gateway"),
            ),
            (
                "w-changed",
                ResponseTemplate::new(200).set_body_json(json!({
                    "result_code": "0000", "enc_data": "AAAA", "integrity_value": "AAAA",
                })),
            ),
        ] {
            Mock::given(method("POST"))
                .and(path("/ido/intc/v1.0/auth/result"))
                .and(body_partial_json(json!({ "web_transaction_id": window })))
                .respond_with(answer)
                .mount(&server)
                .await;
        }
        Ok(server)
    }

    #[tokio::test]
    async fn a_verification_started_by_its_caller_gives_the_person_once_nice_confirms(
    ) -> anyhow::Result<()> {
        let server = nice().await?;
        let nice = Nice::new(&server.uri(), client(), vec!["https://app.test".to_owned()])?;
        let started = nice
            .start("sub-1", "https://app.test/identity/return")
            .await?;
        assert_eq!(started.auth_url, "https://window.test/S1");
        let token = format!("{}.w-1", started.handle);
        let person = nice.verify("sub-1", &token).await?;
        assert_eq!(
            (
                person.ci.as_str(),
                person.name.as_str(),
                person.phone.as_deref()
            ),
            ("c-i", "홍길동", Some("01000000000"))
        );
        assert_eq!(person.given, RESULT, "all of it, as NICE wrote it");
        // The same window's id for someone else, a used one, a handle not sealed here: refused.
        assert!(matches!(
            nice.verify("sub-2", &token).await,
            Err(IdentityError::Refused)
        ));
        let used = format!("{}.w-used", started.handle);
        assert!(matches!(
            nice.verify("sub-1", &used).await,
            Err(IdentityError::Refused)
        ));
        assert!(matches!(
            nice.verify("sub-1", "forged.w-1").await,
            Err(IdentityError::Refused)
        ));
        for window in ["w-setup", "w-down", "w-changed"] {
            let trouble = format!("{}.{window}", started.handle);
            assert!(
                matches!(
                    nice.verify("sub-1", &trouble).await,
                    Err(IdentityError::Unavailable(_))
                ),
                "{window}"
            );
        }
        Ok(())
    }

    /// Answers a token: the `n`th is `token-n`.
    fn tokens() -> impl Fn(&wiremock::Request) -> ResponseTemplate {
        let given = std::sync::atomic::AtomicUsize::new(0);
        move |_: &wiremock::Request| {
            let n = given.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            ResponseTemplate::new(200).set_body_json(json!({
                "result_code": "0000", "access_token": format!("token-{n}"),
                "expires_in": epoch_ms() + 86_400_000, "ticket": "a-ticket", "iterators": 66,
            }))
        }
    }

    #[tokio::test]
    async fn a_token_nice_no_longer_takes_is_renewed_once() -> anyhow::Result<()> {
        let server = MockServer::start().await;
        Mock::given(path("/ido/intc/v1.0/auth/token"))
            .respond_with(tokens())
            .expect(2)
            .mount(&server)
            .await;
        Mock::given(path("/ido/intc/v1.0/auth/url"))
            .and(header("authorization", "Bearer token-1"))
            .respond_with(
                ResponseTemplate::new(400).set_body_json(json!({ "result_code": "1003" })),
            )
            .mount(&server)
            .await;
        Mock::given(path("/ido/intc/v1.0/auth/url"))
            .and(header("authorization", "Bearer token-2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "result_code": "0000", "auth_url": "https://window.test/S1", "transaction_id": "a-transaction",
            })))
            .expect(2)
            .mount(&server)
            .await;
        let nice = Nice::new(&server.uri(), client(), vec!["https://app.test".to_owned()])?;
        for _ in 0..2 {
            nice.start("sub-1", "https://app.test/").await?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn everyone_hears_of_a_stalled_agency_in_one_wait() -> anyhow::Result<()> {
        let server = MockServer::start().await;
        Mock::given(path("/ido/intc/v1.0/auth/token"))
            .respond_with(ResponseTemplate::new(200).set_delay(ANSWER_WITHIN * 4))
            .mount(&server)
            .await;
        let nice = Nice::new(&server.uri(), client(), vec!["https://app.test".to_owned()])?;
        let asked = std::time::Instant::now();
        let start = || nice.start("sub-1", "https://app.test/");
        let all = tokio::join!(start(), start(), start());
        for one in [all.0, all.1, all.2] {
            assert!(matches!(one, Err(IdentityError::Unavailable(_))));
        }
        assert!(asked.elapsed() < ANSWER_WITHIN * 2);
        Ok(())
    }

    #[tokio::test]
    async fn a_window_returns_only_to_our_apps() -> anyhow::Result<()> {
        let server = MockServer::start().await;
        let nice = Nice::new(&server.uri(), client(), vec!["https://app.test".to_owned()])?;
        for elsewhere in [
            "https://evil.test/return",
            "https://app.test.evil.test/",
            "not a url",
        ] {
            assert!(matches!(
                nice.start("sub-1", elsewhere).await,
                Err(IdentityError::Refused)
            ));
        }
        Ok(())
    }

    #[tokio::test]
    async fn an_old_handle_is_refused() -> anyhow::Result<()> {
        let server = MockServer::start().await;
        let nice = Nice::new(&server.uri(), client(), vec!["https://app.test".to_owned()])?;
        let handle = nice.seal(&Handle {
            subject: "sub-1".to_owned(),
            request_no: request_no(),
            transaction_id: "a-transaction".to_owned(),
            started_at: epoch_ms() / 1000 - FINISH_WITHIN_S - 1,
        })?;
        let token = format!("{handle}.w-1");
        assert!(matches!(
            nice.verify("sub-1", &token).await,
            Err(IdentityError::Refused)
        ));
        Ok(())
    }
}
