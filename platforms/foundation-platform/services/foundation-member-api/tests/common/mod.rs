//! What the suites that seal a contact share.

use async_trait::async_trait;
use foundation_member_api::{
    vault::{phone_digits, Columns, Vault},
    SEALED_COLUMNS,
};
use uuid::Uuid;

/// A vault without KMS: a value sealed to its member, column and contact (its bytes flipped, so the store never holds
/// the plaintext), which opens only for those.
pub struct TestVault;

/// What [`TestVault`] seals `value` of `column` to.
pub fn sealed(member_id: Uuid, column: &str, contact_id: Uuid, value: &str) -> Vec<u8> {
    let mut sealed = format!("{column}:{contact_id}:{member_id}:").into_bytes();
    sealed.extend(value.bytes().map(|byte| !byte));
    sealed
}

#[async_trait]
impl Vault for TestVault {
    async fn seal(
        &self,
        member_id: Uuid,
        contact_id: Uuid,
        values: Columns<&str>,
    ) -> anyhow::Result<Columns<Vec<u8>>> {
        let mut all = Columns::default();
        for ((column, value), out) in SEALED_COLUMNS.into_iter().zip(values).zip(&mut all) {
            *out = value.map(|value| sealed(member_id, column, contact_id, value));
        }
        Ok(all)
    }

    async fn open(
        &self,
        member_id: Uuid,
        contact_id: Uuid,
        sealed: Columns<&[u8]>,
    ) -> anyhow::Result<Columns<String>> {
        let mut all = Columns::default();
        for ((column, sealed), out) in SEALED_COLUMNS.into_iter().zip(sealed).zip(&mut all) {
            let Some(sealed) = sealed else { continue };
            let value = sealed
                .strip_prefix(format!("{column}:{contact_id}:{member_id}:").as_bytes())
                .ok_or_else(|| anyhow::anyhow!("sealed to another member, column or contact"))?;
            *out = Some(String::from_utf8(value.iter().map(|byte| !byte).collect())?);
        }
        Ok(all)
    }

    async fn lookup(&self, phone: &str) -> anyhow::Result<Vec<u8>> {
        Ok(format!("lookup:{}", phone_digits(phone)).into_bytes())
    }
    async fn identity(&self, ci: &str) -> anyhow::Result<Vec<u8>> {
        let mut hmac = [0_u8; 32];
        for (at, byte) in ci.bytes().enumerate() {
            hmac[at % 32] ^= byte;
        }
        Ok(hmac.to_vec())
    }
}
