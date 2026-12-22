//! A contact's personal columns are sealed with their member's own data key; a phone is found by its HMAC.
//!
//! The store holds ciphertext, and each member's data key, wrapped by the contact KMS key, is kept outside every
//! database backup (`MemberKeys`). Erasing a member deletes their key, after which nothing sealed with it, in the store
//! or in any backup, opens again (envelope encryption: KMS `GenerateDataKey`, AES-256-GCM here).

use anyhow::{bail, Context};
use async_trait::async_trait;
use aws_lc_rs::aead::{Aad, Nonce, RandomizedNonceKey, AES_256_GCM, NONCE_LEN};
use aws_sdk_kms::{
    primitives::Blob,
    types::{DataKeySpec, MacAlgorithmSpec},
    Client,
};
use uuid::Uuid;

use crate::SEALED_COLUMNS;

/// A value for each of a contact's sealed columns, in [`SEALED_COLUMNS`]' order; `None` for one it has none of.
pub type Columns<T> = [Option<T>; SEALED_COLUMNS.len()];

/// Seals and opens a contact's column values, and makes the value a phone is found by.
#[async_trait]
pub trait Vault: Send + Sync {
    /// `values` of the contact `contact_id` of `member_id`, each sealed with that member's key, asked once, to its
    /// column of that contact.
    async fn seal(
        &self,
        member_id: Uuid,
        contact_id: Uuid,
        values: Columns<&str>,
    ) -> anyhow::Result<Columns<Vec<u8>>>;
    /// The values `seal` sealed to their columns of `contact_id` of `member_id`; an error once the member's key is gone.
    async fn open(
        &self,
        member_id: Uuid,
        contact_id: Uuid,
        sealed: Columns<&[u8]>,
    ) -> anyhow::Result<Columns<String>>;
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

/// Where each member's data key is kept, wrapped, outside every database backup: one object a member, named by the
/// member id alone.
#[async_trait]
pub trait MemberKeys: Send + Sync {
    /// `member_id`'s wrapped key, if they have one.
    async fn get(&self, member_id: Uuid) -> anyhow::Result<Option<Vec<u8>>>;
    /// Keeps `wrapped` as `member_id`'s key unless they have one: false when one was there first.
    async fn create(&self, member_id: Uuid, wrapped: &[u8]) -> anyhow::Result<bool>;
    /// Deletes `member_id`'s key and every object kept beside it, or with `only` that one object alone (a closed
    /// listing's paper); a member or an object already gone is a success.
    async fn shred(&self, member_id: Uuid, only: Option<&str>) -> anyhow::Result<()>;
    /// Keeps `body` as `member_id`'s object `name` beside their key, outside every database backup (a certificate's
    /// photo), until [`MemberKeys::shred`].
    async fn keep(
        &self,
        member_id: Uuid,
        name: &str,
        body: Vec<u8>,
        media_type: &str,
    ) -> anyhow::Result<()>;
    /// `member_id`'s object `name` (an imported certificate's photo, to read it).
    async fn object(&self, _member_id: Uuid, _name: &str) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("this store reads no object")
    }
    /// The bucket and key of `member_id`'s object `name`, for a reader that reads it where it is (a title deed).
    ///
    /// # Errors
    /// The store keeps its objects nowhere a reader reaches.
    fn location(&self, _member_id: Uuid, _name: &str) -> anyhow::Result<(String, String)> {
        anyhow::bail!("this store has no location")
    }
    /// A link that opens `member_id`'s object `name` for `lasts` (a certificate's photo, for staff).
    async fn view_url(
        &self,
        member_id: Uuid,
        name: &str,
        lasts: std::time::Duration,
    ) -> anyhow::Result<String>;
}

/// Makes a member's data key and opens a wrapped one, each bound to the member.
#[async_trait]
pub trait KeyWrap: Send + Sync {
    /// A new 32-byte data key for `member_id`: (the key, the key wrapped).
    async fn generate(&self, member_id: Uuid) -> anyhow::Result<(Vec<u8>, Vec<u8>)>;
    /// The data key `wrapped` holds for `member_id`.
    async fn unwrap(&self, member_id: Uuid, wrapped: &[u8]) -> anyhow::Result<Vec<u8>>;
}

/// The first byte of a sealed value: how it was sealed (AES-256-GCM, the nonce after it, the tag at the end).
const SEALED_V1: u8 = 1;
const TABLE: &str = "member.contact_version";

