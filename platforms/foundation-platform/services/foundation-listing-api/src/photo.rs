//! A listing photo's upload, one presigned PUT and its confirm.
//!
//! A member asks for a presigned PUT at an upload key (the naming contract's
//! `listing_photo_upload`), puts the file there, and confirms it; the confirm copies it to the key of its bytes
//! (`listing_photo`), which a listing the member writes then names in `photos` ([`put_up`]). The PUT signs the file's
//! SHA-256 (`x-amz-checksum-sha256`) and its size, so the store refuses any other bytes, and its type; a member asks for
//! so many in a day. The confirm reads back the hash the PUT signed, the type and the size, copies, and writes down
//! which photo the upload became. Nothing is deleted here: the bucket's lifecycle expires the upload key after a day, and only the
//! erasure run deletes a photo. The service's keys are the R2 credential vendor's, on the photo prefixes alone
//! (`listing_api.photos` of the AWS contract), minted for an hour and asked again before they expire.

// The key forms are the naming contract's words, not formatting arguments.
#![allow(clippy::literal_string_with_formatting_args)]

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use anyhow::{anyhow, bail, Context};
use aws_credential_types::provider::{error::CredentialsError, future, ProvideCredentials};
use aws_sdk_s3::{
    config::Credentials,
    error::DisplayErrorContext,
    operation::head_object::HeadObjectError,
    presigning::{PresignedRequest, PresigningConfig},
};
use axum::{extract::State as Shared, http::StatusCode};
use chrono::{DateTime, Utc};
use foundation_outbox::R2ObjectStorage;
use foundation_shared_kernel::{MediaFormat, Sha256Hex};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use service_shell::{commit, commit_so_far, Caller, Json, Member, Path, Problem};
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    fields::{schema, Fields},
    refusal::Reason,
    visible, Answer, AppState,
};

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
        };
        let answer = vendor.answer().await?;
        let (Some(account), Some(bucket)) =
            (answer["account_id"].as_str(), answer["bucket"].as_str())
        else {
            bail!("the vendor's answer names no account or bucket");
        };
        Self::new(
            bucket,
            &format!("https://{account}.r2.cloudflarestorage.com"),
            vendor,
        )
    }

    fn new(
        bucket: &str,
        endpoint: &str,
        credentials: impl ProvideCredentials + 'static,
    ) -> anyhow::Result<Self> {
        let rules: Rules = serde_json::from_value(schema()?["x-listing"]["photo_upload"].clone())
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
    async fn purge(&self, photos: &[String]) -> anyhow::Result<()> {
        match &self.purge {
            Some(purge) if !photos.is_empty() => purge.send(photos).await,
            _ => Ok(()),
        }
    }

    fn upload_key(&self, upload_id: Uuid) -> String {
        self.upload_form
            .replace("{upload_id}", &upload_id.to_string())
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
            writer(&answer).map_err(|error| CredentialsError::provider_error(format!("{error:#}")))
        })
    }
}

/// 올릴 사진 파일.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewUpload {
    /// 파일 바이트의 SHA-256 (소문자 hex).
    #[schema(pattern = "^[0-9a-f]{64}$")]
    sha256: String,
    /// 파일 형식 (매물 계약의 `x-listing.photo_upload.media_types`).
    media_type: String,
    /// 파일의 바이트 수. 매물 계약의 `x-listing.photo_upload.max_bytes` 까지.
    #[schema(minimum = 1)]
    size_bytes: i64,
}

/// 사진 한 장을 올릴 곳.
#[derive(Debug, Serialize, ToSchema)]
pub struct PhotoUpload {
    /// 올린 뒤 확인에 쓰는 번호.
    upload_id: Uuid,
    /// PUT 할 주소.
    url: String,
    /// PUT 에 그대로 실을 머리글.
    headers: BTreeMap<String, String>,
    /// `url` 이 끝나는 때.
    expires_at: DateTime<Utc>,
}

/// 올린 사진.
#[derive(Debug, Serialize, ToSchema)]
pub struct Photo {
    /// 사진의 키. 매물의 `photos` 에 적는다.
    key: String,
}

/// 부른 사람만 쓰는 사진 주소.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SignedPhotos {
    /// 매물의 `photos` 차례대로.
    pub items: Vec<SignedPhoto>,
    /// 주소가 끝나는 때.
    pub expires_at: DateTime<Utc>,
}

/// 사진 하나의 주소.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SignedPhoto {
    /// 사진의 키.
    pub key: String,
    /// 받을 주소.
    pub url: String,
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
    commit_so_far(tx).await?;
    Ok(true)
}

