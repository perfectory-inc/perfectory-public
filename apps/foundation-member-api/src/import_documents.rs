//! The old Gongzzang members' document photos.
//!
//! Owner 2026-12-21, `config/gongzzang-member-import.contract.json` documents: each file a member the import made held
//! in the old service is read from the old service's bucket, opened, read and painted as an upload is
//! ([`crate::papers`]) and only then kept, so nothing of it is stored as it was. A business registration becomes a
//! certificate; any other document one of kind `other`, its numbers painted and nothing else of it read.

use std::collections::BTreeMap;

use anyhow::Context as _;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    document::{read, sha256, values::Values, Field, Kind},
    import::{audit, left_members, made_members, skip, Report},
    papers::{Masked, Papers},
    vault::Vault,
};

/// Why the papers from one on were not read: the reader does not answer.
pub(crate) const READER_DOWN: &str = "document:reader_unavailable";

/// How long one may take to open.
const OPENS_WITHIN: std::time::Duration = std::time::Duration::from_secs(300);

/// One file an old user held: whose, what the old service called it (`license` for their own license), and its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldDocument {
    /// The old user.
    pub user_id: Uuid,
    /// The old service's `document_type`, or `license`.
    pub document_type: String,
    /// The old service's `file_key`.
    pub file_key: String,
}

/// Where the old documents are: the bucket prefix, and the folder under it of each kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentFolders {
    /// `s3://<bucket>/<prefix>/` of every document.
    pub url: String,
    /// The business registrations' folder under it.
    pub business_registration: String,
    /// The broker documents' folder under it.
    pub broker: String,
}

impl DocumentFolders {
    /// The contract's `documents`.
    ///
    /// # Errors
    /// The contract names no documents' place.
    pub fn of(contract: &Value) -> anyhow::Result<Self> {
        let named = |key: &str| {
            contract["documents"][key]
                .as_str()
                .map(str::to_owned)
                .with_context(|| format!("the import contract names no documents.{key}"))
        };
        Ok(Self {
            url: named("url")?,
            business_registration: named("business_registration")?,
            broker: named("broker")?,
        })
    }

    /// The names `file_key` may have under the documents' prefix, in order: its own past `documents/`, else its file
    /// name under each kind's folder (a key the old service kept bare).
    #[must_use]
    pub fn candidates(&self, file_key: &str) -> Vec<String> {
        let key = file_key.trim().split(['?', '#']).next().unwrap_or_default();
        match key.split_once("documents/") {
            Some((_, rest)) if !rest.is_empty() => vec![rest.to_owned()],
            _ => {
                let name = key.rsplit('/').next().unwrap_or_default();
                if name.is_empty() {
                    return Vec::new();
                }
                [&self.business_registration, &self.broker]
                    .iter()
                    .map(|folder| format!("{folder}{name}"))
                    .collect()
            }
        }
    }
}

/// Reads the old service's files.
#[async_trait]
pub trait OldFiles: Send + Sync {
    /// The bytes of `key` under the documents' prefix, or none when there is no such file.
    async fn get(&self, key: &str) -> anyhow::Result<Option<Vec<u8>>>;
}

/// The old service's bucket, read with the import task's credentials (the old bucket's policy lets that role read).
pub struct S3OldFiles {
    client: aws_sdk_s3::Client,
    bucket: String,
    prefix: String,
}

impl S3OldFiles {
    /// The documents at `url` (`s3://<bucket>/<prefix>/`).
    ///
    /// # Errors
    /// `url` is not an S3 prefix.
    pub async fn new(url: &str) -> anyhow::Result<Self> {
        let (client, bucket, prefix) =
            crate::erasure::s3_at(url, "the old service's documents").await?;
        Ok(Self {
            client,
            bucket,
            prefix,
        })
    }
}