fn additional(member_id: Uuid, column: &str, contact_id: Uuid) -> Vec<u8> {
    format!("{TABLE}\0{column}\0{contact_id}\0{member_id}").into_bytes()
}

fn cipher(key: &[u8]) -> anyhow::Result<RandomizedNonceKey> {
    RandomizedNonceKey::new(&AES_256_GCM, key)
        .map_err(|_| anyhow::anyhow!("a member's data key is not 32 bytes"))
}

/// `member_id`'s key, made and kept the first time (two writers at once both end with the one kept first).
async fn key_to_seal(
    wrap: &dyn KeyWrap,
    keys: &dyn MemberKeys,
    member_id: Uuid,
) -> anyhow::Result<Vec<u8>> {
    if let Some(wrapped) = keys.get(member_id).await? {
        return wrap.unwrap(member_id, &wrapped).await;
    }
    let (key, wrapped) = wrap.generate(member_id).await?;
    if keys.create(member_id, &wrapped).await? {
        return Ok(key);
    }
    let kept = keys
        .get(member_id)
        .await?
        .context("a member's key was kept and is gone")?;
    wrap.unwrap(member_id, &kept).await
}

/// `values`, each sealed with `member_id`'s key to its column of `contact_id`: `SEALED_V1`, the nonce, the ciphertext
/// and tag. The key is asked once, and not at all for no value.
///
/// # Errors
/// The key cannot be made, kept or opened.
pub async fn seal_with(
    wrap: &dyn KeyWrap,
    keys: &dyn MemberKeys,
    member_id: Uuid,
    contact_id: Uuid,
    values: Columns<&str>,
) -> anyhow::Result<Columns<Vec<u8>>> {
    let mut all = Columns::default();
    if values.iter().all(Option::is_none) {
        return Ok(all);
    }
    let key = cipher(&key_to_seal(wrap, keys, member_id).await?)?;
    for ((column, value), sealed) in SEALED_COLUMNS.into_iter().zip(values).zip(&mut all) {
        let Some(value) = value else { continue };
        let mut body = value.as_bytes().to_vec();
        let nonce = key
            .seal_in_place_append_tag(
                Aad::from(additional(member_id, column, contact_id)),
                &mut body,
            )
            .map_err(|_| anyhow::anyhow!("a contact's {column} did not seal"))?;
        *sealed = Some([&[SEALED_V1], nonce.as_ref().as_slice(), &body].concat());
    }
    Ok(all)
}

/// The values [`seal_with`] sealed; never makes a key, and asks it once (not at all for no value).
///
/// # Errors
/// `member_id` has no key (erased), or one is not a value sealed with it to its column of `contact_id`.
pub async fn open_with(
    wrap: &dyn KeyWrap,
    keys: &dyn MemberKeys,
    member_id: Uuid,
    contact_id: Uuid,
    sealed: Columns<&[u8]>,
) -> anyhow::Result<Columns<String>> {
    let mut all = Columns::default();
    if sealed.iter().all(Option::is_none) {
        return Ok(all);
    }
    let Some(wrapped) = keys.get(member_id).await? else {
        bail!("member {member_id} has no key: what was sealed with it opens no more");
    };
    let key = cipher(&wrap.unwrap(member_id, &wrapped).await?)?;
    for ((column, sealed), value) in SEALED_COLUMNS.into_iter().zip(sealed).zip(&mut all) {
        let Some(sealed) = sealed else { continue };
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
                Aad::from(additional(member_id, column, contact_id)),
                &mut body,
            )
            .map_err(|_| {
                anyhow::anyhow!("a contact's {column} does not open with its member's key")
            })?;
        *value = Some(String::from_utf8(opened.to_vec()).context("a sealed value is not text")?);
    }
    Ok(all)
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

    fn object(&self, member_id: Uuid) -> String {
        format!("{}{member_id}", self.prefix)
    }
}