/// Refuses `fields` when they name a photo that neither `member` uploaded nor a version of `listing` (none for a new
/// one) has.
///
/// # Errors
/// They name one, or the store refuses the read.
pub async fn put_up(
    reads: &mut PgConnection,
    member: Uuid,
    listing: Option<Uuid>,
    fields: &Fields,
) -> Answer<()> {
    let unknown: Vec<i64> = sqlx::query_scalar(
        "SELECT named.place \
         FROM jsonb_array_elements_text(coalesce($3::jsonb, '[]')) WITH ORDINALITY AS named (photo, place) \
         WHERE NOT EXISTS (SELECT FROM listing.photo_upload u WHERE u.member_id = $1 AND u.photo = named.photo) \
           AND named.photo NOT IN (SELECT jsonb_array_elements_text(v.body->'photos') \
                                   FROM listing.listing_version v WHERE v.listing_id = $2) \
         ORDER BY named.place",
    )
    .bind(member)
    .bind(listing)
    .bind(fields.get("photos"))
    .fetch_all(reads)
    .await?;
    if unknown.is_empty() {
        Ok(())
    } else {
        Err(Reason::PhotosNotReady(unknown).into())
    }
}

/// A key form's fixed head, up to its first placeholder.
fn head(form: &str) -> &str {
    form.split('{').next().unwrap_or(form)
}

/// The photo store, or the answer when this service was given none.
fn store(state: &AppState) -> Answer<&Photos> {
    state
        .photos
        .as_deref()
        .ok_or_else(|| Problem::unavailable(anyhow!("this service was given no photo store")))
}

/// The photo store did not do `what`.
fn failed(what: &str, error: impl std::error::Error) -> Problem {
    Problem::unavailable(anyhow!("{what}: {}", DisplayErrorContext(error)))
}

/// The photos among `keys` (all when `None`) that the parcel edge may serve: those a listing anyone sees names
/// ([`visible::PUBLIC`]). A listing seen by fewer has its photos signed for each who sees it ([`signed`]).
///
/// # Errors
/// The store refuses the read.
pub async fn shown_photos(
    reads: &mut PgConnection,
    keys: Option<&[String]>,
) -> sqlx::Result<BTreeSet<String>> {
    let shown: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT DISTINCT photo FROM listing.listing l, \
         jsonb_array_elements_text(coalesce(l.body->'photos', '[]')) AS photo \
         WHERE {} AND ($1::text[] IS NULL OR photo = ANY($1))",
        visible::PUBLIC
    )))
    .bind(keys)
    .fetch_all(reads)
    .await?;
    Ok(shown.into_iter().collect())
}

/// The version of `l` whose photos the edge should serve now: the one that is out, while anyone sees it.
fn served_version() -> String {
    format!("CASE WHEN {} THEN l.published_version END", visible::PUBLIC)
}

/// The photos of some version of `listing_id`, or of all of them.
async fn named(
    reads: &mut PgConnection,
    listing_id: Uuid,
    version: Option<i32>,
) -> sqlx::Result<BTreeSet<String>> {
    let named: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT photo FROM listing.listing_version v, \
         jsonb_array_elements_text(coalesce(v.body->'photos', '[]')) AS photo \
         WHERE v.listing_id = $1 AND ($2::integer IS NULL OR v.version = $2)",
    )
    .bind(listing_id)
    .bind(version)
    .fetch_all(reads)
    .await?;
    Ok(named.into_iter().collect())
}