#[async_trait]
impl OldFiles for S3OldFiles {
    async fn get(&self, key: &str) -> anyhow::Result<Option<Vec<u8>>> {
        match self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(format!("{}{key}", self.prefix))
            .send()
            .await
        {
            Ok(object) => Ok(Some(
                object
                    .body
                    .collect()
                    .await
                    .context("an old document")?
                    .to_vec(),
            )),
            Err(error)
                if error.as_service_error().is_some_and(
                    aws_sdk_s3::operation::get_object::GetObjectError::is_no_such_key,
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(anyhow::Error::new(error).context("an old document")),
        }
    }
}

/// Every file the copy's users held, but for a blank key.
///
/// Their businesses' documents, the documents of a broker office they were its only member of (an office's papers are
/// not copied to every member of it), and their own licenses.
///
/// # Errors
/// The copy cannot be read.
pub async fn read_documents(source: &PgPool) -> anyhow::Result<Vec<OldDocument>> {
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT user_id, coalesce(nullif(btrim(document_type), ''), 'unnamed'), btrim(file_key) FROM ( \
             SELECT o.user_id, d.document_type, d.file_key FROM gz_core.business_office_document d \
                 JOIN gz_core.business_office o ON o.id = d.business_office_id \
             UNION ALL SELECT m.user_id, d.document_type, d.file_key FROM gz_core.broker_office_document d \
                 JOIN gz_core.broker_office_member m ON m.broker_office_id = d.broker_office_id \
                 WHERE (SELECT count(*) FROM gz_core.broker_office_member o WHERE o.broker_office_id = d.broker_office_id) = 1 \
             UNION ALL SELECT m.user_id, 'license', m.license_file_key FROM gz_core.broker_office_member m \
         ) held WHERE user_id IS NOT NULL AND nullif(btrim(file_key), '') IS NOT NULL ORDER BY 1, 3",
    )
    .fetch_all(source)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(user_id, document_type, file_key)| OldDocument {
            user_id,
            document_type,
            file_key,
        })
        .collect())
}

/// The media type `body` is by its first bytes, among the three a certificate may be.
#[must_use]
pub fn media_type(body: &[u8]) -> Option<&'static str> {
    if body.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if body.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if body.starts_with(b"%PDF-") {
        Some("application/pdf")
    } else {
        None
    }
}

/// What the old documents are read, painted and kept with.
pub struct Tools<'a> {
    /// Opens, reads and keeps them.
    pub papers: &'a Papers,
    /// Seals what is read of them.
    pub vault: &'a dyn Vault,
    /// How many pages one may have (`x-member.business_documents.pages`).
    pub pages: usize,
}

/// Keeps each of `documents` a member the import made (and who has not left) held, once.
///
/// Anyone else's, a key with no file, a bare name in both folders, a file of another type, and one that does not open or
/// has too many pages are counted skipped by why. The reader down stops the reading (counted): the next run reads the
/// rest.
///
/// # Errors
/// The old bucket, the papers' bucket or the store cannot be read or written.
pub async fn import_documents(
    pool: &PgPool,
    tools: &Tools<'_>,
    old: &dyn OldFiles,
    folders: &DocumentFolders,
    documents: &[OldDocument],
    report: &mut Report,
) -> anyhow::Result<()> {
    let made = made_members(pool).await?;
    let left = left_members(pool).await?;
    for document in documents {
        let Some(member_id) = made
            .get(&document.user_id)
            .filter(|_| !left.contains(&document.user_id))
            .copied()
        else {
            skip(report, "document:not_a_member");
            continue;
        };
        let mut found = Vec::new();
        for key in folders.candidates(&document.file_key) {
            if let Some(body) = old.get(&key).await? {
                found.push((key, body));
            }
        }
        // A bare name found in both folders could be someone else's file: neither is taken.
        if found.len() > 1 {
            skip(report, "document:ambiguous");
            continue;
        }
        let Some((key, body)) = found.pop() else {
            skip(report, "document:no_file");
            continue;
        };
        let Some(media_type) = media_type(&body) else {
            skip(report, "document:unsupported_type");
            continue;
        };
        let kind = if key.starts_with(&folders.business_registration) {
            Kind::BusinessCertificate
        } else {
            Kind::Other
        };
        let file = File {
            media_type,
            sha256: sha256(&body),
            bytes: i32::try_from(body.len()).context("a document past i32")?,
            old_kind: (kind == Kind::Other).then_some(document.document_type.as_str()),
        };
        if held(pool, member_id, kind, &file.sha256).await? {
            continue;
        }
        let opened = tools.papers.opener.open(&body, tools.pages, OPENS_WITHIN);
        let Some(opened) = opened.await? else {
            skip(report, "document:unreadable");
            continue;
        };
        if opened.count > tools.pages {
            skip(report, "document:too_many_pages");
            continue;
        }
        let paper = match tools.papers.mask(opened.pages, false).await {
            Ok(paper) => paper,
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "an imported document was not read"
                );
                skip(report, READER_DOWN);
                break;
            }
        };
        let values = read::values(kind, &paper);
        keep(pool, tools, member_id, kind, &file, &paper, &values).await?;
        report.documents += 1;
        report.numbers_painted += u64::from(!paper.fronts.is_empty());
        report.waiting_for_staff += u64::from(paper.waits_for.is_some());
        if kind == Kind::BusinessCertificate {
            report.certificates.count(&values);
        }
    }
    Ok(())
}

/// An old file as it is kept.
struct File<'a> {
    media_type: &'static str,
    sha256: String,
    bytes: i32,
    /// What the old service called one that is no certificate.
    old_kind: Option<&'a str>,
}

