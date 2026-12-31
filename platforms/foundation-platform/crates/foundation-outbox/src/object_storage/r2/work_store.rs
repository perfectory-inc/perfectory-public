//! The platform's work store (contract `collect.work_store`): an S3 bucket in the account's Region where a run hands
//! its intermediate files from one step to the next (a Silver export's parts to its commit), and where what the doors in
//! that Region read is kept (the by-PNU documents, the data API's files).
//!
//! Every byte an AWS task writes to R2 leaves AWS as internet egress (2026-12-01..11: 373 GB of `work/` handoffs,
//! measured on R2's own analytics), and a handoff is read back by the same run, so it never had to leave. The work
//! store is in the tasks' Region and reached through the VPC's S3 gateway endpoint (infra/aws work.tf): no egress,
//! no NAT, and the handoffs expire by the bucket's lifecycle. A lane reaches only the prefixes its contract declares
//! (its run role's policy, infra/aws collect.tf).
//!
//! The client is this crate's S3 adapter with AWS's own defaults: the Region's endpoint, virtual-hosted addressing and
//! the SDK's default credential chain, which in a task is the task role's (no key in the environment).

use aws_config::default_provider::credentials::DefaultCredentialsChain;
use aws_credential_types::provider::SharedCredentialsProvider;
use aws_sdk_s3::{
    config::{retry::RetryConfig, BehaviorVersion, Region},
    primitives::{ByteStream, Length},
    types::{CompletedMultipartUpload, CompletedPart},
    Client,
};
use foundation_shared_kernel::settings;
use std::path::Path;
use tokio::io::AsyncWriteExt as _;

use crate::errors::PublishError;

use super::{
    namespace, read_retry, request_timeouts, R2KeyNamespace, R2ObjectStorage, R2_FIRST_BYTE_TIMEOUT,
};

/// The work store's bucket (`collect_lane` sets it for a lane with a place in it).
pub const WORK_BUCKET_ENV: &str = foundation_shared_kernel::settings::names::WORK_BUCKET;
/// The work store's Region.
pub const WORK_REGION_ENV: &str = foundation_shared_kernel::settings::names::WORK_REGION;

/// Where the work store is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkStoreSettings {
    /// The bucket.
    pub bucket: String,
    /// The bucket's Region, the tasks' own.
    pub region: String,
}

impl WorkStoreSettings {
    /// The work store the environment names.
    ///
    /// # Errors
    ///
    /// Returns `PublishError` when either setting is missing or blank.
    pub fn from_env() -> Result<Self, PublishError> {
        let read = |name: &str| {
            settings::one(name)
                .map_err(|error| PublishError::Infrastructure(format!("{name}: {error}")))?
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| {
                    PublishError::Infrastructure(format!(
                        "{name} is not set: the lane has no place in the work store (contract collect.work_store)"
                    ))
                })
        };
        Ok(Self {
            bucket: read(WORK_BUCKET_ENV)?,
            region: read(WORK_REGION_ENV)?,
        })
    }

    /// `s3://<bucket>/<key>`: the URL a `DuckDB` stage reads or writes a handoff object by.
    #[must_use]
    pub fn url(&self, key: &str) -> String {
        format!("s3://{}/{}", self.bucket, key.trim_start_matches('/'))
    }
}

/// An object of the work store, open for reading.
#[derive(Debug)]
pub struct OpenObject {
    /// Its length.
    pub bytes: u64,
    /// What its writer said it holds.
    pub content_type: String,
    /// What it holds, as it arrives.
    pub body: ByteStream,
}

/// The credentials of the role this process runs as: the SDK's default chain, which in a task is its task role's.
/// Nothing is kept: each asking asks the task's credential address.
pub async fn task_role_credentials(region: &str) -> SharedCredentialsProvider {
    SharedCredentialsProvider::new(
        DefaultCredentialsChain::builder()
            .region(Region::new(region.to_owned()))
            .build()
            .await,
    )
}

