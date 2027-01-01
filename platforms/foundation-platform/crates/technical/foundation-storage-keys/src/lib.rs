//! The R2 keys a service holds for what it may write, and no longer than an hour: the credential vendor lends them to its
//! task's role through an alias of its own, which the vendor knows the prefixes of (infra/aws collect.tf `vendor_lanes`).

use anyhow::{anyhow, bail, Context as _};
use aws_credential_types::{
    provider::{error::CredentialsError, future, ProvideCredentials},
    Credentials,
};
use serde_json::{json, Value};

/// The R2 credential vendor (infra/aws collect.tf `r2_vend`), asked through a service's own alias.
#[derive(Debug)]
pub struct Vendor {
    client: aws_sdk_lambda::Client,
    function: String,
    alias: String,
    service: &'static str,
}

/// A bucket, and the keys `service` may use in it.
#[derive(Debug)]
pub struct Lent {
    /// The bucket.
    pub bucket: String,
    /// Where its store answers.
    pub endpoint: String,
    /// The keys, asked for again before they expire.
    pub keys: Vendor,
}

/// What the vendor `function` lends `service` through its alias `alias`, whose first answer names the bucket.
///
/// # Errors
/// The vendor does not answer, or its answer names no account or bucket.
pub async fn lent(function: &str, alias: &str, service: &'static str) -> anyhow::Result<Lent> {
    let aws = aws_config::defaults(aws_config::BehaviorVersion::latest())
        .load()
        .await;
    let keys = Vendor {
        client: aws_sdk_lambda::Client::new(&aws),
        function: format!("{function}:{alias}"),
        alias: alias.to_owned(),
        service,
    };
    let answer = keys.answer().await?;
    let (Some(account), Some(bucket)) = (answer["account_id"].as_str(), answer["bucket"].as_str())
    else {
        bail!("the vendor's answer names no account or bucket");
    };
    Ok(Lent {
        bucket: bucket.to_owned(),
        endpoint: format!("https://{account}.r2.cloudflarestorage.com"),
        keys,
    })
}

impl Vendor {
    async fn answer(&self) -> anyhow::Result<Value> {
        let call = json!({ "call": "credentials", "lane": self.alias, "run_id": self.service });
        let response = self
            .client
            .invoke()
            .function_name(&self.function)
            .payload(aws_sdk_lambda::primitives::Blob::new(call.to_string()))
            .send()
            .await
            .map_err(|error| {
                anyhow!(
                    "the vendor {}: {}",
                    self.function,
                    aws_sdk_lambda::error::DisplayErrorContext(error)
                )
            })?;
        let answer: Value = serde_json::from_slice(
            response
                .payload()
                .map_or(&b"{}"[..], |payload| payload.as_ref()),
        )
        .context("the vendor's answer is not JSON")?;
        if let Some(failure) = response.function_error() {
            bail!("the vendor failed ({failure})");
        }
        if let Some(reason) = answer.get("refused").or_else(|| answer.get("inert")) {
            bail!("the vendor did not mint: {reason}");
        }
        Ok(answer)
    }
}

/// The writer keys of a vendor answer, expiring when it says.
fn writer(answer: &Value) -> anyhow::Result<Credentials> {
    let writer = &answer["writer"];
    let field = |name: &str| {
        writer[name]
            .as_str()
            .with_context(|| format!("the vendor's writer has no {name}"))
    };
    let expires = chrono::DateTime::parse_from_rfc3339(field("expiration")?)
        .context("the vendor's expiration")?;
    Ok(Credentials::new(
        field("access_key_id")?,
        field("secret_access_key")?,
        Some(field("session_token")?.to_owned()),
        Some(std::time::SystemTime::from(expires)),
        "storage-key-vendor",
    ))
}

impl ProvideCredentials for Vendor {
    fn provide_credentials<'a>(&'a self) -> future::ProvideCredentials<'a>
    where
        Self: 'a,
    {
        future::ProvideCredentials::new(async move {
            let answer = self
                .answer()
                .await
                .map_err(|error| CredentialsError::provider_error(format!("{error:#}")))?;
            writer(&answer).map_err(|error| CredentialsError::provider_error(format!("{error:#}")))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vendor_answer_gives_its_writer_keys_until_they_expire() -> anyhow::Result<()> {
        let answer = json!({ "writer": { "access_key_id": "a", "secret_access_key": "s", "session_token": "t", "expiration": "2099-01-01T00:00:00Z" } });
        let keys = writer(&answer)?;
        assert_eq!(
            (keys.access_key_id(), keys.session_token()),
            ("a", Some("t"))
        );
        assert!(keys.expiry().is_some());
        assert!(writer(&json!({ "writer": null })).is_err());
        Ok(())
    }
}
