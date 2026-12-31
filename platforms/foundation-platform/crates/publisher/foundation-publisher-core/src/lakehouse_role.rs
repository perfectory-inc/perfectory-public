//! The lakehouse on AWS Glue: every catalog request signed, and every table file opened, with the short credentials of
//! the role the task runs as. The run holds no key of its own.
//!
//! iceberg-catalog-rest 0.11.0 signs nothing itself. Its next release does, from these same properties
//! (apache/iceberg-rust `SigV4AuthManager`, merged 2026-12): then [`RoleSession`] goes, and [`TaskRole`] stays.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use async_trait::async_trait;
use aws_credential_types::{
    provider::{error::CredentialsError, ProvideCredentials, SharedCredentialsProvider},
    Credentials,
};
use aws_sigv4::{
    http_request::{sign, SignableBody, SignableRequest, SigningSettings},
    sign::v4,
};
use iceberg::io::{FileIO, FileIOBuilder, StorageFactory};
use iceberg_catalog_rest::{AuthSession, HttpRequest};
use iceberg_storage_opendal::{
    AwsCredential, CustomAwsCredentialLoader, OpenDalStorageFactory, ProvideCredential,
};
use reqwest::header::{HeaderName, HeaderValue};
use tokio::sync::{Mutex, OnceCell};

/// The service a request to Glue's catalog is signed for.
const GLUE: &str = "glue";
const SIGNED: &str = "rest.sigv4-enabled";
const SIGNING_NAME: &str = "rest.signing-name";
const SIGNING_REGION: &str = "rest.signing-region";

