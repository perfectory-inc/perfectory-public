//! A listing photo's upload, one presigned PUT and its confirm.
//!
//! A member asks for a presigned PUT at an upload key (the naming contract's
//! `listing_photo_upload`), puts the file there, and confirms it; the confirm copies it to the key of its bytes
//! (`listing_photo`), which a listing then names in `photos`. The PUT signs the file's SHA-256 (`x-amz-checksum-sha256`)
//! and its size, so the store refuses any other bytes, and its type; a member asks for so many in a day. The confirm reads back the hash the PUT signed, the type and the
//! size, and copies. Nothing is deleted here: the bucket's lifecycle expires the upload key after a day, and only the
//! erasure run deletes a photo. The service's keys are the R2 credential vendor's, on the photo prefixes alone
//! (`listing_api.photos` of the AWS contract), minted for an hour and asked again before they expire.

// A refusal is the response itself, as the writes' (write.rs); the key forms are the naming contract's words, not
// formatting arguments.
#![allow(clippy::result_large_err, clippy::literal_string_with_formatting_args)]

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use anyhow::{anyhow, bail, Context};
use aws_credential_types::provider::{error::CredentialsError, future, ProvideCredentials};
use aws_sdk_s3::{
    config::Credentials,
    presigning::{PresignedRequest, PresigningConfig},
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use foundation_outbox::R2ObjectStorage;
use foundation_shared_kernel::{MediaFormat, Sha256Hex};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{write, AppState};

const NAMING: &str = include_str!("../../../config/naming.contract.json");
/// The user metadata the PUT signs the hash in, which the confirm reads back.
const SHA256_METADATA: &str = "sha256";

/// What an upload may be (`x-listing.photo_upload` of the contract).
#[derive(Debug, Deserialize)]
struct Rules {
    media_types: Vec<String>,
    max_bytes: i64,
    url_seconds: u64,
    /// How many uploads one member asks for in 24 hours.
    per_member_per_day: i64,
}

/// Where photos are put and what they may be.
pub struct Photos {
    storage: R2ObjectStorage,
    /// The vendor's read-only keys' store, when the alias declares prefixes it only reads (the one-off rehome's).
    reader: Option<R2ObjectStorage>,
    rules: Rules,
    upload_form: String,
    photo_form: String,
    marker_form: String,
    /// Where a photo whose marker is deleted is sent to be purged from the edge cache; `None` sends nowhere.
    pub(crate) purge: Option<Arc<crate::purge::Purge>>,
}

impl Photos {
    /// The photo store the vendor's alias `alias` of `function` mints keys on (its temporary credentials on the photo
    /// prefixes, asked again before they expire), with the bucket and account its first answer names.
    ///
    /// # Errors
    /// The contract or the naming contract lacks the rules or a key form, or the vendor does not answer.
    pub async fn from_vendor(function: &str, alias: &str) -> anyhow::Result<Self> {
        let aws = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .load()
            .await;
        let vendor = Vendor {
            client: aws_sdk_lambda::Client::new(&aws),
            function: format!("{function}:{alias}"),
            alias: alias.to_owned(),
            role: "writer",
        };
        let answer = vendor.answer().await?;
        let (Some(account), Some(bucket)) =
            (answer["account_id"].as_str(), answer["bucket"].as_str())
        else {
            bail!("the vendor's answer names no account or bucket");
        };
        let endpoint = format!("https://{account}.r2.cloudflarestorage.com");
        let reader = answer["reader"].is_object().then(|| Vendor {
            client: vendor.client.clone(),
            function: vendor.function.clone(),
            alias: vendor.alias.clone(),
            role: "reader",
        });
        let mut photos = Self::new(bucket, &endpoint, vendor)?;
        photos.reader = reader.map(|reader| {
            R2ObjectStorage::from_provider(
                bucket.to_owned(),
                endpoint,
                reader,
                Duration::from_secs(60),
            )
        });
        Ok(photos)
    }

    fn new(
        bucket: &str,
        endpoint: &str,
        credentials: impl ProvideCredentials + 'static,
    ) -> anyhow::Result<Self> {
        let rules: Rules =
            serde_json::from_value(crate::schema()?["x-listing"]["photo_upload"].clone())
                .context("config/listing.contract.json has no x-listing.photo_upload")?;
        let naming: Value =
            serde_json::from_str(NAMING).context("config/naming.contract.json is not JSON")?;
        let form = |name: &str| {
            naming["areas"]["media"]["forms"][name]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| anyhow!("config/naming.contract.json names no media form {name}"))
        };
        // Keys are renewed a URL's life before they expire, so no URL is signed with keys that end before it does.
        let renew = Duration::from_secs(rules.url_seconds + 60);
        Ok(Self {
            storage: R2ObjectStorage::from_provider(
                bucket.to_owned(),
                endpoint.to_owned(),
                credentials,
                renew,
            ),
            reader: None,
            rules,
            upload_form: form("listing_photo_upload")?,
            photo_form: form("listing_photo")?,
            marker_form: form("listing_photo_public")?,
            purge: None,
        })
    }

    /// The presigned PUT of `new` at the upload key of `upload_id`: its hash, size and type are signed, so the store takes
    /// no other file there.
    async fn put_url(
        &self,
        upload_id: Uuid,
        new: &NewUpload,
        hash: &Sha256Hex,
        expires: Duration,
    ) -> anyhow::Result<PresignedRequest> {
        self.storage
            .client()
            .put_object()
            .bucket(self.storage.bucket_name())
            .key(self.upload_key(upload_id))
            .content_type(&new.media_type)
            .content_length(new.size_bytes)
            .checksum_sha256(checksum(hash))
            .metadata(SHA256_METADATA, hash.as_str())
            .presigned(PresigningConfig::expires_in(expires)?)
            .await
            .map_err(|error| anyhow!("{}", aws_sdk_s3::error::DisplayErrorContext(error)))
    }

    /// Sends `photos` to be purged before their markers are deleted: a send that fails leaves the markers, which the
    /// next pass deletes and sends again.
    pub(crate) async fn purge(&self, photos: &[String]) -> anyhow::Result<()> {
        match &self.purge {
            Some(purge) if !photos.is_empty() => purge.send(photos).await,
            _ => Ok(()),
        }
    }

    fn upload_key(&self, upload_id: Uuid) -> String {
        self.upload_form
            .replace("{upload_id}", &upload_id.to_string())
    }

    /// The private photo form's head, before its `{sha256}`.
    pub(crate) fn photo_head(&self) -> String {
        self.photo_form
            .split("{sha256}")
            .next()
            .unwrap_or_default()
            .to_owned()
    }

    /// The photo store.
    pub(crate) const fn storage(&self) -> &R2ObjectStorage {
        &self.storage
    }

    /// The read-only store, when the vendor mints read-only keys.
    pub(crate) const fn reader(&self) -> Option<&R2ObjectStorage> {
        self.reader.as_ref()
    }

    fn photo_key(&self, hash: &Sha256Hex, format: MediaFormat) -> String {
        self.photo_form
            .replace("{sha256}", hash.as_str())
            .replace("{extension}", format.extension())
    }

    /// The marker of the photo `key` (the naming contract's `listing_photo_public`: the same file name under the
    /// marker head), or `None` for a key that is no listing photo's.
    fn marker_key(&self, key: &str) -> Option<String> {
        let name = key.strip_prefix(head(&self.photo_form))?;
        (!name.is_empty() && !name.contains('/'))
            .then(|| format!("{}{name}", head(&self.marker_form)))
    }

    /// The format of `media_type` when the contract takes it.
    fn format(&self, media_type: &str) -> Option<MediaFormat> {
        self.rules
            .media_types
            .iter()
            .any(|taken| taken == media_type)
            .then(|| {
                ["jpg", "png", "gif", "webp", "avif"]
                    .into_iter()
                    .filter_map(MediaFormat::from_extension)
                    .find(|format| format.content_type() == media_type)
            })
            .flatten()
    }
}