#[async_trait]
impl MemberKeys for S3MemberKeys {
    async fn get(&self, member_id: Uuid) -> anyhow::Result<Option<Vec<u8>>> {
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

    async fn create(&self, member_id: Uuid, wrapped: &[u8]) -> anyhow::Result<bool> {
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

    async fn shred(&self, member_id: Uuid, only: Option<&str>) -> anyhow::Result<()> {
        if let Some(name) = only {
            self.client
                .delete_object()
                .bucket(&self.bucket)
                .key(format!("{}/{name}", self.object(member_id)))
                .send()
                .await
                .context("deleting a member's object")?;
            return Ok(());
        }
        // Every object listed under the member, so one kept without its row (a write that failed after it) goes too.
        let mut listed = self
            .client
            .list_objects_v2()
            .bucket(&self.bucket)
            .prefix(format!("{}/", self.object(member_id)))
            .into_paginator()
            .send();
        let mut objects = vec![self.object(member_id)];
        while let Some(page) = listed.next().await {
            let page = page.context("listing a member's objects")?;
            objects.extend(
                page.contents()
                    .iter()
                    .filter_map(|object| object.key().map(str::to_owned)),
            );
        }
        for key in objects {
            self.client
                .delete_object()
                .bucket(&self.bucket)
                .key(key)
                .send()
                .await
                .context("deleting a member's key or object")?;
        }
        Ok(())
    }

    async fn keep(
        &self,
        member_id: Uuid,
        name: &str,
        body: Vec<u8>,
        media_type: &str,
    ) -> anyhow::Result<()> {
        let key = format!("{}/{name}", self.object(member_id));
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(&key)
            .content_type(media_type)
            .body(body.into())
            // The member task may only create (member-keys.tf): an object is never rewritten.
            .if_none_match("*")
            .send()
            .await
            .context("keeping a member's object")?;
        Ok(())
    }

    async fn object(&self, member_id: Uuid, name: &str) -> anyhow::Result<Vec<u8>> {
        Ok(self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(format!("{}/{name}", self.object(member_id)))
            .send()
            .await
            .context("reading a member's object")?
            .body
            .collect()
            .await
            .context("reading a member's object")?
            .to_vec())
    }

    fn location(&self, member_id: Uuid, name: &str) -> anyhow::Result<(String, String)> {
        Ok((
            self.bucket.clone(),
            format!("{}/{name}", self.object(member_id)),
        ))
    }

    async fn view_url(
        &self,
        member_id: Uuid,
        name: &str,
        lasts: std::time::Duration,
    ) -> anyhow::Result<String> {
        let presigned = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(format!("{}/{name}", self.object(member_id)))
            .response_content_disposition("inline")
            .presigned(aws_sdk_s3::presigning::PresigningConfig::expires_in(lasts)?)
            .await
            .map_err(|error| {
                anyhow::anyhow!("{}", aws_sdk_s3::error::DisplayErrorContext(error))
            })?;
        Ok(presigned.uri().to_owned())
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
        })
    }
}

/// What a member's wrapped data key is bound to: KMS opens it for this member alone.
const KEY_PURPOSE: &str = "member-data-key";