impl R2ObjectStorage {
    /// The work store's client: the same adapter, on AWS S3 in `settings.region` with the default credential chain
    /// (which renews a task role's credentials itself), held to the environment's key namespace.
    ///
    /// # Errors
    ///
    /// Returns `PublishError` when the key namespace setting is unusable.
    pub async fn work_store(settings: &WorkStoreSettings) -> Result<Self, PublishError> {
        let key_namespace = R2KeyNamespace::from_env()?;
        let config = aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new(settings.region.clone()))
            .credentials_provider(task_role_credentials(&settings.region).await)
            .retry_config(RetryConfig::standard().with_max_attempts(8))
            .timeout_config(request_timeouts(Some(R2_FIRST_BYTE_TIMEOUT)))
            .interceptor(namespace::R2NamespaceInterceptor::new(
                key_namespace,
                settings.bucket.clone(),
            ))
            .build();
        Ok(Self {
            client: Client::from_conf(config),
            bucket_name: settings.bucket.clone(),
            namespace: key_namespace,
            read_policy: read_retry::R2ReadPolicy::ADR_0102,
        })
    }

    /// Uploads the file at `path` as `key` and returns its bytes.
    ///
    /// Past one part of [`FILE_PART_BYTES`] it is S3's own multipart upload, read from the file part by
    /// part. A failed part aborts the upload, so no part outlives it.
    ///
    /// # Errors
    ///
    /// Returns `PublishError` when the file cannot be read or S3 refuses a request.
    pub async fn put_file(&self, key: &str, path: &Path) -> Result<u64, PublishError> {
        let failed = |what: &str, error: &dyn std::fmt::Display| {
            PublishError::Infrastructure(format!("{what} {key} in the work store: {error}"))
        };
        let bytes = tokio::fs::metadata(path)
            .await
            .map_err(|error| failed("cannot read the file of", &error))?
            .len();
        if bytes <= FILE_PART_BYTES {
            let body = ByteStream::from_path(path)
                .await
                .map_err(|error| failed("cannot read the file of", &error))?;
            self.client
                .put_object()
                .bucket(&self.bucket_name)
                .key(key)
                .body(body)
                .send()
                .await
                .map_err(|error| {
                    failed("cannot put", &aws_sdk_s3::error::DisplayErrorContext(error))
                })?;
            return Ok(bytes);
        }
        let upload = self
            .client
            .create_multipart_upload()
            .bucket(&self.bucket_name)
            .key(key)
            .send()
            .await
            .map_err(|error| {
                failed(
                    "cannot start the upload of",
                    &aws_sdk_s3::error::DisplayErrorContext(error),
                )
            })?;
        let id = upload
            .upload_id()
            .ok_or_else(|| failed("no upload id for", &"S3 answered none"))?
            .to_owned();
        let parts = self.put_parts(key, &id, path, bytes).await;
        let completed = match parts {
            Ok(parts) => self
                .client
                .complete_multipart_upload()
                .bucket(&self.bucket_name)
                .key(key)
                .upload_id(&id)
                .multipart_upload(
                    CompletedMultipartUpload::builder()
                        .set_parts(Some(parts))
                        .build(),
                )
                .send()
                .await
                .map(|_| ())
                .map_err(|error| {
                    failed(
                        "cannot complete the upload of",
                        &aws_sdk_s3::error::DisplayErrorContext(error),
                    )
                }),
            Err(error) => Err(error),
        };
        if completed.is_err() {
            let _ = self
                .client
                .abort_multipart_upload()
                .bucket(&self.bucket_name)
                .key(key)
                .upload_id(&id)
                .send()
                .await;
        }
        completed.map(|()| bytes)
    }

    async fn put_parts(
        &self,
        key: &str,
        id: &str,
        path: &Path,
        bytes: u64,
    ) -> Result<Vec<CompletedPart>, PublishError> {
        let failed = |what: &str, error: &dyn std::fmt::Display| {
            PublishError::Infrastructure(format!("{what} {key} in the work store: {error}"))
        };
        let mut parts = Vec::new();
        let mut offset = 0;
        while offset < bytes {
            let length = FILE_PART_BYTES.min(bytes - offset);
            let number = i32::try_from(parts.len() + 1)
                .map_err(|error| failed("too many parts for", &error))?;
            let body = ByteStream::read_from()
                .path(path)
                .offset(offset)
                .length(Length::Exact(length))
                .build()
                .await
                .map_err(|error| failed("cannot read a part of", &error))?;
            let part = self
                .client
                .upload_part()
                .bucket(&self.bucket_name)
                .key(key)
                .upload_id(id)
                .part_number(number)
                .body(body)
                .send()
                .await
                .map_err(|error| {
                    failed(
                        "cannot upload a part of",
                        &aws_sdk_s3::error::DisplayErrorContext(error),
                    )
                })?;
            parts.push(
                CompletedPart::builder()
                    .part_number(number)
                    .set_e_tag(part.e_tag().map(str::to_owned))
                    .build(),
            );
            offset += length;
        }
        Ok(parts)
    }

    /// Opens `key` for reading as it arrives (an object can pass the task's memory).
    ///
    /// # Errors
    ///
    /// Returns `PublishError` when S3 refuses the read or says no length.
    pub async fn open_object(&self, key: &str) -> Result<OpenObject, PublishError> {
        let failed = |error: &dyn std::fmt::Display| {
            PublishError::Infrastructure(format!("cannot get {key} from the work store: {error}"))
        };
        let answer = self
            .client
            .get_object()
            .bucket(&self.bucket_name)
            .key(key)
            .send()
            .await
            .map_err(|error| failed(&aws_sdk_s3::error::DisplayErrorContext(error)))?;
        Ok(OpenObject {
            bytes: answer
                .content_length()
                .and_then(|bytes| u64::try_from(bytes).ok())
                .ok_or_else(|| failed(&"S3 said no length"))?,
            content_type: answer
                .content_type()
                .unwrap_or("application/octet-stream")
                .to_owned(),
            body: answer.body,
        })
    }

    /// Downloads `key` into a new file at `path`, streamed (an object can pass the task's memory),
    /// and returns its bytes.
    ///
    /// # Errors
    ///
    /// Returns `PublishError` when S3 refuses the read, the stream breaks, or the file cannot be
    /// written.
    pub async fn get_file(&self, key: &str, path: &Path) -> Result<u64, PublishError> {
        let failed = |what: &str, error: &dyn std::fmt::Display| {
            PublishError::Infrastructure(format!("{what} {key} from the work store: {error}"))
        };
        let mut body = self.open_object(key).await?.body;
        let mut file = tokio::fs::File::create(path)
            .await
            .map_err(|error| failed("cannot create the file for", &error))?;
        let mut bytes = 0;
        while let Some(chunk) = body
            .try_next()
            .await
            .map_err(|error| failed("the stream broke reading", &error))?
        {
            file.write_all(&chunk)
                .await
                .map_err(|error| failed("cannot write the file of", &error))?;
            bytes += chunk.len() as u64;
        }
        file.flush()
            .await
            .map_err(|error| failed("cannot write the file of", &error))?;
        Ok(bytes)
    }
}

/// The part size of [`R2ObjectStorage::put_file`].
///
/// S3 takes 5 MiB to 5 GiB a part and 10,000 parts, so a part of 256 MiB carries a file up to
/// 2.5 TiB in requests a retry can repeat.
pub const FILE_PART_BYTES: u64 = 256 * 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handoff_url_is_the_bucket_and_the_key() {
        let store = WorkStoreSettings {
            bucket: "perfectory-platform-work-000000000000".to_owned(),
            region: "ap-northeast-2".to_owned(),
        };
        assert_eq!(
            store.url("work/x/part-0001.parquet"),
            "s3://perfectory-platform-work-000000000000/work/x/part-0001.parquet"
        );
        assert_eq!(
            store.url("/work/x"),
            "s3://perfectory-platform-work-000000000000/work/x"
        );
    }
}