/// The R2 credential vendor (infra/aws collect.tf `r2_vend`), asked through the listing API's own alias.
#[derive(Debug)]
struct Vendor {
    client: aws_sdk_lambda::Client,
    function: String,
    alias: String,
    /// Which half of the answer it provides: `writer` or `reader`.
    role: &'static str,
}

impl Vendor {
    async fn answer(&self) -> anyhow::Result<Value> {
        let call = json!({ "call": "credentials", "lane": self.alias, "run_id": "listing-api" });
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

/// The `role` keys (`writer` or `reader`) of a vendor answer, expiring when it says.
fn keys(answer: &Value, role: &str) -> anyhow::Result<Credentials> {
    let half = &answer[role];
    let field = |name: &str| {
        half[name]
            .as_str()
            .with_context(|| format!("the vendor's {role} has no {name}"))
    };
    let expires = chrono::DateTime::parse_from_rfc3339(field("expiration")?)
        .context("the vendor's expiration")?;
    Ok(Credentials::new(
        field("access_key_id")?,
        field("secret_access_key")?,
        Some(field("session_token")?.to_owned()),
        Some(std::time::SystemTime::from(expires)),
        "listing-photo-vendor",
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
            keys(&answer, self.role)
                .map_err(|error| CredentialsError::provider_error(format!("{error:#}")))
        })
    }
}

/// `POST /v1/listings/photos`: what the file is.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewUpload {
    sha256: String,
    media_type: String,
    size_bytes: i64,
}