/// Makes the markers of `listing_id`'s photos what the edge should serve, when they are not.
///
/// It writes down for which version they are. The listing is kept while it does, so of two that mark it the later one marks the later state.
///
/// # Errors
/// The store refuses a read or the write, the purge queue a send, or the photo store a put or a delete.
pub async fn mark(photos: &Photos, pool: &PgPool, listing_id: Uuid) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    let versions: Option<(Option<i32>, Option<i32>)> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {}, l.photos_marked_version FROM listing.listing l WHERE l.listing_id = $1 \
         FOR UPDATE OF l SKIP LOCKED",
            served_version()
        )))
        .bind(listing_id)
        .fetch_optional(&mut *tx)
        .await?;
    let Some((served, marked)) = versions.filter(|(served, marked)| served != marked) else {
        return Ok(());
    };
    let every = named(&mut tx, listing_id, None).await?;
    // Those there are markers of already; 0 is a listing moved here, whose markers are not known.
    let had = match marked {
        None => BTreeSet::new(),
        Some(0) => every.clone(),
        Some(version) => named(&mut tx, listing_id, Some(version)).await?,
    };
    let keys: Vec<String> = every.iter().cloned().collect();
    let shown = shown_photos(&mut tx, Some(&keys)).await?;
    let hidden: Vec<String> = had
        .difference(&shown)
        .filter(|key| photos.marker_key(key).is_some())
        .cloned()
        .collect();
    photos.purge(&hidden).await?;
    let bucket = photos.storage.bucket_name();
    let client = photos.storage.client();
    for key in &shown {
        if marked != Some(0) && had.contains(key) {
            continue;
        }
        if let Some(marker) = photos.marker_key(key) {
            client
                .put_object()
                .bucket(bucket)
                .key(marker)
                .send()
                .await?;
        }
    }
    for key in &hidden {
        if let Some(marker) = photos.marker_key(key) {
            client
                .delete_object()
                .bucket(bucket)
                .key(marker)
                .send()
                .await?;
        }
    }
    sqlx::query("UPDATE listing.listing SET photos_marked_version = $2 WHERE listing_id = $1")
        .bind(listing_id)
        .bind(served)
        .execute(&mut *tx)
        .await?;
    commit(tx).await?;
    Ok(())
}

/// [`mark`] right after a write of `listing_id`. A failure is logged, not answered: the write stands, and [`keep`]
/// marks it again within a minute.
pub async fn mark_one(state: &AppState, listing_id: Uuid) {
    let Some(photos) = state.photos.as_deref() else {
        return;
    };
    if let Err(error) = mark(photos, &state.pool, listing_id).await {
        tracing::error!(%listing_id, error = format!("{error:#}"), "the photos were not marked");
    }
}

/// Every minute, [`mark`]s the listings whose photos are not marked as they are seen now: what a write failed to mark,
/// and those of an office that stopped or opened again, which no write tells.
pub async fn keep(photos: Arc<Photos>, pool: PgPool) {
    let mut every = tokio::time::interval(Duration::from_secs(60));
    loop {
        every.tick().await;
        let waiting: sqlx::Result<Vec<Uuid>> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT l.listing_id FROM listing.listing l WHERE l.photos_marked_version IS DISTINCT FROM ({}) LIMIT 500",
            served_version()
        )))
        .fetch_all(&pool)
        .await;
        match waiting {
            Ok(waiting) => {
                for listing_id in waiting {
                    if let Err(error) = mark(&photos, &pool, listing_id).await {
                        tracing::error!(%listing_id, error = format!("{error:#}"), "the photos were not marked");
                    }
                }
            }
            Err(error) => tracing::error!(%error, "the photos to mark were not read"),
        }
    }
}

/// Presigned GETs of the first `most` photos of `fields`, none when it has none: how one who sees a listing the edge
/// serves to no one sees its photos.
///
/// # Errors
/// The photo store's keys cannot be had.
pub async fn signed(
    state: &AppState,
    fields: &Fields,
    most: usize,
) -> Answer<Option<SignedPhotos>> {
    let keys: Vec<&str> = fields
        .get("photos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(most)
        .collect();
    let (false, Some(photos)) = (keys.is_empty(), state.photos.as_deref()) else {
        return Ok(None);
    };
    let expires = Duration::from_secs(photos.rules.url_seconds);
    let mut items = Vec::with_capacity(keys.len());
    for key in keys {
        let presigned = photos
            .storage
            .client()
            .get_object()
            .bucket(photos.storage.bucket_name())
            .key(key)
            .presigned(PresigningConfig::expires_in(expires).map_err(anyhow::Error::from)?)
            .await
            .map_err(|error| failed("signing a photo", error))?;
        items.push(SignedPhoto {
            key: key.to_owned(),
            url: presigned.uri().to_owned(),
        });
    }
    Ok(Some(SignedPhotos {
        items,
        expires_at: Utc::now() + expires,
    }))
}

/// 사진 한 장을 올릴 미리 서명된 PUT. 파일의 SHA-256 과 크기, 형식이 서명에 들어가, 다른 바이트는 저장소가 받지 않는다.
#[utoipa::path(
    post,
    path = "/v1/listings/photos",
    operation_id = "uploadListingPhoto",
    request_body = NewUpload,
    responses((status = 201, description = "올릴 곳. `url` 에 `headers` 를 그대로 실어 올린다.", body = PhotoUpload))
)]
pub(crate) async fn upload(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Json(new): Json<NewUpload>,
) -> Answer<(StatusCode, Json<PhotoUpload>)> {
    let photos = store(&state)?;
    let hash = Sha256Hex::parse(&new.sha256).map_err(|_| {
        Reason::BadPhoto(
            "photo_hash",
            "파일의 SHA-256 값이 맞지 않습니다.".to_owned(),
        )
    })?;
    if photos.format(&new.media_type).is_none() {
        return Err(Reason::BadPhoto(
            "photo_type",
            "사진은 JPG, PNG, WebP 만 올릴 수 있습니다.".to_owned(),
        )
        .into());
    }
    let largest = photos.rules.max_bytes;
    if !(1..=largest).contains(&new.size_bytes) {
        return Err(Reason::BadPhoto(
            "photo_size",
            format!("사진 한 장은 {}MB까지 올릴 수 있습니다.", largest >> 20),
        )
        .into());
    }
    let upload_id = Uuid::now_v7();
    let most = photos.rules.per_member_per_day;
    if !counted(&state.pool, caller.member_id, upload_id, most).await? {
        return Err(Reason::TooManyPhotos(most).into());
    }
    let expires = Duration::from_secs(photos.rules.url_seconds);
    let put = photos
        .put_url(upload_id, &new, &hash, expires)
        .await
        .map_err(Problem::unavailable)?;
    let upload = PhotoUpload {
        upload_id,
        url: put.uri().to_owned(),
        headers: put
            .headers()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect(),
        expires_at: Utc::now() + expires,
    };
    Ok((StatusCode::CREATED, Json(upload)))
}

