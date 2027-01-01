//! A contact's personal columns are sealed with their member's own data key; an e-mail and a phone are found by their
//! HMAC.
//!
//! The store holds ciphertext, and each member's data key, wrapped by the contact KMS key, is kept outside every
//! database backup (`MemberKeys`). Erasing a member deletes their key, after which nothing sealed with it, in the store
//! or in any backup, opens again (envelope encryption: KMS `GenerateDataKey`, AES-256-GCM here). A service that opened
//! the key a moment before holds it in memory a little longer ([`KEPT_OPEN`]).

use std::{collections::BTreeSet, future::Future, sync::Arc, time::Duration};

use anyhow::{bail, Context};
use async_trait::async_trait;
use aws_lc_rs::aead::{Aad, Nonce, RandomizedNonceKey, AES_256_GCM, NONCE_LEN};
use aws_sdk_kms::{
    primitives::Blob,
    types::{DataKeySpec, MacAlgorithmSpec},
    Client,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use foundation_shared_kernel::MemberId;
use moka::future::Cache;
use service_shell::{once::Seal, request::met};
use uuid::Uuid;

/// Seals and opens a contact's column values, and makes what an e-mail or a phone is found by.
#[async_trait]
pub trait Vault: Send + Sync {
    /// `value` of `column` of the contact, or whatever else of `member_id`'s has the id `id`, sealed with that member's
    /// key to that column of it.
    async fn seal(
        &self,
        member_id: MemberId,
        column: &str,
        id: Uuid,
        value: &str,
    ) -> anyhow::Result<Vec<u8>>;
    /// The value `seal` sealed to `column` of `id` of `member_id`; an error once the member's key is gone. The
    /// request being answered shows something of theirs, and it is known by this whom staff saw.
    async fn open(
        &self,
        member_id: MemberId,
        column: &str,
        id: Uuid,
        sealed: &[u8],
    ) -> anyhow::Result<String> {
        met(member_id);
        self.unseal(member_id, column, id, sealed).await
    }
    /// The values sealed to `column` of `member_id`, each beside the id it was sealed to: all of them in their order, or an
    /// error when one does not open. As [`open`](Self::open) otherwise.
    async fn open_all(
        &self,
        member_id: MemberId,
        column: &str,
        sealed: &[(Uuid, Vec<u8>)],
    ) -> anyhow::Result<Vec<String>> {
        met(member_id);
        self.unseal_all(member_id, column, sealed).await
    }
    /// What [`open`](Self::open) asks of the vault that holds the keys.
    async fn unseal(
        &self,
        member_id: MemberId,
        column: &str,
        id: Uuid,
        sealed: &[u8],
    ) -> anyhow::Result<String>;
    /// What [`open_all`](Self::open_all) asks of it.
    async fn unseal_all(
        &self,
        member_id: MemberId,
        column: &str,
        sealed: &[(Uuid, Vec<u8>)],
    ) -> anyhow::Result<Vec<String>> {
        let mut opened = Vec::with_capacity(sealed.len());
        for (id, sealed) in sealed {
            opened.push(self.unseal(member_id, column, *id, sealed).await?);
        }
        Ok(opened)
    }
    /// What `contact`, an e-mail or a phone, is found by: the keyed hash of [`found_by`].
    async fn lookup(&self, contact: &str) -> anyhow::Result<Vec<u8>>;
    /// What an identity verification's CI is kept as: its HMAC, 32 bytes, never the CI.
    async fn identity(&self, ci: &str) -> anyhow::Result<Vec<u8>>;
    /// The word that this service said `said`: its HMAC, letter for letter.
    async fn proof(&self, said: &str) -> anyhow::Result<Vec<u8>>;
    /// Whether it would seal a new member's values and make a CI's HMAC now: an error when it would not.
    async fn ready(&self) -> anyhow::Result<()> {
        self.proof("ready").await.map(drop)
    }
}

/// How `contact` is compared: an e-mail (it holds an `@`) in lower case, a phone by its digits. Empty when it is neither.
#[must_use]
pub fn found_by(contact: &str) -> String {
    if contact.contains('@') {
        contact.trim().to_lowercase()
    } else {
        contact.chars().filter(char::is_ascii_digit).collect()
    }
}

/// Where each member's data key is kept, wrapped, outside every database backup: one object a member, named by the
/// member id alone.
#[async_trait]
pub trait MemberKeys: Send + Sync {
    /// `member_id`'s wrapped key, if they have one.
    async fn get(&self, member_id: MemberId) -> anyhow::Result<Option<Vec<u8>>>;
    /// Keeps `wrapped` as `member_id`'s key unless they have one: false when one was there first.
    async fn create(&self, member_id: MemberId, wrapped: &[u8]) -> anyhow::Result<bool>;
    /// Deletes `member_id`'s key; one already gone is a success.
    async fn shred(&self, member_id: MemberId) -> anyhow::Result<()>;
}

/// Makes a member's data key and opens a wrapped one, each bound to the member.
#[async_trait]
pub trait KeyWrap: Send + Sync {
    /// A new 32-byte data key for `member_id`: (the key, the key wrapped).
    async fn generate(&self, member_id: MemberId) -> anyhow::Result<(Vec<u8>, Vec<u8>)>;
    /// The data key `wrapped` holds for `member_id`.
    async fn unwrap(&self, member_id: MemberId, wrapped: &[u8]) -> anyhow::Result<Vec<u8>>;
}

/// The first byte of a sealed value: how it was sealed (AES-256-GCM, the nonce after it, the tag at the end).
const SEALED_V1: u8 = 1;
const TABLE: &str = "member.contact_version";

fn additional(member_id: MemberId, column: &str, id: Uuid) -> Vec<u8> {
    format!("{TABLE}\0{column}\0{id}\0{member_id}").into_bytes()
}

fn cipher(key: &[u8]) -> anyhow::Result<RandomizedNonceKey> {
    RandomizedNonceKey::new(&AES_256_GCM, key)
        .map_err(|_| anyhow::anyhow!("a member's data key is not 32 bytes"))
}

/// `member_id`'s key, made and kept the first time (two writers at once both end with the one kept first).
async fn key_to_seal(
    wrap: &dyn KeyWrap,
    keys: &dyn MemberKeys,
    member_id: MemberId,
) -> anyhow::Result<RandomizedNonceKey> {
    if let Some(wrapped) = keys.get(member_id).await? {
        return cipher(&wrap.unwrap(member_id, &wrapped).await?);
    }
    let (key, wrapped) = wrap.generate(member_id).await?;
    if keys.create(member_id, &wrapped).await? {
        return cipher(&key);
    }
    let kept = keys
        .get(member_id)
        .await?
        .context("a member's key was kept and is gone")?;
    cipher(&wrap.unwrap(member_id, &kept).await?)
}

/// `value` sealed with `member_id`'s key to `column` of `id`: `SEALED_V1`, the nonce, the ciphertext and tag.
///
/// # Errors
/// The key cannot be made, kept or opened.
pub async fn seal_with(
    wrap: &dyn KeyWrap,
    keys: &dyn MemberKeys,
    member_id: MemberId,
    column: &str,
    id: Uuid,
    value: &str,
) -> anyhow::Result<Vec<u8>> {
    let key = key_to_seal(wrap, keys, member_id).await?;
    sealed(&key, member_id, column, id, value)
}

/// `value` sealed with `key`, `member_id`'s, as [`seal_with`] says.
fn sealed(
    key: &RandomizedNonceKey,
    member_id: MemberId,
    column: &str,
    id: Uuid,
    value: &str,
) -> anyhow::Result<Vec<u8>> {
    let mut body = value.as_bytes().to_vec();
    let nonce = key
        .seal_in_place_append_tag(Aad::from(additional(member_id, column, id)), &mut body)
        .map_err(|_| anyhow::anyhow!("a contact's {column} did not seal"))?;
    let mut sealed = Vec::with_capacity(1 + NONCE_LEN + body.len());
    sealed.push(SEALED_V1);
    sealed.extend_from_slice(nonce.as_ref());
    sealed.extend_from_slice(&body);
    Ok(sealed)
}

/// The column an answer is sealed to.
const ANSWER: &str = "answer";

/// Seals the answers that show members' values, one key over the other: it opens while every one of them is here.
pub struct SealedAnswers(pub Arc<dyn Vault>);

#[async_trait]
impl Seal for SealedAnswers {
    async fn seal(
        &self,
        members: &BTreeSet<MemberId>,
        id: Uuid,
        mut answer: String,
    ) -> anyhow::Result<Vec<u8>> {
        for member in members {
            let sealed = self.0.seal(*member, ANSWER, id, &answer).await?;
            answer = STANDARD.encode(sealed);
        }
        Ok(answer.into_bytes())
    }

    async fn open(
        &self,
        members: &BTreeSet<MemberId>,
        id: Uuid,
        sealed: Vec<u8>,
    ) -> anyhow::Result<String> {
        let mut answer = String::from_utf8(sealed)?;
        for member in members.iter().rev() {
            let sealed = STANDARD.decode(answer)?;
            answer = self.0.open(*member, ANSWER, id, &sealed).await?;
        }
        Ok(answer)
    }
}

/// `member_id`'s key to open with; never makes one, and an error when it is gone (erased).
async fn key_to_open(
    wrap: &dyn KeyWrap,
    keys: &dyn MemberKeys,
    member_id: MemberId,
) -> anyhow::Result<RandomizedNonceKey> {
    let Some(wrapped) = keys.get(member_id).await? else {
        bail!("member {member_id} has no key: what was sealed with it opens no more");
    };
    cipher(&wrap.unwrap(member_id, &wrapped).await?)
}

/// The value [`seal_with`] sealed; never makes a key.
///
/// # Errors
/// `member_id` has no key (erased), or `sealed` is not a value sealed with it to `column` of `id`.
pub async fn open_with(
    wrap: &dyn KeyWrap,
    keys: &dyn MemberKeys,
    member_id: MemberId,
    column: &str,
    id: Uuid,
    sealed: &[u8],
) -> anyhow::Result<String> {
    let key = key_to_open(wrap, keys, member_id).await?;
    opened(&key, member_id, column, id, sealed)
}

/// The values [`seal_with`] sealed to `column` of `member_id`, each beside its id, their key asked once.
///
/// # Errors
/// As [`open_with`], of any of them.
pub async fn open_all_with(
    wrap: &dyn KeyWrap,
    keys: &dyn MemberKeys,
    member_id: MemberId,
    column: &str,
    sealed: &[(Uuid, Vec<u8>)],
) -> anyhow::Result<Vec<String>> {
    let key = key_to_open(wrap, keys, member_id).await?;
    all_opened(&key, member_id, column, sealed)
}

/// The values sealed with `key`, `member_id`'s, to `column`, each beside its id.
fn all_opened(
    key: &RandomizedNonceKey,
    member_id: MemberId,
    column: &str,
    sealed: &[(Uuid, Vec<u8>)],
) -> anyhow::Result<Vec<String>> {
    sealed
        .iter()
        .map(|(id, sealed)| opened(key, member_id, column, *id, sealed))
        .collect()
}

/// The value sealed with `key`, `member_id`'s, to `column` of `id`.
fn opened(
    key: &RandomizedNonceKey,
    member_id: MemberId,
    column: &str,
    id: Uuid,
    sealed: &[u8],
) -> anyhow::Result<String> {
    let Some((&SEALED_V1, rest)) = sealed.split_first() else {
        bail!("a contact's {column} is not a sealed value");
    };
    if rest.len() < NONCE_LEN {
        bail!("a contact's {column} is not a sealed value");
    }
    let (nonce, body) = rest.split_at(NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(nonce)
        .map_err(|_| anyhow::anyhow!("a sealed value's nonce"))?;
    let mut body = body.to_vec();
    let opened = key
        .open_in_place(
            nonce,
            Aad::from(additional(member_id, column, id)),
            &mut body,
        )
        .map_err(|_| anyhow::anyhow!("a contact's {column} does not open with its member's key"))?;
    String::from_utf8(opened.to_vec()).context("a sealed value is not text")
}

/// The keys in S3: `<prefix><member_id>`, created only if absent.
pub struct S3MemberKeys {
    client: aws_sdk_s3::Client,
    bucket: String,
    prefix: String,
}

impl S3MemberKeys {
    /// The keys at `url` (`s3://<bucket>/<prefix>/`), with the task's credentials.
    ///
    /// # Errors
    /// `url` is not an S3 prefix.
    pub async fn new(url: &str) -> anyhow::Result<Self> {
        let (client, bucket, prefix) = crate::erasure::s3_at(url, "the members' keys").await?;
        Ok(Self {
            client,
            bucket,
            prefix,
        })
    }

    fn object(&self, member_id: MemberId) -> String {
        format!("{}{member_id}", self.prefix)
    }
}

#[async_trait]
impl MemberKeys for S3MemberKeys {
    async fn get(&self, member_id: MemberId) -> anyhow::Result<Option<Vec<u8>>> {
        match self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(self.object(member_id))
            .send()
            .await
        {
            Ok(object) => Ok(Some(
                object
                    .body
                    .collect()
                    .await
                    .context("a member's key")?
                    .to_vec(),
            )),
            Err(error)
                if error.as_service_error().is_some_and(
                    aws_sdk_s3::operation::get_object::GetObjectError::is_no_such_key,
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(anyhow::Error::new(error).context("a member's key")),
        }
    }

    async fn create(&self, member_id: MemberId, wrapped: &[u8]) -> anyhow::Result<bool> {
        let sent = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(self.object(member_id))
            .body(wrapped.to_vec().into())
            .if_none_match("*")
            .send()
            .await;
        match sent {
            Ok(_) => Ok(true),
            // 412: another writer kept the member's key first; 409: it is keeping one now.
            Err(error)
                if matches!(
                    error.raw_response().map(|r| r.status().as_u16()),
                    Some(412 | 409)
                ) =>
            {
                Ok(false)
            }
            Err(error) => Err(anyhow::Error::new(error).context("keeping a member's key")),
        }
    }

    async fn shred(&self, member_id: MemberId) -> anyhow::Result<()> {
        self.client
            .delete_object()
            .bucket(&self.bucket)
            .key(self.object(member_id))
            .send()
            .await
            .context("deleting a member's key")?;
        Ok(())
    }
}

/// How long a member's key once opened is kept in memory, so that what is said one after another asks S3 and KMS once.
const KEPT_OPEN: Duration = Duration::from_secs(300);
const KEPT_AT_MOST: u64 = 10_000;

/// The members' keys opened lately. One that did not open is asked for again.
struct Opened(Cache<MemberId, Arc<RandomizedNonceKey>>);

impl Opened {
    /// None is kept past `kept`, however often it is used: a member who left is let go of.
    fn new(kept: Duration) -> Self {
        Self(
            Cache::builder()
                .max_capacity(KEPT_AT_MOST)
                .time_to_live(kept)
                .build(),
        )
    }

    /// `member_id`'s key: kept, or as `opening` has it. Many who ask at once wait for one asking.
    async fn key(
        &self,
        member_id: MemberId,
        opening: impl Future<Output = anyhow::Result<RandomizedNonceKey>> + Send,
    ) -> anyhow::Result<Arc<RandomizedNonceKey>> {
        self.0
            .try_get_with(member_id, async { opening.await.map(Arc::new) })
            .await
            .map_err(|error| anyhow::anyhow!("{error:#}"))
    }
}

/// The vault of two KMS keys and the members' keys.
///
/// The contact key wraps each member's data key (`GenerateDataKey`, `Decrypt`, the member id as the encryption
/// context), the lookup key makes a phone's HMAC (`GenerateMac`,
/// `HMAC_SHA_256`).
pub struct KmsVault {
    client: Client,
    contact_key: String,
    lookup_key: String,
    keys: S3MemberKeys,
    opened: Opened,
}

impl KmsVault {
    /// The vault of the keys `contact_key` and `lookup_key` (ids, ARNs or alias ARNs) and the members' keys at
    /// `member_keys`, with the task's credentials.
    ///
    /// # Errors
    /// `member_keys` is not an S3 prefix.
    pub async fn new(
        contact_key: String,
        lookup_key: String,
        member_keys: &str,
    ) -> anyhow::Result<Self> {
        let config = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
        Ok(Self {
            client: Client::new(&config),
            contact_key,
            lookup_key,
            keys: S3MemberKeys::new(member_keys).await?,
            opened: Opened::new(KEPT_OPEN),
        })
    }
}

/// What a member's wrapped data key is bound to: KMS opens it for this member alone.
const KEY_PURPOSE: &str = "member-data-key";

#[async_trait]
impl KeyWrap for KmsVault {
    async fn generate(&self, member_id: MemberId) -> anyhow::Result<(Vec<u8>, Vec<u8>)> {
        let made = self
            .client
            .generate_data_key()
            .key_id(&self.contact_key)
            .key_spec(DataKeySpec::Aes256)
            .encryption_context("purpose", KEY_PURPOSE)
            .encryption_context("member_id", member_id.to_string())
            .send()
            .await
            .context("KMS did not make a member's data key")?;
        Ok((
            made.plaintext()
                .context("KMS made no data key")?
                .as_ref()
                .to_vec(),
            made.ciphertext_blob()
                .context("KMS made no wrapped key")?
                .as_ref()
                .to_vec(),
        ))
    }

    async fn unwrap(&self, member_id: MemberId, wrapped: &[u8]) -> anyhow::Result<Vec<u8>> {
        let opened = self
            .client
            .decrypt()
            .key_id(&self.contact_key)
            .ciphertext_blob(Blob::new(wrapped))
            .encryption_context("purpose", KEY_PURPOSE)
            .encryption_context("member_id", member_id.to_string())
            .send()
            .await
            .context("KMS did not open a member's data key")?;
        Ok(opened
            .plaintext()
            .context("KMS opened to nothing")?
            .as_ref()
            .to_vec())
    }
}

impl KmsVault {
    /// The HMAC of `message` under the lookup key.
    async fn mac(&self, message: String) -> anyhow::Result<Vec<u8>> {
        let mac = self
            .client
            .generate_mac()
            .key_id(&self.lookup_key)
            .mac_algorithm(MacAlgorithmSpec::HmacSha256)
            .message(Blob::new(message.into_bytes()))
            .send()
            .await
            .context("KMS did not make an HMAC")?;
        Ok(mac.mac().context("KMS made no MAC")?.as_ref().to_vec())
    }
}

#[async_trait]
impl Vault for KmsVault {
    async fn seal(
        &self,
        member_id: MemberId,
        column: &str,
        id: Uuid,
        value: &str,
    ) -> anyhow::Result<Vec<u8>> {
        let asked = key_to_seal(self, &self.keys, member_id);
        let key = self.opened.key(member_id, asked).await?;
        self::sealed(&key, member_id, column, id, value)
    }

    async fn unseal(
        &self,
        member_id: MemberId,
        column: &str,
        id: Uuid,
        sealed: &[u8],
    ) -> anyhow::Result<String> {
        let asked = key_to_open(self, &self.keys, member_id);
        let key = self.opened.key(member_id, asked).await?;
        opened(&key, member_id, column, id, sealed)
    }

    async fn unseal_all(
        &self,
        member_id: MemberId,
        column: &str,
        sealed: &[(Uuid, Vec<u8>)],
    ) -> anyhow::Result<Vec<String>> {
        let asked = key_to_open(self, &self.keys, member_id);
        let key = self.opened.key(member_id, asked).await?;
        all_opened(&key, member_id, column, sealed)
    }

    // One key and three kinds of message, none another's: a contact is digits alone or an e-mail, which holds no `:`.
    async fn lookup(&self, contact: &str) -> anyhow::Result<Vec<u8>> {
        self.mac(found_by(contact)).await
    }

    async fn identity(&self, ci: &str) -> anyhow::Result<Vec<u8>> {
        self.mac(format!("ci:{ci}")).await
    }

    async fn proof(&self, said: &str) -> anyhow::Result<Vec<u8>> {
        self.mac(format!("proof:{said}")).await
    }

    // Both keys and the place of the members' own, each as the first value of a new member asks it.
    async fn ready(&self) -> anyhow::Result<()> {
        let nobody = MemberId::new(Uuid::nil());
        tokio::try_join!(
            self.proof("ready"),
            self.generate(nobody),
            self.keys.get(nobody)
        )
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{btree_map::Entry, BTreeMap},
        sync::Mutex,
        time::Duration,
    };

    use async_trait::async_trait;
    use foundation_shared_kernel::MemberId;
    use uuid::Uuid;

    use super::{
        key_to_open, key_to_seal, open_all_with, open_with, seal_with, KeyWrap, MemberKeys, Opened,
        KEPT_OPEN,
    };

    /// Wraps a key as the member id and the key, and opens it only for that member.
    struct Wrap;

    #[async_trait]
    impl KeyWrap for Wrap {
        async fn generate(&self, member_id: MemberId) -> anyhow::Result<(Vec<u8>, Vec<u8>)> {
            let key = Uuid::now_v7().as_bytes().repeat(2);
            // KMS is away: another may be making one meanwhile.
            tokio::task::yield_now().await;
            Ok((
                key.clone(),
                [member_id.as_uuid().as_bytes().as_slice(), &key].concat(),
            ))
        }

        async fn unwrap(&self, member_id: MemberId, wrapped: &[u8]) -> anyhow::Result<Vec<u8>> {
            let (owner, key) = wrapped.split_at(16);
            anyhow::ensure!(
                owner == member_id.as_uuid().as_bytes(),
                "another member's key"
            );
            Ok(key.to_vec())
        }
    }

    #[derive(Default)]
    struct Keys(Mutex<BTreeMap<MemberId, Vec<u8>>>);

    #[async_trait]
    impl MemberKeys for Keys {
        async fn get(&self, member_id: MemberId) -> anyhow::Result<Option<Vec<u8>>> {
            Ok(self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&member_id)
                .cloned())
        }

        async fn create(&self, member_id: MemberId, wrapped: &[u8]) -> anyhow::Result<bool> {
            let mut keys = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match keys.entry(member_id) {
                Entry::Vacant(entry) => {
                    entry.insert(wrapped.to_vec());
                    Ok(true)
                }
                Entry::Occupied(_) => Ok(false),
            }
        }

        async fn shred(&self, member_id: MemberId) -> anyhow::Result<()> {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&member_id);
            Ok(())
        }
    }

    #[test]
    fn a_phone_is_compared_by_its_digits_and_an_email_in_lower_case() {
        for (contact, by) in [
            ("010-0000-0000", "01000000000"),
            (" 010 0000 0000 ", "01000000000"),
            (" Member.1@Example.com ", "member.1@example.com"),
            ("전화 없음", ""),
        ] {
            assert_eq!(super::found_by(contact), by);
        }
    }

    #[tokio::test]
    async fn a_key_once_opened_is_kept_a_while_and_one_that_did_not_open_is_not(
    ) -> anyhow::Result<()> {
        let (keys, member) = (Keys::default(), MemberId::now_v7());
        let while_kept = Duration::from_millis(200);
        let opened = Opened::new(while_kept);
        let asked = || opened.key(member, key_to_open(&Wrap, &keys, member));
        assert!(asked().await.is_err());
        seal_with(&Wrap, &keys, member, "name", member.as_uuid(), "홍길동").await?;
        asked().await?;
        keys.shred(member).await?;
        assert!(asked().await.is_ok());
        tokio::time::sleep(while_kept * 2).await;
        assert!(asked().await.is_err(), "it is asked for again");
        Ok(())
    }

    #[tokio::test]
    async fn two_who_seal_first_at_once_seal_with_the_one_key_that_is_kept() -> anyhow::Result<()> {
        let (keys, member) = (Keys::default(), MemberId::now_v7());
        // Two services, each keeping its own.
        let (here, there) = (Opened::new(KEPT_OPEN), Opened::new(KEPT_OPEN));
        let sealing = async |opened: &Opened, said: &str| {
            let key = opened
                .key(member, key_to_seal(&Wrap, &keys, member))
                .await?;
            super::sealed(&key, member, "name", member.as_uuid(), said)
        };
        let (one, two) = tokio::try_join!(sealing(&here, "하나"), sealing(&there, "둘"))?;
        for (value, said) in [(one, "하나"), (two, "둘")] {
            assert_eq!(
                open_with(&Wrap, &keys, member, "name", member.as_uuid(), &value).await?,
                said
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_value_opens_with_its_members_key_and_only_to_its_column_and_contact(
    ) -> anyhow::Result<()> {
        let keys = Keys::default();
        let (member, other, contact) = (MemberId::now_v7(), MemberId::now_v7(), Uuid::now_v7());
        let name = seal_with(&Wrap, &keys, member, "name", contact, "홍길동").await?;
        let email = seal_with(&Wrap, &keys, member, "email", contact, "a@example.com").await?;
        assert_eq!(
            keys.0.lock().map(|k| k.len()).unwrap_or_default(),
            1,
            "one key a member"
        );
        assert_eq!(
            open_with(&Wrap, &keys, member, "name", contact, &name).await?,
            "홍길동"
        );
        assert_eq!(
            open_with(&Wrap, &keys, member, "email", contact, &email).await?,
            "a@example.com"
        );
        assert!(open_with(&Wrap, &keys, member, "email", contact, &name)
            .await
            .is_err());
        assert!(
            open_with(&Wrap, &keys, member, "name", Uuid::now_v7(), &name)
                .await
                .is_err()
        );
        seal_with(&Wrap, &keys, other, "name", contact, "x").await?;
        assert!(
            open_with(&Wrap, &keys, other, "name", contact, &name)
                .await
                .is_err(),
            "another member's key"
        );
        Ok(())
    }

    #[tokio::test]
    async fn many_values_of_a_member_open_in_their_order_or_none_does() -> anyhow::Result<()> {
        let keys = Keys::default();
        let (member, first, second) = (MemberId::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let mut sealed = Vec::new();
        for (id, said) in [(second, "둘"), (first, "하나")] {
            sealed.push((id, seal_with(&Wrap, &keys, member, "said", id, said).await?));
        }
        let opened = open_all_with(&Wrap, &keys, member, "said", &sealed).await?;
        assert_eq!(opened, ["둘", "하나"]);
        let one_is_anothers = [sealed[0].clone(), (second, sealed[1].1.clone())];
        assert!(
            open_all_with(&Wrap, &keys, member, "said", &one_is_anothers)
                .await
                .is_err()
        );
        keys.shred(member).await?;
        assert!(open_all_with(&Wrap, &keys, member, "said", &sealed)
            .await
            .is_err());
        Ok(())
    }

    /// A restore brings back the database (and with it the sealed values) and replays the erasure ledger; the keys
    /// are left as they are now, never restored, so a member erased before the restore stays unreadable in it.
    #[tokio::test]
    async fn an_erased_members_values_open_no_more_from_a_restored_database() -> anyhow::Result<()>
    {
        let keys = Keys::default();
        let (member, staying, contact) = (MemberId::now_v7(), MemberId::now_v7(), Uuid::now_v7());
        let backup = seal_with(&Wrap, &keys, member, "phone", contact, "010-0000-0000").await?;
        let kept = seal_with(&Wrap, &keys, staying, "phone", contact, "010-0000-0000").await?;
        keys.shred(member).await?;
        assert!(open_with(&Wrap, &keys, member, "phone", contact, &backup)
            .await
            .is_err());
        assert!(keys.get(member).await?.is_none(), "opening makes no key");
        assert_eq!(
            open_with(&Wrap, &keys, staying, "phone", contact, &kept).await?,
            "010-0000-0000"
        );
        Ok(())
    }
}