/// Counts `upload_id` as one of `member`'s uploads of the day; `false`, counting nothing, once they asked for `most`.
///
/// # Errors
/// The store refuses the read or the write.
pub async fn counted(
    pool: &PgPool,
    member: Uuid,
    upload_id: Uuid,
    most: i64,
) -> anyhow::Result<bool> {
    let mut tx = pool.begin().await?;
    // One member's uploads are counted one at a time, so requests sent together do not pass the limit together.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('photo_upload:' || $1::text, 0))")
        .bind(member)
        .execute(&mut *tx)
        .await?;
    let today: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM listing.photo_upload \
         WHERE member_id = $1 AND asked_at > now() - interval '24 hours'",
    )
    .bind(member)
    .fetch_one(&mut *tx)
    .await?;
    if today >= most {
        return Ok(false);
    }
    sqlx::query("INSERT INTO listing.photo_upload (upload_id, member_id) VALUES ($1, $2)")
        .bind(upload_id)
        .bind(member)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

fn status(code: StatusCode, detail: &str) -> Response {
    (code, Json(json!({ "detail": detail }))).into_response()
}

/// The photo store and the member calling, or the answer that ends the request.
async fn member_call<'s>(
    state: &'s AppState,
    headers: &HeaderMap,
) -> Result<(&'s Photos, Uuid), Response> {
    let Some(photos) = state.photos.as_deref() else {
        return Err(status(
            StatusCode::SERVICE_UNAVAILABLE,
            "this service takes no photos",
        ));
    };
    let Some(member) = write::member(state, headers).await? else {
        return Err(status(StatusCode::FORBIDDEN, "only a member puts photos"));
    };
    Ok((photos, member))
}

fn failed(error: &impl std::fmt::Display, what: &str) -> Response {
    tracing::error!(what, error = %error, "the photo store failed");
    status(
        StatusCode::SERVICE_UNAVAILABLE,
        "the photo store did not answer",
    )
}

/// A key form's fixed head, up to its first placeholder.
fn head(form: &str) -> &str {
    form.split('{').next().unwrap_or(form)
}

/// The photos among `keys` (all when `None`) that the parcel edge may serve.
///
/// Those a version anyone sees names. The rule of what anyone sees is the store's one ([`crate::shown`], [`crate::Audience::Anyone`]); a
/// listing seen by fewer has its photos signed for each who sees it (`GET /v1/listings/{id}/photos`).
///
/// # Errors
/// The store refuses the read.
pub async fn shown_photos(
    pool: &PgPool,
    keys: Option<&[String]>,
) -> anyhow::Result<BTreeSet<String>> {
    let query = format!(
        "SELECT DISTINCT photo FROM ({}) AS shown, \
         jsonb_array_elements_text(coalesce(shown.attributes->'photos', '[]')) AS photo \
         WHERE shown.attributes->>'visibility' = ANY($2) AND ($1::text[] IS NULL OR photo = ANY($1))",
        crate::shown("listing.listing_version", "")
    );
    Ok(sqlx::query_scalar::<_, String>(&query)
        .bind(keys)
        .bind(crate::Audience::Anyone.visibilities())
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect())
}

