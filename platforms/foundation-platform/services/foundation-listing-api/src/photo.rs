//! A listing photo's upload, one presigned PUT and its confirm, and how who sees the listing sees it.
//!
//! A member asks for a presigned PUT at an upload key (the naming contract's
//! `listing_photo_upload`), puts the file there, and confirms it; the confirm copies it to the key of its bytes
//! (`listing_photo`), which a listing the member writes then names in `photos` ([`put_up`]). The PUT signs the file's
//! SHA-256 (`x-amz-checksum-sha256`) and its size, so the store refuses any other bytes, and its type; a member asks for
//! so many in a day. The confirm reads back the hash the PUT signed, the type and the size, writes down which photo the
//! upload became, and copies it there. Nothing is deleted here: the bucket's lifecycle expires the upload key after a
//! day, and the erasure run a photo that no listing's version names nor an upload of the last `unnamed_days`
//! (`crate::erase`). The service's keys are the R2 credential vendor's, on the photo prefixes alone
//! (`listing_api.photos` of the AWS contract), minted for an hour and asked again before they expire.
//!
//! A photo is seen at the parcel edge's display sizes, never as the file it was put as: of a listing everyone sees while
//! its marker is there ([`mark`]), of another with a short pass its answer carries ([`signed`]). Staff who check a listing
//! have the file too ([`with_files`]).

// The key forms are the naming contract's words, not formatting arguments.
#![allow(clippy::literal_string_with_formatting_args)]

use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU16,
    sync::Arc,
    time::Duration,
};