/// Whether `member_id` holds the file `sha256` as `kind` already.
async fn held(pool: &PgPool, member_id: Uuid, kind: Kind, sha256: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.document WHERE member_id = $1 AND kind = $2 AND sha256 = $3)",
    )
    .bind(member_id)
    .bind(kind)
    .bind(sha256)
    .fetch_one(pool)
    .await
}

/// Keeps `paper`, painted from the old `file`, as `member_id`'s paper of `kind`, with its `values`.
async fn keep(
    pool: &PgPool,
    tools: &Tools<'_>,
    member_id: Uuid,
    kind: Kind,
    file: &File<'_>,
    paper: &Masked,
    values: &Values,
) -> anyhow::Result<()> {
    let (document_id, reading_id) = (Uuid::now_v7(), Uuid::now_v7());
    let object = format!("documents/{document_id}");
    // The pages first: pages not kept leave no row; pages whose row then fails go with their member's erasure.
    tools.papers.keep(member_id, &object, paper).await?;
    let sealed = if values.values.is_empty() {
        None
    } else {
        Some(values.seal(tools.vault, member_id, reading_id).await?)
    };
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO member.document (document_id, member_id, kind, old_kind, source, object_key, sha256, media_type, \
                bytes, stored_at) VALUES ($1, $2, $3, $4, 'import', $5, $6, $7, $8, now())",
    )
    .bind(document_id)
    .bind(member_id)
    .bind(kind)
    .bind(file.old_kind)
    .bind(&object)
    .bind(&file.sha256)
    .bind(file.media_type)
    .bind(file.bytes)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO member.document_reading (reading_id, document_id, done_by, started_at, finished_at, pages, \
                unread_fields, unread_reason, waits_for, rules, read_values) \
         VALUES ($1, $2, 'machine', now(), now(), $3, $4, $5, $6, $7, $8)",
    )
    .bind(reading_id)
    .bind(document_id)
    .bind(i16::try_from(paper.pages.len())?)
    .bind(read::unread_fields(kind, values))
    .bind(paper.unread)
    .bind(paper.waits_for)
    .bind(&*read::RULES)
    .bind(sealed)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        member_id,
        "create",
        &json!({ "document_id": document_id, "kind": kind }),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// What reading the old Gongzzang's certificates came to: counts alone.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct ImportedReading {
    /// Certificates read.
    pub read: u64,
    /// Of them, those whose 등록번호 was read.
    pub registration_number: u64,
    /// Those whose 개업연월일 was read.
    pub opened_on: u64,
    /// Those whose 대표자 was read.
    pub name: u64,
    /// Business memberships that are the tax office's by them (`verified_through` nts).
    pub verified: u64,
    /// Why a certificate, or a business without one, left its membership the import's.
    pub not_verified: BTreeMap<String, u64>,
}

impl ImportedReading {
    /// Counts what one certificate's reading says.
    fn count(&mut self, values: &Values) {
        let has = |field| u64::from(values.of(field).next().is_some());
        self.read += 1;
        self.registration_number += has(Field::RegistrationNumber);
        self.opened_on += has(Field::OpenedOn);
        self.name += has(Field::Representative);
    }

    /// Counts a business the certificates did not bear out, by why.
    pub(crate) fn not(&mut self, why: &str) {
        *self.not_verified.entry(why.to_owned()).or_default() += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::{media_type, DocumentFolders};

    fn folders() -> DocumentFolders {
        DocumentFolders {
            url: "s3://old/documents/".to_owned(),
            business_registration: "business-registration/".to_owned(),
            broker: "broker-license/".to_owned(),
        }
    }

    #[test]
    fn a_key_is_read_past_documents_or_tried_in_each_folder() {
        let folders = folders();
        assert_eq!(
            folders.candidates("documents/broker-license/a.pdf"),
            ["broker-license/a.pdf"]
        );
        assert_eq!(
            folders.candidates(" https://old.example/documents/business-registration/b.png?x=1 "),
            ["business-registration/b.png"]
        );
        assert_eq!(
            folders.candidates("c.jpg"),
            ["business-registration/c.jpg", "broker-license/c.jpg"]
        );
        assert!(folders.candidates("documents/").is_empty());
        assert!(folders.candidates("dir/").is_empty());
    }

    #[test]
    fn a_files_type_is_its_first_bytes() {
        assert_eq!(media_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(media_type(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(media_type(b"%PDF-1.7"), Some("application/pdf"));
        assert_eq!(media_type(b"RIFF....WEBP"), None);
        assert_eq!(media_type(b"<html>"), None);
    }
}