/// Puts the marker of each of `keys` a shown version names and deletes the marker of each other.
///
/// After a write that may change what the public sees of a listing, over every photo any of its versions names. The
/// photos whose markers it deletes are sent to be purged first.
///
/// # Errors
/// The store refuses the read, the purge queue a send, or the photo store a put or a delete.
pub async fn mark(photos: &Photos, pool: &PgPool, keys: &[String]) -> anyhow::Result<()> {
    let shown = shown_photos(pool, Some(keys)).await?;
    let (shown_keys, hidden): (Vec<&String>, Vec<&String>) =
        keys.iter().partition(|key| shown.contains(*key));
    let hidden: Vec<String> = hidden
        .into_iter()
        .filter(|key| photos.marker_key(key).is_some())
        .cloned()
        .collect();
    photos.purge(&hidden).await?;
    let bucket = photos.storage.bucket_name();
    for key in shown_keys {
        if let Some(marker) = photos.marker_key(key) {
            photos
                .storage
                .client()
                .put_object()
                .bucket(bucket)
                .key(&marker)
                .send()
                .await?;
        }
    }
    for key in &hidden {
        if let Some(marker) = photos.marker_key(key) {
            photos
                .storage
                .client()
                .delete_object()
                .bucket(bucket)
                .key(&marker)
                .send()
                .await?;
        }
    }
    Ok(())
}

/// After a publish or a close of `listing_id` (its new `status`): marks every photo its versions name.
///
/// Only those writes change what the public sees of it. A failure is logged, not answered: the write stands, and the
/// next start's [`reconcile`] (and the erasure run's sweep of stale markers) makes the markers right.
pub async fn marked_after(state: &AppState, listing_id: Uuid, status: &str) {
    let Some(photos) = state.photos.as_deref() else {
        return;
    };
    if !matches!(status, "published" | "closed") {
        return;
    }
    let named = sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT photo FROM listing.listing_version, \
         jsonb_array_elements_text(coalesce(attributes->'photos', '[]')) AS photo WHERE listing_id = $1",
    )
    .bind(listing_id)
    .fetch_all(&state.pool)
    .await;
    let marked = match named {
        Ok(named) => mark(photos, &state.pool, &named).await,
        Err(error) => Err(error.into()),
    };
    if let Err(error) = marked {
        tracing::error!(%listing_id, error = format!("{error:#}"), "the photo markers were not made");
    }
}

/// Makes the markers what the store says: a marker for every shown photo, none for any other.
///
/// Run at the service's start, so a mark a write failed to make (and the photos of listings written before markers)
/// is made then.
///
/// # Errors
/// The store refuses the read, the purge queue a send, or the photo store a list, a put or a delete.
pub async fn reconcile(photos: &Photos, pool: &PgPool) -> anyhow::Result<(usize, usize)> {
    let bucket = photos.storage.bucket_name();
    let (photo_head, marker_head) = (head(&photos.photo_form), head(&photos.marker_form));
    // Listed before the store is read: a marker a publish puts meanwhile is not listed, so it is never deleted here.
    let mut listed = Vec::new();
    let mut pages = photos
        .storage
        .client()
        .list_objects_v2()
        .bucket(bucket)
        .prefix(marker_head)
        .into_paginator()
        .send();
    while let Some(page) = pages.next().await {
        listed.extend(
            page?
                .contents()
                .iter()
                .filter_map(|object| object.key().map(str::to_owned)),
        );
    }
    let shown = shown_photos(pool, None).await?;
    let (kept, stale): (Vec<_>, Vec<_>) = listed
        .into_iter()
        .map(|marker| {
            (
                format!("{photo_head}{}", &marker[marker_head.len()..]),
                marker,
            )
        })
        .partition(|(photo, _)| shown.contains(photo));
    let kept: BTreeSet<String> = kept.into_iter().map(|(photo, _)| photo).collect();
    let stale_photos: Vec<String> = stale.iter().map(|(photo, _)| photo.clone()).collect();
    photos.purge(&stale_photos).await?;
    for (_, marker) in &stale {
        photos
            .storage
            .client()
            .delete_object()
            .bucket(bucket)
            .key(marker)
            .send()
            .await?;
    }
    let deleted = stale.len();
    let mut put = 0;
    for photo in shown.difference(&kept) {
        if let Some(marker) = photos.marker_key(photo) {
            photos
                .storage
                .client()
                .put_object()
                .bucket(bucket)
                .key(marker)
                .send()
                .await?;
            put += 1;
        }
    }
    Ok((put, deleted))
}