use anyhow::{anyhow, bail, ensure, Context};
use aws_credential_types::provider::{error::CredentialsError, future, ProvideCredentials};
use aws_sdk_s3::{
    config::Credentials,
    error::DisplayErrorContext,
    operation::head_object::HeadObjectError,
    presigning::{PresignedRequest, PresigningConfig},
};
use axum::{extract::State as Shared, http::StatusCode};
use chrono::{DateTime, TimeDelta, Utc};
use foundation_outbox::{
    object_storage::{ObjectWriteMode, PutObjectRequest},
    ObjectStorageService as _, PublishError, R2ObjectStorage,
};
use foundation_shared_kernel::{MediaFormat, Sha256Hex};
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use hmac::{Hmac, Mac as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use service_shell::{commit_so_far, Caller, Json, Member, Path, Problem, Round};
use sha2::Sha256;
use sqlx::{PgConnection, PgPool};
use tokio::sync::OnceCell;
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
/// The markers put or deleted at once.
const AT_ONCE: usize = 8;
/// How often [`mark`] looks at a listing that keeps changing while it is marked.
const LOOKS: usize = 5;
/// How long who marks a listing does it alone after each look, and the most of it they ask the photo store.
const TURN: Duration = Duration::from_secs(60);
const ASKING: Duration = Duration::from_secs(30);

/// What an upload may be (`x-listing.photo_upload` of the contract).
#[derive(Debug, Deserialize)]
struct Rules {
    media_types: Vec<String>,
    max_bytes: i64,
    url_seconds: u32,
    /// How many uploads one member asks for in 24 hours.
    per_member_per_day: i64,
    /// How long an upload no listing names is kept.
    unnamed_days: NonZeroU16,
}

impl Rules {
    fn load() -> anyhow::Result<Self> {
        serde_json::from_value(schema()?["x-listing"]["photo_upload"].clone())
            .context("config/listing.contract.json has no x-listing.photo_upload")
    }
}

/// How many days an upload that no listing names is kept.
///
/// # Errors
/// The contract lacks the rules.
pub fn unnamed_days() -> anyhow::Result<u16> {
    Ok(Rules::load()?.unnamed_days.get())
}

/// Where photos are put and what they may be.
pub struct Photos {
    storage: R2ObjectStorage,
    rules: Rules,
    upload_form: String,
    photo_form: String,
    marker_form: String,
    pass_key_at: String,
    pass_key: OnceCell<String>,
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

    /// The photo store `bucket` at `endpoint`, its keys `credentials`'s.
    ///
    /// # Errors
    /// The contract or the naming contract lacks the rules or a key form.
    pub fn new(
        bucket: &str,
        endpoint: &str,
        credentials: impl ProvideCredentials + 'static,
    ) -> anyhow::Result<Self> {
        let rules = Rules::load()?;
        let naming: Value =
            serde_json::from_str(NAMING).context("config/naming.contract.json is not JSON")?;
        let form = |name: &str| {
            naming["areas"]["media"]["forms"][name]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| anyhow!("config/naming.contract.json names no media form {name}"))
        };
        // Keys are renewed a URL's life before they expire, so no URL is signed with keys that end before it does.
        let renew = Duration::from_secs(u64::from(rules.url_seconds) + 60);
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
            pass_key_at: form("listing_photo_pass_key")?,
            pass_key: OnceCell::new(),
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

    /// What passes are signed with: one private object, which the parcel edge reads too. Every task that signs asks the store
    /// to make it, and the store keeps the first alone.
    async fn pass_key(&self) -> anyhow::Result<&String> {
        self.pass_key
            .get_or_try_init(|| async {
                let made = PutObjectRequest {
                    key: self.pass_key_at.clone(),
                    body: format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
                        .into_bytes(),
                    content_type: "text/plain".to_owned(),
                    cache_control: "no-store".to_owned(),
                    write_mode: ObjectWriteMode::CreateOnly,
                    sha256: None,
                };
                match self.storage.put_object(made).await {
                    Ok(()) | Err(PublishError::ObjectAlreadyExists { .. }) => {}
                    Err(error) => return Err(error.into()),
                }
                let kept = self.storage.get_object_bytes(&self.pass_key_at).await?;
                Ok(String::from_utf8(kept)?)
            })
            .await
    }

    /// Sends `photos` to be purged before their markers are deleted: a send that fails leaves the markers, which the
    /// next pass deletes and sends again.
    async fn purge(&self, photos: &[String]) -> anyhow::Result<()> {
        match &self.purge {
            Some(purge) if !photos.is_empty() => purge.send(photos).await,
            _ => Ok(()),
        }
    }

    /// Puts the markers of `show` and deletes those of `hide`.
    async fn set_markers(&self, show: &[String], hide: &[String]) -> anyhow::Result<()> {
        self.purge(hide).await?;
        let (bucket, client) = (self.storage.bucket_name(), self.storage.client());
        let shown = show.iter().map(|key| (key, true));
        stream::iter(shown.chain(hide.iter().map(|key| (key, false))))
            .map(Ok)
            .try_for_each_concurrent(AT_ONCE, |(key, shown)| async move {
                let marker = self.marker_key(key);
                if shown {
                    let put = client.put_object().bucket(bucket).set_key(marker);
                    put.send().await?;
                } else {
                    let delete = client.delete_object().bucket(bucket).set_key(marker);
                    delete.send().await?;
                }
                Ok(())
            })
            .await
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

/// 부른 사람이 사진을 보는 표.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SignedPhotos {
    /// 매물의 `photos` 차례대로.
    pub items: Vec<SignedPhoto>,
    /// 이때까지는 쓸 수 있다.
    pub expires_at: DateTime<Utc>,
}

/// 사진 하나를 보는 표.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct SignedPhoto {
    /// 사진의 키.
    pub key: String,
    /// 줄인 사진을 여는 표. 누구나 보는 사진의 주소에서 크기와 키 사이에 끼운다:
    /// `/media/sized/width=400,fit=scale-down,format=webp,metadata=none/{pass}/{key}`.
    pub pass: String,
    /// 올린 파일 그대로의 주소. 직원이 매물을 확인할 때만 있다.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(required = false)]
    pub url: Option<String>,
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
/// The uploads they name are held until `reads`' transaction ends, so the erasure run lets none go meanwhile.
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
        "WITH named AS (SELECT * FROM jsonb_array_elements_text(coalesce($3::jsonb, '[]')) \
                        WITH ORDINALITY AS named (photo, place)), \
              uploaded AS (SELECT photo FROM listing.photo_upload \
                           WHERE member_id = $1 AND photo IN (SELECT photo FROM named) FOR KEY SHARE) \
         SELECT place FROM named \
         WHERE photo NOT IN (SELECT photo FROM uploaded) \
           AND photo NOT IN (SELECT jsonb_array_elements_text(v.body->'photos') \
                             FROM listing.listing_version v WHERE v.listing_id = $2) \
         ORDER BY place",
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

/// The photos among `keys` (all when `None`) that the parcel edge serves to anyone: those a listing anyone sees names
/// ([`visible::PUBLIC`]).
///
/// A listing seen by fewer has passes to its photos signed for each who sees it ([`signed`]).
///
/// # Errors
/// The store refuses the read.
pub async fn shown_photos(
    reads: &mut PgConnection,
    keys: Option<&[String]>,
) -> sqlx::Result<BTreeSet<String>> {
    let every = format!(
        "SELECT DISTINCT photo FROM listing.listing l, \
         jsonb_array_elements_text(coalesce(l.body->'photos', '[]')) AS photo WHERE {}",
        visible::PUBLIC
    );
    let shown: Vec<String> = match keys {
        None => sqlx::query_scalar(&every).fetch_all(reads).await?,
        // The listings that name one are found by the index `listing_photo`.
        Some(keys) => {
            sqlx::query_scalar(&format!(
                "{every} AND l.body->'photos' ?| $1 AND photo = ANY($1)"
            ))
            .bind(keys)
            .fetch_all(reads)
            .await?
        }
    };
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

/// Makes the markers of `listing_id`'s photos what the edge should serve, when they are not, and writes down for which
/// version they are.
///
/// The listing is not held while the photo store is asked: it is looked at again after, until what was done is what
/// should be. What its markers are is not known meanwhile (0), and nobody else sets them for a [`TURN`]: what one who
/// stopped halfway asked may land late, over what another set since. [`keep`] marks it anew after that.
///
/// # Errors
/// The store refuses a read or a write, the purge queue a send, or the photo store a put or a delete, or it takes too
/// long; or the listing changed each time it was looked at.
pub async fn mark(photos: &Photos, pool: &PgPool, listing_id: Uuid) -> anyhow::Result<()> {
    // The photos that have a marker since what was done here last.
    let mut done: Option<BTreeSet<String>> = None;
    for _ in 0..LOOKS {
        let mut tx = pool.begin().await?;
        let look: Option<(Option<i32>, Option<i32>, bool)> = sqlx::query_as(&format!(
            "SELECT {}, l.photos_marked_version, coalesce(l.photos_marking_until > now(), false) \
             FROM listing.listing l WHERE l.listing_id = $1 FOR UPDATE OF l",
            served_version()
        ))
        .bind(listing_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((served, marked, taken)) = look else {
            return Ok(());
        };
        // Whose turn it is looks again after this change.
        if done.is_none() && (taken || served == marked) {
            return Ok(());
        }
        let there = match marked {
            Some(0) => done,
            // Another marked it meanwhile: which of the two did a photo last is not known.
            _ if done.is_some() => None,
            None => Some(BTreeSet::new()),
            Some(version) => Some(named(&mut tx, listing_id, Some(version)).await?),
        };
        let mut every: Vec<String> = named(&mut tx, listing_id, None)
            .await?
            .into_iter()
            .collect();
        every.retain(|key| photos.marker_key(key).is_some());
        let shown = shown_photos(&mut tx, Some(&every)).await?;
        let (show, hide): (Vec<String>, Vec<String>) = every
            .into_iter()
            .filter(|key| {
                let has = there.as_ref().map(|there| there.contains(key));
                has != Some(shown.contains(key))
            })
            .partition(|key| shown.contains(key));
        let settled = show.is_empty() && hide.is_empty();
        sqlx::query(
            "UPDATE listing.listing SET photos_marked_version = $2, \
             photos_marking_until = now() + make_interval(secs => $3) WHERE listing_id = $1",
        )
        .bind(listing_id)
        .bind(if settled { served } else { Some(0) })
        .bind((!settled).then_some(TURN.as_secs_f64()))
        .execute(&mut *tx)
        .await?;
        commit_so_far(tx).await?;
        if settled {
            return Ok(());
        }
        tokio::time::timeout(ASKING, photos.set_markers(&show, &hide))
            .await
            .context("the photo store took too long")??;
        done = Some(shown);
    }
    bail!("the listing changed each time its photos were marked")
}

/// [`mark`] right after a write of `listing_id`. A failure is logged, not answered: the write stands, and [`keep`]
/// marks it again.
pub async fn mark_one(state: &AppState, listing_id: Uuid) {
    let (Some(photos), pool) = (state.photos.clone(), state.pool.clone()) else {
        return;
    };
    // Apart from the request: it ends what it began though who asked goes away.
    let marks = tokio::spawn(async move { mark(&photos, &pool, listing_id).await });
    if let Err(error) = marks.await.unwrap_or_else(|gone| Err(gone.into())) {
        tracing::error!(%listing_id, error = format!("{error:#}"), "the photos were not marked");
    }
}

const MARKS: Round = Round {
    name: "listing.photo_marks",
    every: Duration::from_mins(1),
    late: Duration::from_mins(30),
};

/// Every minute, [`mark`]s the listings whose photos are not marked as they are seen now.
///
/// They are what a write failed to mark, and those of an office that stopped or opened again, which no write tells. In no
/// order, so one that fails keeps no other waiting; a round with one is not done.
pub async fn keep(photos: Arc<Photos>, pool: PgPool) {
    let again = || async {
        let waiting: Vec<Uuid> = sqlx::query_scalar(&format!(
            "SELECT l.listing_id FROM listing.listing l WHERE l.photos_marked_version IS DISTINCT FROM ({}) \
             ORDER BY random() LIMIT 500",
            served_version()
        ))
        .fetch_all(&pool)
        .await?;
        let mut failed = 0;
        for listing_id in waiting {
            if let Err(error) = mark(&photos, &pool, listing_id).await {
                failed += 1;
                tracing::warn!(%listing_id, error = format!("{error:#}"), "the photos were not marked");
            }
        }
        ensure!(
            failed == 0,
            "the photos of {failed} listings were not marked"
        );
        Ok(None)
    };
    MARKS.run(pool.clone(), again).await;
}

/// What opens the display sizes of `photo` at the parcel edge until `ends`, in Unix seconds, signed with `key` (the R2
/// connections contract's `parcel_media.marked`).
fn pass(key: &str, ends: i64, photo: &str) -> anyhow::Result<String> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes())?;
    mac.update(format!("{ends}/{photo}").as_bytes());
    Ok(format!("{ends}.{:x}", mac.finalize().into_bytes()))
}

/// Passes to the first `most` photos of `fields`, none when it has none: how one who sees a listing the edge serves to
/// no one sees its photos.
///
/// # Errors
/// What they are signed with cannot be had.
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
    let signed_with = photos.pass_key().await.map_err(Problem::unavailable)?;
    let (now, life) = (Utc::now(), i64::from(photos.rules.url_seconds));
    // One end for a whole `life`, so a screen opened again asks for the address its browser still holds.
    let ends = (now.timestamp() / life + 2) * life;
    let items = keys
        .into_iter()
        .map(|key| {
            Ok(SignedPhoto {
                key: key.to_owned(),
                pass: pass(signed_with, ends, key)?,
                url: None,
            })
        })
        .collect::<anyhow::Result<_>>()?;
    Ok(Some(SignedPhotos {
        items,
        expires_at: now + TimeDelta::seconds(life),
    }))
}

/// Says too where each of `photos` opens as it was put, for staff who check the listing.
///
/// # Errors
/// The photo store's keys cannot be had.
pub async fn with_files(state: &AppState, photos: &mut SignedPhotos) -> Answer<()> {
    let store = store(state)?;
    for photo in &mut photos.items {
        let url = store
            .storage
            .signed_get_address(&photo.key, store.rules.url_seconds.into())
            .await;
        photo.url = Some(url.map_err(|error| failed("signing a photo", error))?);
    }
    Ok(())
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
    if !counted(&state.pool, caller.member_id.as_uuid(), upload_id, most).await? {
        return Err(Reason::TooManyPhotos(most).into());
    }
    let expires = Duration::from_secs(photos.rules.url_seconds.into());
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
    .bind(caller.member_id.as_uuid())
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
    // Not when it is asked for: anyone may name a hash, and its bytes in the store are what say they have the file. And
    // before the copy: whatever fails here, a row tells the erasure run of the file. One that run is deleting is no one's
    // until it is gone.
    let named = sqlx::query(
        "UPDATE listing.photo_upload SET photo = $2 \
         WHERE upload_id = $1 AND NOT EXISTS (SELECT FROM listing.photo_to_delete WHERE photo = $2)",
    )
    .bind(upload_id)
    .bind(&key)
    .execute(&state.pool)
    .await?;
    if named.rows_affected() == 0 {
        return Err(Reason::PhotoLeaving.into());
    }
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

    #[test]
    fn a_pass_is_the_one_the_parcel_edge_opens() -> anyhow::Result<()> {
        // The gateway's tests open the photo with this one (services/foundation-by-pnu-gateway/test/media.test.ts).
        let photo = format!("media/listing-photo/sha256/{}.jpg", "a".repeat(64));
        assert_eq!(
            pass(&"a1".repeat(32), 4_102_444_800, &photo)?,
            "4102444800.6529e2b2f78e2254016c1f8f3de679d0b8ea85a0331cf7af183f72349eb8da8c"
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
