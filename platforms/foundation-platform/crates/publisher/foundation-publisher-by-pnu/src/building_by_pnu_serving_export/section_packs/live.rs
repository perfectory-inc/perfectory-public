//! A live hostname held to the packs its lane serves: what `verify-<lane>-served-against-gold` asks
//! after it has held those packs to Gold.

use std::io::Read as _;
use std::time::Duration;

use anyhow::{ensure, Context};
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};

use super::inspect;
use crate::by_pnu_gateway_contract::section_pack_policy;
use crate::by_pnu_serving_store::ByPnuServingStore;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// What the hostname answered for the keys asked.
#[derive(Debug, Default)]
pub struct Live {
    /// Keys answered with a document.
    pub answered: usize,
    /// Keys whose document is not the one the packs hold.
    pub drifted: Vec<String>,
    /// `<key>: <class>` of every other answer, but a 404 for a key the packs hold no document for.
    pub failures: Vec<String>,
}

/// Asks `base_url` for every key and holds each answer to the served packs.
///
/// # Errors
/// Returns an error when the manifest or a pack cannot be read.
pub async fn hold(
    store: &ByPnuServingStore,
    base_url: &str,
    keys: &[String],
) -> anyhow::Result<Live> {
    let prefix = &store.lane().policy()?.request_path.prefix;
    let client = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()?;
    let mut live = Live::default();
    for key in keys {
        let url = format!(
            "{}{prefix}{}",
            base_url.trim_end_matches('/'),
            crate::r2_layout::by_pnu_packs::request_path_of(key)
        );
        let answer = read(&client, &url).await;
        let served = inspect::inspect(store, key, None).await?;
        match answer {
            Ok(body) => {
                live.answered += 1;
                ensure!(
                    served["answer"] == "document",
                    "the packs do not serve {key} as a document: {}",
                    served["answer"]
                );
                if normalized_digest(&body)?
                    != normalized_digest(&serde_json::to_vec(&served["document"])?)?
                {
                    live.drifted.push(key.clone());
                }
            }
            // A lane whose keys come and go answers 404 for one its packs no longer hold.
            Err(class) if class == "http-404" && served["answer"] != "document" => {}
            Err(class) => live.failures.push(format!("{key}: {class}")),
        }
    }
    Ok(live)
}

/// The decoded body of a 200 to a client that takes gzip, as browsers do, or the failure's class.
async fn read(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let request_class = |error: &reqwest::Error| {
        if error.is_timeout() {
            "timeout".to_owned()
        } else {
            "request".to_owned()
        }
    };
    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT_ENCODING, "gzip")
        .send()
        .await
        .map_err(|error| request_class(&error))?;
    let status = response.status();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    if status != reqwest::StatusCode::OK {
        // A 503 names which read failed (contract `read_path.outage_header`).
        let outage = section_pack_policy()
            .ok()
            .and_then(|policy| header(&policy.read_path.outage_header))
            .map_or_else(String::new, |outage| format!(":{outage}"));
        return Err(format!("http-{}{outage}", status.as_u16()));
    }
    let gzip = header("content-encoding").is_some_and(|encoding| encoding == "gzip");
    let body = response
        .bytes()
        .await
        .map_err(|error| request_class(&error))?;
    if !gzip {
        return Ok(body.to_vec());
    }
    let mut decoded = Vec::new();
    flate2::read::MultiGzDecoder::new(body.as_ref())
        .read_to_end(&mut decoded)
        .map_err(|_| "gzip-decode".to_owned())?;
    Ok(decoded)
}

/// SHA-256 of a document's content: `source` removed, keys sorted, every number as an `f64`.
fn normalized_digest(bytes: &[u8]) -> anyhow::Result<[u8; 32]> {
    let mut document: JsonValue =
        serde_json::from_slice(bytes).context("the answer is not JSON")?;
    document
        .as_object_mut()
        .context("the answer is not a JSON object")?
        .remove("source");
    let mut out = String::new();
    write_normalized(&document, &mut out)?;
    Ok(Sha256::digest(out.as_bytes()).into())
}

fn write_normalized(value: &JsonValue, out: &mut String) -> anyhow::Result<()> {
    match value {
        JsonValue::Object(map) => {
            let mut keys = map.keys().collect::<Vec<_>>();
            keys.sort_unstable();
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key)?);
                out.push(':');
                write_normalized(&map[key], out)?;
            }
            out.push('}');
        }
        JsonValue::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_normalized(item, out)?;
            }
            out.push(']');
        }
        JsonValue::Number(number) => {
            let value = number.as_f64().context("a number does not fit an f64")?;
            out.push_str(&format!("{value:?}"));
        }
        scalar => out.push_str(&serde_json::to_string(scalar)?),
    }
    Ok(())
}