/// Presigned GETs of `keys`, each `{ key, url }` in their order, and when they end: how a listing's parties see its
/// photos before (or without) the public address a published listing's photos have.
///
/// # Errors
/// The photo store's keys cannot be had or a GET cannot be signed.
pub async fn signed(
    photos: &Photos,
    keys: &[&str],
) -> anyhow::Result<(Vec<Value>, chrono::DateTime<chrono::Utc>)> {
    let expires = Duration::from_secs(photos.rules.url_seconds);
    let mut signed = Vec::with_capacity(keys.len());
    for key in keys {
        let presigned = photos
            .storage
            .client()
            .get_object()
            .bucket(photos.storage.bucket_name())
            .key(*key)
            .presigned(PresigningConfig::expires_in(expires)?)
            .await
            .map_err(|error| anyhow!("{}", aws_sdk_s3::error::DisplayErrorContext(error)))?;
        signed.push(json!({ "key": key, "url": presigned.uri() }));
    }
    Ok((signed, chrono::Utc::now() + expires))
}

/// `POST /v1/listings/photos`: a presigned PUT for one file.
pub async fn upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(new): Json<NewUpload>,
) -> Response {
    let (photos, member) = match member_call(&state, &headers).await {
        Ok(called) => called,
        Err(refusal) => return refusal,
    };
    let (Ok(hash), Some(_)) = (
        Sha256Hex::parse(&new.sha256),
        photos.format(&new.media_type),
    ) else {
        return status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "sha256 is no lowercase hex digest or the type is not taken",
        );
    };
    if !(1..=photos.rules.max_bytes).contains(&new.size_bytes) {
        return status(
            StatusCode::UNPROCESSABLE_ENTITY,
            &format!("a photo is 1 to {} bytes", photos.rules.max_bytes),
        );
    }
    let upload_id = Uuid::now_v7();
    let most = photos.rules.per_member_per_day;
    match counted(&state.pool, member, upload_id, most).await {
        Ok(true) => {}
        Ok(false) => {
            return status(
                StatusCode::TOO_MANY_REQUESTS,
                &format!("a member uploads at most {most} photos a day"),
            )
        }
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "a photo upload could not be counted"
            );
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    }
    let expires = Duration::from_secs(photos.rules.url_seconds);
    let presigned = match photos.put_url(upload_id, &new, &hash, expires).await {
        Ok(presigned) => presigned,
        Err(error) => return failed(&format!("{error:#}"), "presigning"),
    };
    let headers: serde_json::Map<String, Value> = presigned
        .headers()
        .map(|(name, value)| (name.to_owned(), json!(value)))
        .collect();
    let expires_at = chrono::Utc::now() + expires;
    (
        StatusCode::CREATED,
        Json(json!({ "upload_id": upload_id, "url": presigned.uri(), "headers": headers, "expires_at": expires_at })),
    )
        .into_response()
}

/// The `x-amz-checksum-sha256` value of `hash`: its 32 bytes in base64.
fn checksum(hash: &Sha256Hex) -> String {
    let bytes: Vec<u8> = (0..hash.as_str().len())
        .step_by(2)
        .filter_map(|at| u8::from_str_radix(&hash.as_str()[at..at + 2], 16).ok())
        .collect();
    base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes)
}

