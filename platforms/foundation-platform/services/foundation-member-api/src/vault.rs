//! A contact's personal columns are sealed with a KMS key and a phone is found by its HMAC under
//! another: the store holds ciphertext only this service's role can open.

use anyhow::Context;
use async_trait::async_trait;
use aws_sdk_kms::{primitives::Blob, types::MacAlgorithmSpec, Client};
use uuid::Uuid;

/// Seals and opens a contact's column values, and makes the value a phone is found by.
#[async_trait]
pub trait Vault: Send + Sync {
    /// `value` of `column` of the contact `contact_id`, sealed to that column of that contact.
    async fn seal(&self, column: &str, contact_id: Uuid, value: &str) -> anyhow::Result<Vec<u8>>;
    /// The value `seal` sealed to `column` of `contact_id`.
    async fn open(&self, column: &str, contact_id: Uuid, sealed: &[u8]) -> anyhow::Result<String>;
    /// What `phone` is found by: the same for every way of writing the same digits.
    async fn lookup(&self, phone: &str) -> anyhow::Result<Vec<u8>>;
    /// What an identity verification's CI is kept as: its HMAC, 32 bytes, never the CI.
    async fn identity(&self, ci: &str) -> anyhow::Result<Vec<u8>>;
}

/// The digits of `phone`, how it is compared.
#[must_use]
pub fn phone_digits(phone: &str) -> String {
    phone.chars().filter(char::is_ascii_digit).collect()
}

/// The vault of two KMS keys: one seals (Encrypt and Decrypt, each value with its contact, column and table as
/// the encryption context), one makes a phone's HMAC (`GenerateMac`, `HMAC_SHA_256`).
#[derive(Debug, Clone)]
pub struct KmsVault {
    client: Client,
    contact_key: String,
    lookup_key: String,
}

impl KmsVault {
    /// The vault of the keys `contact_key` and `lookup_key` (ids, ARNs or alias ARNs), with the task's credentials.
    pub async fn new(contact_key: String, lookup_key: String) -> Self {
        let config = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
        Self {
            client: Client::new(&config),
            contact_key,
            lookup_key,
        }
    }
}

const TABLE: &str = "member.contact_version";

#[async_trait]
impl Vault for KmsVault {
    async fn seal(&self, column: &str, contact_id: Uuid, value: &str) -> anyhow::Result<Vec<u8>> {
        let sealed = self
            .client
            .encrypt()
            .key_id(&self.contact_key)
            .plaintext(Blob::new(value.as_bytes()))
            .encryption_context("table", TABLE)
            .encryption_context("column", column)
            .encryption_context("contact_id", contact_id.to_string())
            .send()
            .await
            .with_context(|| format!("KMS did not seal a contact's {column}"))?;
        Ok(sealed
            .ciphertext_blob()
            .context("KMS sealed with no ciphertext")?
            .as_ref()
            .to_vec())
    }

    async fn open(&self, column: &str, contact_id: Uuid, sealed: &[u8]) -> anyhow::Result<String> {
        let opened = self
            .client
            .decrypt()
            .key_id(&self.contact_key)
            .ciphertext_blob(Blob::new(sealed))
            .encryption_context("table", TABLE)
            .encryption_context("column", column)
            .encryption_context("contact_id", contact_id.to_string())
            .send()
            .await
            .with_context(|| format!("KMS did not open a contact's {column}"))?;
        let plaintext = opened.plaintext().context("KMS opened to nothing")?;
        String::from_utf8(plaintext.as_ref().to_vec()).context("a sealed value is not text")
    }

    async fn lookup(&self, phone: &str) -> anyhow::Result<Vec<u8>> {
        let mac = self
            .client
            .generate_mac()
            .key_id(&self.lookup_key)
            .mac_algorithm(MacAlgorithmSpec::HmacSha256)
            .message(Blob::new(phone_digits(phone).into_bytes()))
            .send()
            .await
            .context("KMS did not make a phone's lookup value")?;
        Ok(mac.mac().context("KMS made no MAC")?.as_ref().to_vec())
    }

    async fn identity(&self, ci: &str) -> anyhow::Result<Vec<u8>> {
        // Under the lookup key, apart from every phone: a phone's message is digits alone.
        let mac = self
            .client
            .generate_mac()
            .key_id(&self.lookup_key)
            .mac_algorithm(MacAlgorithmSpec::HmacSha256)
            .message(Blob::new(format!("ci:{ci}").into_bytes()))
            .send()
            .await
            .context("KMS did not make a CI's HMAC")?;
        Ok(mac.mac().context("KMS made no MAC")?.as_ref().to_vec())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_phone_is_compared_by_its_digits() {
        assert_eq!(super::phone_digits("010-0000-0000"), "01000000000");
        assert_eq!(super::phone_digits(" 010 0000 0000 "), "01000000000");
    }
}