/// Iceberg's own properties of Glue's catalog in `region`: its requests signed, its files in that Region.
pub(crate) fn properties(region: &str) -> [(String, String); 4] {
    [
        (SIGNED, "true"),
        (SIGNING_NAME, GLUE),
        (SIGNING_REGION, region),
        (iceberg::io::CLIENT_REGION, region),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
}

/// What opens a catalog's files: `role`, or without one the storage keys among the catalog's properties and the
/// credential it vends.
pub(crate) fn storage(role: Option<&TaskRole>) -> Arc<dyn StorageFactory> {
    Arc::new(OpenDalStorageFactory::S3 {
        customized_credential_load: role.cloned().map(CustomAwsCredentialLoader::new),
    })
}

/// The files of Glue's tables in `region`, opened by the task's role.
pub(crate) async fn files(region: &str) -> FileIO {
    FileIOBuilder::new(storage(Some(&TaskRole::of_process(region).await)))
        .with_props(properties(region))
        .build()
}

/// How long before they expire credentials are asked for again.
const RENEW_BEFORE_EXPIRY: Duration = Duration::from_secs(300);

/// The credentials of the role the task runs as, kept until shortly before they expire.
///
/// iceberg-storage-opendal signs each file it opens with a signer of its own, and the SDK's chain keeps nothing: a lane
/// of thousands of files would ask the task's credential address once a file, and that address refuses such a rate.
#[derive(Clone, Debug)]
pub(crate) struct TaskRole {
    asked: SharedCredentialsProvider,
    held: Arc<Mutex<Option<Credentials>>>,
}

impl TaskRole {
    /// The process's one, whichever catalog and however many it opens.
    async fn of_process(region: &str) -> Self {
        static PROCESS: OnceCell<TaskRole> = OnceCell::const_new();
        PROCESS
            .get_or_init(|| async {
                Self::asking(foundation_outbox::object_storage::task_role_credentials(region).await)
            })
            .await
            .clone()
    }

    fn asking(asked: SharedCredentialsProvider) -> Self {
        Self {
            asked,
            held: Arc::default(),
        }
    }

    async fn credentials(&self) -> Result<Credentials, CredentialsError> {
        // The lock is held while they are asked for: the process's other calls wait and take the same.
        let mut held = self.held.lock().await;
        let now = SystemTime::now();
        if let Some(kept) = held
            .as_ref()
            .filter(|kept| lasts(kept, now + RENEW_BEFORE_EXPIRY))
        {
            return Ok(kept.clone());
        }
        match self.asked.provide_credentials().await {
            Ok(given) => Ok(held.insert(given).clone()),
            // Not given now: the ones held go on while they last, and the next call asks again.
            Err(refused) => held.clone().filter(|kept| lasts(kept, now)).ok_or(refused),
        }
    }
}

fn lasts(credentials: &Credentials, until: SystemTime) -> bool {
    credentials.expiry().is_none_or(|expiry| until < expiry)
}

impl ProvideCredential for TaskRole {
    type Credential = AwsCredential;

    async fn provide_credential(
        &self,
        _: &reqsign_core::Context,
    ) -> reqsign_core::Result<Option<AwsCredential>> {
        let given = self.credentials().await.map_err(|refused| {
            reqsign_core::Error::unexpected("the task's role gave no credentials")
                .with_source(refused)
                .set_retryable(true)
        })?;
        let expires_in = given
            .expiry()
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .and_then(|since| i64::try_from(since.as_secs()).ok())
            .map(reqsign_core::time::Timestamp::from_second)
            .transpose()?;
        Ok(Some(AwsCredential {
            access_key_id: given.access_key_id().to_owned(),
            secret_access_key: given.secret_access_key().to_owned(),
            session_token: given.session_token().map(str::to_owned),
            expires_in,
        }))
    }
}

/// A catalog session that signs each request with the task's role (AWS Signature Version 4).
#[derive(Clone, Debug)]
pub(crate) struct RoleSession {
    pub(crate) role: TaskRole,
    region: String,
    service: String,
}

impl RoleSession {
    /// The session `properties` ask for ([`properties`]); `None` when they ask for no signature.
    ///
    /// # Errors
    /// Names the property a signed catalog lacks.
    pub(crate) async fn asked_by(
        properties: &HashMap<String, String>,
    ) -> anyhow::Result<Option<Self>> {
        if properties.get(SIGNED).map(String::as_str) != Some("true") {
            return Ok(None);
        }
        let named = |name: &str| {
            let value = properties.get(name).cloned();
            value.with_context(|| format!("a signed catalog needs {name}"))
        };
        let (region, service) = (named(SIGNING_REGION)?, named(SIGNING_NAME)?);
        Ok(Some(Self {
            role: TaskRole::of_process(&region).await,
            region,
            service,
        }))
    }

    /// The headers that sign the whole of `request` at `at`: its method, address, headers and body.
    fn signature(
        &self,
        credentials: Credentials,
        at: SystemTime,
        request: &HttpRequest,
    ) -> anyhow::Result<Vec<(HeaderName, HeaderValue)>> {
        let body = request.body();
        let body = body.as_bytes().context("a streamed body is not signed")?;
        let identity = credentials.into();
        let params = v4::SigningParams::builder()
            .identity(&identity)
            .region(&self.region)
            .name(&self.service)
            .time(at)
            .settings(SigningSettings::default())
            .build()?
            .into();
        let headers = request
            .headers()
            .iter()
            .filter_map(|(name, value)| Some((name.as_str(), value.to_str().ok()?)));
        let request = SignableRequest::new(
            request.method().as_str(),
            request.url_str(),
            headers,
            SignableBody::Bytes(body),
        )?;
        let (signed, _) = sign(request, &params)?.into_parts();
        let (headers, _) = signed.into_parts();
        headers
            .into_iter()
            .map(|header| {
                let mut value = HeaderValue::from_str(header.value())?;
                value.set_sensitive(header.sensitive());
                Ok((HeaderName::try_from(header.name())?, value))
            })
            .collect()
    }
}

#[async_trait]
impl AuthSession for RoleSession {
    async fn authenticate(&self, request: &mut HttpRequest) -> iceberg::Result<()> {
        let unsigned = |error: anyhow::Error| {
            iceberg::Error::new(
                iceberg::ErrorKind::Unexpected,
                "a request to the catalog was not signed",
            )
            .with_source(error)
        };
        let credentials = self
            .role
            .credentials()
            .await
            .map_err(|refused| unsigned(refused.into()))?;
        let signature = self
            .signature(credentials, SystemTime::now(), request)
            .map_err(unsigned)?;
        for (name, value) in signature {
            request.headers_mut().insert(name, value);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests;
