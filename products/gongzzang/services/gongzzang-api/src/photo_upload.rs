use std::time::Duration;

use async_trait::async_trait;
use aws_sdk_s3::presigning::PresigningConfig;
use aws_sdk_s3::Client as S3Client;
use serde::Serialize;
use shared_kernel::media::{MediaFormat, Sha256Hex, LISTING_PHOTO_MAX_BYTES};
use thiserror::Error;

use crate::settings::Settings;

const LISTING_PHOTO_UPLOAD_EXPIRES: Duration = Duration::from_mins(15);

#[derive(Debug, Clone)]
pub struct ListingPhotoUploadConfig {
    pub account_id: String,
    pub access_key: String,
    pub secret_key: String,
    pub bucket: String,
}

#[derive(Debug, Error)]
pub enum ListingPhotoUploadConfigError {
    #[error("env {0} not set")]
    MissingEnv(&'static str),
    #[error("env {0} empty")]
    EmptyEnv(&'static str),
}

impl ListingPhotoUploadConfig {
    pub fn from_env() -> Result<Self, ListingPhotoUploadConfigError> {
        let settings = Settings::from_env();
        Ok(Self {
            account_id: require_setting(
                settings.listing_photo_r2_account_id,
                "LISTING_PHOTO_R2_ACCOUNT_ID",
            )?,
            access_key: require_setting(
                settings.listing_photo_r2_access_key,
                "LISTING_PHOTO_R2_ACCESS_KEY",
            )?,
            secret_key: require_setting(
                settings.listing_photo_r2_secret_key,
                "LISTING_PHOTO_R2_SECRET_KEY",
            )?,
            bucket: require_setting(settings.listing_photo_r2_bucket, "LISTING_PHOTO_R2_BUCKET")?,
        })
    }

    #[must_use]
    pub fn s3_client(&self) -> S3Client {
        gongzzang_r2_object_storage::client(
            &gongzzang_r2_object_storage::R2Account {
                account_id: self.account_id.clone(),
                access_key: self.access_key.clone(),
                secret_key: self.secret_key.clone(),
            },
            gongzzang_r2_object_storage::ClientProfile {
                app_name: "api-listing-photo-upload",
                sdk_attempts: 1,
                attempt_timeout: Duration::from_secs(15),
            },
        )
    }
}

fn require_setting(
    value: Option<String>,
    name: &'static str,
) -> Result<String, ListingPhotoUploadConfigError> {
    match value {
        Some(v) if v.trim().is_empty() => Err(ListingPhotoUploadConfigError::EmptyEnv(name)),
        Some(v) => Ok(v),
        None => Err(ListingPhotoUploadConfigError::MissingEnv(name)),
    }
}

#[derive(Debug, Clone)]
pub struct PhotoUploadUrlRequest {
    pub r2_key: String,
    pub content_type: MediaFormat,
    /// The sha256 the client declared for a content-addressed upload (root ADR-0427): the PUT is
    /// signed with `x-amz-checksum-sha256`, so the store refuses bytes that are not those.
    pub content_sha256: Option<Sha256Hex>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UploadHeader {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoUploadUrl {
    pub url: String,
    pub required_headers: Vec<UploadHeader>,
}

#[derive(Debug, Error)]
pub enum PhotoUploadUrlError {
    #[error("listing photo upload storage is not configured")]
    Disabled,
    #[error("listing photo upload presigning config: {0}")]
    PresigningConfig(String),
    #[error("listing photo upload presign failed: {0}")]
    Presign(String),
}

#[async_trait]
pub trait ListingPhotoUploadUrlIssuer: Send + Sync {
    async fn issue_upload_url(
        &self,
        request: PhotoUploadUrlRequest,
    ) -> Result<PhotoUploadUrl, PhotoUploadUrlError>;
}

#[derive(Debug, Clone)]
pub struct PhotoDownloadUrlRequest {
    pub r2_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoDownloadUrl {
    pub url: String,
}

#[derive(Debug, Error)]
pub enum PhotoDownloadUrlError {
    #[error("listing photo download storage is not configured")]
    Disabled,
    #[error("listing photo download presigning config: {0}")]
    PresigningConfig(String),
    #[error("listing photo download presign failed: {0}")]
    Presign(String),
}

#[async_trait]
pub trait ListingPhotoDownloadUrlIssuer: Send + Sync {
    async fn issue_download_url(
        &self,
        request: PhotoDownloadUrlRequest,
    ) -> Result<PhotoDownloadUrl, PhotoDownloadUrlError>;
}

#[derive(Debug, Default)]
pub struct DisabledListingPhotoDownloadUrlIssuer;

#[async_trait]
impl ListingPhotoDownloadUrlIssuer for DisabledListingPhotoDownloadUrlIssuer {
    async fn issue_download_url(
        &self,
        _request: PhotoDownloadUrlRequest,
    ) -> Result<PhotoDownloadUrl, PhotoDownloadUrlError> {
        Err(PhotoDownloadUrlError::Disabled)
    }
}

#[derive(Debug, Clone)]
pub struct PhotoObjectVerifyRequest {
    pub r2_key: String,
    pub expected_content_type: MediaFormat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoObjectMetadata {
    pub file_size_bytes: i64,
    pub content_type: MediaFormat,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PhotoObjectVerifyError {
    #[error("listing photo upload storage is not configured")]
    Disabled,
    #[error("listing photo object not found")]
    NotFound,
    #[error("listing photo object content-length missing")]
    MissingContentLength,
    #[error("listing photo object content-length must be > 0 (got {actual})")]
    InvalidContentLength { actual: i64 },
    #[error("listing photo object is {actual} bytes, over the {max} byte cap")]
    TooLarge { actual: i64, max: u64 },
    #[error("listing photo object content-type missing")]
    MissingContentType,
    #[error("listing photo object content-type mismatch: expected {expected}, got {actual}")]
    ContentTypeMismatch {
        expected: MediaFormat,
        actual: String,
    },
    #[error("listing photo object HEAD failed: {0}")]
    Head(String),
}

#[async_trait]
pub trait ListingPhotoObjectVerifier: Send + Sync {
    async fn verify_uploaded_object(
        &self,
        request: PhotoObjectVerifyRequest,
    ) -> Result<PhotoObjectMetadata, PhotoObjectVerifyError>;
}

#[derive(Debug, Default)]
pub struct DisabledListingPhotoObjectVerifier;

#[async_trait]
impl ListingPhotoObjectVerifier for DisabledListingPhotoObjectVerifier {
    async fn verify_uploaded_object(
        &self,
        _request: PhotoObjectVerifyRequest,
    ) -> Result<PhotoObjectMetadata, PhotoObjectVerifyError> {
        Err(PhotoObjectVerifyError::Disabled)
    }
}

#[derive(Debug, Default)]
pub struct DisabledListingPhotoUploadUrlIssuer;

#[async_trait]
impl ListingPhotoUploadUrlIssuer for DisabledListingPhotoUploadUrlIssuer {
    async fn issue_upload_url(
        &self,
        _request: PhotoUploadUrlRequest,
    ) -> Result<PhotoUploadUrl, PhotoUploadUrlError> {
        Err(PhotoUploadUrlError::Disabled)
    }
}

#[derive(Debug, Clone)]
pub struct R2ListingPhotoUploadUrlIssuer {
    client: S3Client,
    bucket: String,
    expires_in: Duration,
}

#[derive(Debug, Clone)]
pub struct R2ListingPhotoDownloadUrlIssuer {
    client: S3Client,
    bucket: String,
    expires_in: Duration,
}

impl R2ListingPhotoDownloadUrlIssuer {
    #[must_use]
    pub fn new(config: ListingPhotoUploadConfig) -> Self {
        Self {
            client: config.s3_client(),
            bucket: config.bucket,
            expires_in: LISTING_PHOTO_UPLOAD_EXPIRES,
        }
    }
}

#[derive(Debug, Clone)]
pub struct R2ListingPhotoObjectVerifier {
    client: S3Client,
    bucket: String,
}

impl R2ListingPhotoObjectVerifier {
    #[must_use]
    pub fn new(config: ListingPhotoUploadConfig) -> Self {
        Self {
            client: config.s3_client(),
            bucket: config.bucket,
        }
    }
}

impl R2ListingPhotoUploadUrlIssuer {
    #[must_use]
    pub fn new(config: ListingPhotoUploadConfig) -> Self {
        Self {
            client: config.s3_client(),
            bucket: config.bucket,
            expires_in: LISTING_PHOTO_UPLOAD_EXPIRES,
        }
    }
}

#[async_trait]
impl ListingPhotoUploadUrlIssuer for R2ListingPhotoUploadUrlIssuer {
    async fn issue_upload_url(
        &self,
        request: PhotoUploadUrlRequest,
    ) -> Result<PhotoUploadUrl, PhotoUploadUrlError> {
        let presigning_config = PresigningConfig::expires_in(self.expires_in)
            .map_err(|error| PhotoUploadUrlError::PresigningConfig(error.to_string()))?;
        let presigned = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(&request.r2_key)
            .content_type(request.content_type.content_type())
            .set_checksum_sha256(request.content_sha256.as_ref().map(sha256_base64))
            .presigned(presigning_config)
            .await
            .map_err(|error| PhotoUploadUrlError::Presign(error.to_string()))?;
        let mut required_headers = presigned
            .headers()
            .map(|(name, value)| UploadHeader {
                name: name.to_owned(),
                value: value.to_owned(),
            })
            .collect::<Vec<_>>();
        required_headers.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(PhotoUploadUrl {
            url: presigned.uri().to_owned(),
            required_headers,
        })
    }
}

#[async_trait]
impl ListingPhotoDownloadUrlIssuer for R2ListingPhotoDownloadUrlIssuer {
    async fn issue_download_url(
        &self,
        request: PhotoDownloadUrlRequest,
    ) -> Result<PhotoDownloadUrl, PhotoDownloadUrlError> {
        let presigning_config = PresigningConfig::expires_in(self.expires_in)
            .map_err(|error| PhotoDownloadUrlError::PresigningConfig(error.to_string()))?;
        let presigned = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(&request.r2_key)
            .presigned(presigning_config)
            .await
            .map_err(|error| PhotoDownloadUrlError::Presign(error.to_string()))?;
        Ok(PhotoDownloadUrl {
            url: presigned.uri().to_owned(),
        })
    }
}

#[async_trait]
impl ListingPhotoObjectVerifier for R2ListingPhotoObjectVerifier {
    async fn verify_uploaded_object(
        &self,
        request: PhotoObjectVerifyRequest,
    ) -> Result<PhotoObjectMetadata, PhotoObjectVerifyError> {
        let output =
            self.client
                .head_object()
                .bucket(&self.bucket)
                .key(&request.r2_key)
                .send()
                .await
                .map_err(|error| {
                    if error.as_service_error().is_some_and(
                        aws_sdk_s3::operation::head_object::HeadObjectError::is_not_found,
                    ) {
                        return PhotoObjectVerifyError::NotFound;
                    }
                    PhotoObjectVerifyError::Head(format!(
                        "{}",
                        aws_sdk_s3::error::DisplayErrorContext(&error)
                    ))
                })?;

        verified_object_metadata_from_head(
            request.expected_content_type,
            output.content_length(),
            output.content_type(),
        )
    }
}

fn verified_object_metadata_from_head(
    expected_content_type: MediaFormat,
    content_length: Option<i64>,
    content_type: Option<&str>,
) -> Result<PhotoObjectMetadata, PhotoObjectVerifyError> {
    let file_size_bytes = content_length.ok_or(PhotoObjectVerifyError::MissingContentLength)?;
    if file_size_bytes <= 0 {
        return Err(PhotoObjectVerifyError::InvalidContentLength {
            actual: file_size_bytes,
        });
    }
    if u64::try_from(file_size_bytes).is_ok_and(|size| size > LISTING_PHOTO_MAX_BYTES) {
        return Err(PhotoObjectVerifyError::TooLarge {
            actual: file_size_bytes,
            max: LISTING_PHOTO_MAX_BYTES,
        });
    }
    let actual_content_type = content_type.ok_or(PhotoObjectVerifyError::MissingContentType)?;
    let actual = MediaFormat::from_content_type(actual_content_type).ok_or_else(|| {
        PhotoObjectVerifyError::ContentTypeMismatch {
            expected: expected_content_type,
            actual: actual_content_type.to_owned(),
        }
    })?;
    if actual != expected_content_type {
        return Err(PhotoObjectVerifyError::ContentTypeMismatch {
            expected: expected_content_type,
            actual: actual_content_type.to_owned(),
        });
    }
    Ok(PhotoObjectMetadata {
        file_size_bytes,
        content_type: actual,
    })
}

/// The `x-amz-checksum-sha256` value: the digest's 32 bytes in base64.
fn sha256_base64(hash: &Sha256Hex) -> String {
    let bytes = hash
        .as_str()
        .as_bytes()
        .chunks(2)
        .filter_map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        })
        .collect::<Vec<u8>>();
    aws_smithy_types::base64::encode(bytes)
}

#[cfg(test)]
mod tests;