/// The `x-amz-checksum-sha256` value of `hash`: its 32 bytes in base64.
fn checksum(hash: &Sha256Hex) -> String {
    let bytes: Vec<u8> = (0..hash.as_str().len())
        .step_by(2)
        .filter_map(|at| u8::from_str_radix(&hash.as_str()[at..at + 2], 16).ok())
        .collect();
    base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes)
}

/// 부른 회원이 올린 파일을 그 바이트의 키로 옮겨 적고 그 키를 답한다. 같은 파일은 한 번만 남는다.
#[utoipa::path(
    post,
    path = "/v1/listings/photos/{upload_id}",
    operation_id = "confirmListingPhoto",
    params(("upload_id" = Uuid, Path, description = "올리기.")),
    responses((status = 200, description = "사진의 키.", body = Photo))
)]
pub(crate) async fn confirm(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(upload_id): Path<Uuid>,
) -> Answer<Json<Photo>> {
    let asked: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM listing.photo_upload WHERE upload_id = $1 AND member_id = $2)",
    )
    .bind(upload_id)
    .bind(caller.member_id)
    .fetch_one(&state.pool)
    .await?;
    if !asked {
        return Err(Reason::NoSuchUpload.into());
    }
    let photos = store(&state)?;
    let (client, bucket) = (photos.storage.client(), photos.storage.bucket_name());
    let upload = photos.upload_key(upload_id);
    let head = client
        .head_object()
        .bucket(bucket)
        .key(&upload)
        .send()
        .await
        .map_err(|error| {
            if error
                .as_service_error()
                .is_some_and(HeadObjectError::is_not_found)
            {
                Reason::NoSuchUpload.into()
            } else {
                failed("reading an upload", error)
            }
        })?;
    let hash = head
        .metadata()
        .and_then(|metadata| metadata.get(SHA256_METADATA))
        .and_then(|hex| Sha256Hex::parse(hex).ok());
    let format = head
        .content_type()
        .and_then(|media_type| photos.format(media_type));
    let fits = head
        .content_length()
        .is_some_and(|size| (1..=photos.rules.max_bytes).contains(&size));
    let (Some(hash), Some(format), true) = (hash, format, fits) else {
        return Err(Reason::UploadUnlike.into());
    };
    let key = photos.photo_key(&hash, format);
    // The key is its bytes': one already there is this file, and a copy racing this one writes the same bytes.
    match client.head_object().bucket(bucket).key(&key).send().await {
        Ok(_) => {}
        Err(error)
            if error
                .as_service_error()
                .is_some_and(HeadObjectError::is_not_found) =>
        {
            client
                .copy_object()
                .bucket(bucket)
                .key(&key)
                .copy_source(format!("{bucket}/{upload}"))
                .send()
                .await
                .map_err(|error| failed("copying an upload", error))?;
        }
        Err(error) => return Err(failed("reading a photo's key", error)),
    }
    // Not when it is asked for: anyone may name a hash, and its bytes in the store are what say they have the file.
    sqlx::query("UPDATE listing.photo_upload SET photo = $2 WHERE upload_id = $1")
        .bind(upload_id)
        .bind(&key)
        .execute(&state.pool)
        .await?;
    Ok(Json(Photo { key }))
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