#[async_trait]
impl KeyWrap for KmsVault {
    async fn generate(&self, member_id: Uuid) -> anyhow::Result<(Vec<u8>, Vec<u8>)> {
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

    async fn unwrap(&self, member_id: Uuid, wrapped: &[u8]) -> anyhow::Result<Vec<u8>> {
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

#[async_trait]
impl Vault for KmsVault {
    async fn seal(
        &self,
        member_id: Uuid,
        contact_id: Uuid,
        values: Columns<&str>,
    ) -> anyhow::Result<Columns<Vec<u8>>> {
        seal_with(self, &self.keys, member_id, contact_id, values).await
    }

    async fn open(
        &self,
        member_id: Uuid,
        contact_id: Uuid,
        sealed: Columns<&[u8]>,
    ) -> anyhow::Result<Columns<String>> {
        open_with(self, &self.keys, member_id, contact_id, sealed).await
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
    use std::{
        collections::{btree_map::Entry, BTreeMap},
        sync::{
            atomic::{AtomicUsize, Ordering},
            Mutex,
        },
    };

    use async_trait::async_trait;
    use uuid::Uuid;

    use super::{open_with, seal_with, KeyWrap, MemberKeys};

    /// Wraps a key as the member id and the key, and opens it only for that member.
    struct Wrap;

    #[async_trait]
    impl KeyWrap for Wrap {
        async fn generate(&self, member_id: Uuid) -> anyhow::Result<(Vec<u8>, Vec<u8>)> {
            let key = Uuid::now_v7().as_bytes().repeat(2);
            Ok((
                key.clone(),
                [member_id.as_bytes().as_slice(), &key].concat(),
            ))
        }

        async fn unwrap(&self, member_id: Uuid, wrapped: &[u8]) -> anyhow::Result<Vec<u8>> {
            let (owner, key) = wrapped.split_at(16);
            anyhow::ensure!(owner == member_id.as_bytes(), "another member's key");
            Ok(key.to_vec())
        }
    }

    #[derive(Default)]
    struct Keys(Mutex<BTreeMap<Uuid, Vec<u8>>>, AtomicUsize);

    #[async_trait]
    impl MemberKeys for Keys {
        async fn get(&self, member_id: Uuid) -> anyhow::Result<Option<Vec<u8>>> {
            self.1.fetch_add(1, Ordering::Relaxed);
            Ok(self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&member_id)
                .cloned())
        }

        async fn create(&self, member_id: Uuid, wrapped: &[u8]) -> anyhow::Result<bool> {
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

        async fn shred(&self, member_id: Uuid, _: Option<&str>) -> anyhow::Result<()> {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&member_id);
            Ok(())
        }

        async fn keep(&self, _: Uuid, _: &str, _: Vec<u8>, _: &str) -> anyhow::Result<()> {
            anyhow::bail!("sealing keeps no object")
        }

        async fn view_url(
            &self,
            _: Uuid,
            _: &str,
            _: std::time::Duration,
        ) -> anyhow::Result<String> {
            anyhow::bail!("sealing opens no object")
        }
    }

    #[test]
    fn a_phone_is_compared_by_its_digits() {
        assert_eq!(super::phone_digits("010-0000-0000"), "01000000000");
        assert_eq!(super::phone_digits(" 010 0000 0000 "), "01000000000");
    }

    #[tokio::test]
    async fn a_value_opens_with_its_members_key_and_only_to_its_column_and_contact(
    ) -> anyhow::Result<()> {
        let keys = Keys::default();
        let (member, other, contact) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let [name, email, phone] = seal_with(
            &Wrap,
            &keys,
            member,
            contact,
            [Some("홍길동"), Some("a@example.com"), None],
        )
        .await?;
        assert_eq!(phone, None, "nothing to seal");
        assert_eq!(
            keys.0.lock().map(|k| k.len()).unwrap_or_default(),
            1,
            "one key a member"
        );
        let asked = keys.1.load(Ordering::Relaxed);
        assert_eq!(
            open_with(
                &Wrap,
                &keys,
                member,
                contact,
                [name.as_deref(), email.as_deref(), None]
            )
            .await?,
            [
                Some("홍길동".to_owned()),
                Some("a@example.com".to_owned()),
                None
            ]
        );
        assert_eq!(
            keys.1.load(Ordering::Relaxed) - asked,
            1,
            "the key is asked once for a contact"
        );
        let name = name.as_deref();
        assert!(
            open_with(&Wrap, &keys, member, contact, [None, name, None])
                .await
                .is_err(),
            "another column"
        );
        assert!(
            open_with(&Wrap, &keys, member, Uuid::now_v7(), [name, None, None])
                .await
                .is_err(),
            "another contact"
        );
        seal_with(&Wrap, &keys, other, contact, [Some("x"), None, None]).await?;
        assert!(
            open_with(&Wrap, &keys, other, contact, [name, None, None])
                .await
                .is_err(),
            "another member's key"
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_contact_with_no_value_makes_and_asks_no_key() -> anyhow::Result<()> {
        let keys = Keys::default();
        let (member, contact) = (Uuid::now_v7(), Uuid::now_v7());
        assert_eq!(
            seal_with(&Wrap, &keys, member, contact, [None; 3]).await?,
            [None, None, None]
        );
        assert_eq!(
            open_with(&Wrap, &keys, member, contact, [None; 3]).await?,
            [None, None, None]
        );
        assert_eq!(keys.1.load(Ordering::Relaxed), 0);
        Ok(())
    }

    /// A restore brings back the database (and with it the sealed values) and replays the erasure ledger; the keys
    /// are left as they are now, never restored, so a member erased before the restore stays unreadable in it.
    #[tokio::test]
    async fn an_erased_members_values_open_no_more_from_a_restored_database() -> anyhow::Result<()>
    {
        let keys = Keys::default();
        let (member, staying, contact) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let phone = [None, None, Some("010-0000-0000")];
        let backup = seal_with(&Wrap, &keys, member, contact, phone).await?;
        let kept = seal_with(&Wrap, &keys, staying, contact, phone).await?;
        let backup = backup.each_ref().map(Option::as_deref);
        let kept = kept.each_ref().map(Option::as_deref);
        keys.shred(member, None).await?;
        assert!(open_with(&Wrap, &keys, member, contact, backup)
            .await
            .is_err());
        assert!(keys.get(member).await?.is_none(), "opening makes no key");
        assert_eq!(
            open_with(&Wrap, &keys, staying, contact, kept).await?,
            [None, None, Some("010-0000-0000".to_owned())]
        );
        Ok(())
    }
}