/// `POST /v1/listings/photos/{upload_id}`: the put file copied to the key of its bytes, which it answers.
pub async fn confirm(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(upload_id): Path<Uuid>,
) -> Response {
    let photos = match member_call(&state, &headers).await {
        Ok((photos, _)) => photos,
        Err(refusal) => return refusal,
    };
    let upload = photos.upload_key(upload_id);
    let head = match photos
        .storage
        .client()
        .head_object()
        .bucket(photos.storage.bucket_name())
        .key(&upload)
        .send()
        .await
    {
        Ok(head) => head,
        Err(error)
            if error
                .as_service_error()
                .is_some_and(aws_sdk_s3::operation::head_object::HeadObjectError::is_not_found) =>
        {
            return status(
                StatusCode::NOT_FOUND,
                "no file was put at this upload, or it expired",
            );
        }
        Err(error) => {
            return failed(
                &aws_sdk_s3::error::DisplayErrorContext(error),
                "reading the upload",
            )
        }
    };
    let hash = head
        .metadata()
        .and_then(|metadata| metadata.get(SHA256_METADATA))
        .and_then(|hex| Sha256Hex::parse(hex).ok());
    let format = head
        .content_type()
        .and_then(|media_type| photos.format(media_type));
    let (Some(hash), Some(format)) = (hash, format) else {
        return status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "the upload was not put with its presigned headers",
        );
    };
    if !head
        .content_length()
        .is_some_and(|size| (1..=photos.rules.max_bytes).contains(&size))
    {
        return status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "the file is empty or larger than the contract takes",
        );
    }
    let key = photos.photo_key(&hash, format);
    // The key is its bytes': one already there is this file, and a copy racing this one writes the same bytes.
    let existing = photos
        .storage
        .client()
        .head_object()
        .bucket(photos.storage.bucket_name())
        .key(&key)
        .send()
        .await;
    match existing {
        Ok(_) => {}
        Err(error)
            if error
                .as_service_error()
                .is_some_and(aws_sdk_s3::operation::head_object::HeadObjectError::is_not_found) =>
        {
            let copied = photos
                .storage
                .client()
                .copy_object()
                .bucket(photos.storage.bucket_name())
                .key(&key)
                .copy_source(format!("{}/{upload}", photos.storage.bucket_name()))
                .send()
                .await;
            if let Err(error) = copied {
                return failed(
                    &aws_sdk_s3::error::DisplayErrorContext(error),
                    "copying the upload",
                );
            }
        }
        Err(error) => {
            return failed(
                &aws_sdk_s3::error::DisplayErrorContext(error),
                "reading the photo key",
            )
        }
    }
    Json(json!({ "key": key })).into_response()
}

/// The `OpenAPI` operations of the photo upload.
pub fn operations(document: &mut Value) {
    let refused = json!({
        "401": { "description": "로그인 토큰이 없거나 맞지 않다." },
        "403": { "description": "회원이 아니다." },
        "503": { "description": "토큰 발급자·회원 서비스·사진 저장소가 답하지 않았다." }
    });
    let mut upload = refused.clone();
    upload["201"] = json!({ "description": "미리 서명된 PUT: url 에 headers 를 그대로 실어 파일을 올린다.", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/PhotoUpload" } } } });
    upload["422"] = json!({ "description": "sha256 이 소문자 hex 다이제스트가 아니거나, 받지 않는 형식이거나, 비었거나 계약보다 크다." });
    upload["429"] = json!({ "description": "하루에 올릴 수 있는 장수를 넘었다." });
    let mut confirmed = refused;
    confirmed["200"] = json!({ "description": "사진의 키: 매물의 photos 에 적는다.", "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Photo" } } } });
    confirmed["404"] =
        json!({ "description": "이 올리기에 올린 파일이 없거나, 하루가 지나 지워졌다." });
    confirmed["422"] =
        json!({ "description": "미리 서명된 헤더 없이 올렸거나, 비었거나 계약보다 크다." });
    document["paths"]["/v1/listings/photos"]["post"] = json!({
        "operationId": "uploadListingPhoto",
        "summary": "사진 한 장을 올릴 미리 서명된 PUT. 파일의 SHA-256 과 크기, 형식이 서명에 들어가, 다른 바이트는 저장소가 받지 않는다.",
        "security": [{ "member": [] }],
        "requestBody": { "required": true, "content": { "application/json": { "schema": { "$ref": "#/components/schemas/NewPhotoUpload" } } } },
        "responses": upload
    });
    document["paths"]["/v1/listings/photos/{upload_id}"]["post"] = json!({
        "operationId": "confirmListingPhoto",
        "summary": "올린 파일을 그 바이트의 키로 옮겨 적고 그 키를 답한다. 같은 파일은 한 번만 남는다.",
        "security": [{ "member": [] }],
        "parameters": [{ "name": "upload_id", "in": "path", "required": true, "schema": { "type": "string", "format": "uuid" } }],
        "responses": confirmed
    });
    let schemas = &mut document["components"]["schemas"];
    schemas["NewPhotoUpload"] = json!({
        "type": "object", "additionalProperties": false, "required": ["sha256", "media_type", "size_bytes"],
        "properties": {
            "sha256": { "type": "string", "pattern": "^[0-9a-f]{64}$", "description": "파일 바이트의 SHA-256 (소문자 hex)." },
            "media_type": { "type": "string", "description": "파일 형식 (계약 x-listing.photo_upload.media_types)." },
            "size_bytes": { "type": "integer", "format": "int64", "minimum": 1, "description": "파일의 바이트 수, 계약 x-listing.photo_upload.max_bytes 까지." }
        }
    });
    schemas["PhotoUpload"] = json!({
        "type": "object", "additionalProperties": false, "required": ["upload_id", "url", "headers", "expires_at"],
        "properties": {
            "upload_id": { "type": "string", "format": "uuid", "description": "올리기 id: 올린 뒤 확인에 쓴다." },
            "url": { "type": "string", "format": "uri", "description": "PUT 할 주소." },
            "headers": { "type": "object", "additionalProperties": { "type": "string" }, "description": "PUT 에 그대로 실을 헤더." },
            "expires_at": { "type": "string", "format": "date-time", "description": "url 이 끝나는 때." }
        }
    });
    schemas["Photo"] = json!({
        "type": "object", "additionalProperties": false, "required": ["key"],
        "properties": { "key": { "type": "string", "description": "사진의 키 (매물 photos 의 한 항목)." } }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vendor_answer_gives_its_writer_keys_until_they_expire() -> anyhow::Result<()> {
        let answer = json!({ "writer": { "access_key_id": "a", "secret_access_key": "s", "session_token": "t", "expiration": "2099-01-01T00:00:00Z" } });
        let writer = keys(&answer, "writer")?;
        assert_eq!(
            (writer.access_key_id(), writer.session_token()),
            ("a", Some("t"))
        );
        assert!(writer.expiry().is_some());
        assert!(keys(&json!({ "writer": null }), "writer").is_err());
        Ok(())
    }

    #[test]
    fn a_checksum_is_the_digests_bytes_in_base64() -> anyhow::Result<()> {
        // SHA-256 of the empty string.
        let hash =
            Sha256Hex::parse("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")?;
        assert_eq!(
            checksum(&hash),
            "47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_put_is_signed_for_one_size() -> anyhow::Result<()> {
        let photos = Photos::new(
            "synthetic-bucket",
            "https://synthetic.example.test",
            Credentials::new("synthetic", "synthetic", None, None, "test"),
        )?;
        let new = NewUpload {
            sha256: "a".repeat(64),
            media_type: "image/jpeg".to_owned(),
            size_bytes: 1234,
        };
        let hash = Sha256Hex::parse(&new.sha256)?;
        let put = photos
            .put_url(Uuid::nil(), &new, &hash, Duration::from_secs(60))
            .await?;
        let signed = put
            .uri()
            .split('&')
            .find_map(|part| part.strip_prefix("X-Amz-SignedHeaders="))
            .unwrap_or_default()
            .to_owned();
        for header in ["content-length", "content-type"] {
            assert!(signed.split("%3B").any(|name| name == header), "{signed}");
        }
        assert_eq!(
            put.headers()
                .find_map(|(name, value)| (name == "content-length").then_some(value)),
            Some("1234")
        );
        Ok(())
    }

    #[test]
    fn the_keys_are_the_naming_contracts_and_the_types_the_listing_contracts() -> anyhow::Result<()>
    {
        let photos = Photos::new(
            "synthetic-bucket",
            "https://synthetic.example.test",
            Credentials::new("synthetic", "synthetic", None, None, "test"),
        )?;
        let upload = Uuid::nil();
        assert_eq!(
            photos.upload_key(upload),
            format!("media/listing-photo/pending/{upload}")
        );
        let hash = Sha256Hex::parse(&"a".repeat(64))?;
        assert_eq!(
            photos.photo_key(&hash, MediaFormat::Jpeg),
            format!("media/listing-photo/sha256/{}.jpg", "a".repeat(64))
        );
        assert_eq!(photos.format("image/jpeg"), Some(MediaFormat::Jpeg));
        let key = photos.photo_key(&hash, MediaFormat::Jpeg);
        assert_eq!(
            photos.marker_key(&key).as_deref(),
            Some(format!("media/listing-photo/public/{}.jpg", hash.as_str()).as_str())
        );
        assert_eq!(photos.marker_key(&photos.upload_key(upload)), None);
        assert_eq!(photos.format("application/pdf"), None);
        Ok(())
    }
}
