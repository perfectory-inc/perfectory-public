//! A member's papers: registration certificates, powers of attorney, seal certificates and title deeds.
//!
//! A paper may show a resident registration number (주민등록번호), of which we keep the first seven digits and nothing
//! more (owner 2026-12-23). A member uploads it as it is and is asked nothing: each page is drawn as a picture
//! ([`open`]), read, the last six digits of every number painted over ([`numbers`]) and the picture read again until no
//! number reads. Those pictures are the only copy: what was uploaded is deleted. A paper the reader did not take, that
//! still shows or seems to ask for a number, or whose number may be a corporation's, waits for staff, who paint it
//! themselves.
//!
//! The pictures are in a bucket of their own, without versions and outside every database backup, so a page painted over
//! or deleted is nowhere. What was read of them, the numbers' first digits too, is sealed with the member's own key.

pub mod numbers;
pub mod open;
pub mod personal;
pub mod reader;
pub mod rows;

use std::{sync::Arc, time::Duration};

use anyhow::Context as _;
use async_trait::async_trait;
use foundation_shared_kernel::MemberId;
use serde::Deserialize;
use serde_json::Value;

use crate::document::{MaskingWait, UnreadReason};
use open::{Opener, Page};
use reader::TextReader;
use rows::Row;

/// What a file someone uploads may be (`x-member.paper_upload` and `x-member.photo_upload` of the contract).
#[derive(Debug, Deserialize)]
pub struct Takes {
    /// The media types it may be.
    pub media_types: Vec<String>,
    /// The most bytes it may have.
    pub max_bytes: usize,
}

impl Takes {
    /// What `contract` says of `upload`.
    ///
    /// # Errors
    /// It says nothing of it.
    pub fn of(contract: &Value, upload: &str) -> anyhow::Result<Self> {
        Self::deserialize(&contract["x-member"][upload])
            .with_context(|| format!("config/member.contract.json has no x-member.{upload}"))
    }

    /// The media type `file` is by its first bytes, when it is one of these.
    #[must_use]
    pub fn media_type(&self, file: &[u8]) -> Option<&'static str> {
        let known = if file.starts_with(&[0xFF, 0xD8, 0xFF]) {
            "image/jpeg"
        } else if file.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if file.starts_with(b"%PDF-") {
            "application/pdf"
        } else if file.starts_with(b"RIFF") && file.get(8..12) == Some(&b"WEBP"[..]) {
            "image/webp"
        } else {
            return None;
        };
        self.media_types
            .iter()
            .any(|taken| taken == known)
            .then_some(known)
    }
}

/// Where in the bucket a paper is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Area {
    /// As it was uploaded, until it is painted: the bucket's lifecycle deletes what is left a day later.
    Arriving,
    /// Its pages, until staff paint them.
    Waiting,
    /// Its painted pages.
    Kept,
    /// The photos of a conversation ([`crate::conversation::photo`]), which no one paints.
    Said,
}

impl Area {
    /// Every area.
    pub const ALL: [Self; 4] = [Self::Arriving, Self::Waiting, Self::Kept, Self::Said];

    /// Its folder.
    const fn folder(self) -> &'static str {
        match self {
            Self::Arriving => "arriving/",
            Self::Waiting => "waiting/",
            Self::Kept => "kept/",
            Self::Said => "said/",
        }
    }
}

/// Where papers are kept, each under its member.
#[async_trait]
pub trait PaperStore: Send + Sync {
    /// Keeps `body` as `name` of `member_id` in `area`, over what was there.
    async fn put(
        &self,
        area: Area,
        member_id: MemberId,
        name: &str,
        body: Vec<u8>,
    ) -> anyhow::Result<()>;
    /// `name` of `member_id` in `area`, if it is there.
    async fn get(
        &self,
        area: Area,
        member_id: MemberId,
        name: &str,
    ) -> anyhow::Result<Option<Vec<u8>>>;
    /// Deletes the paper `name` of `member_id` from `area`, every page of it, or with none all their papers; what is gone
    /// already is a success.
    async fn delete(
        &self,
        area: Area,
        member_id: MemberId,
        name: Option<&str>,
    ) -> anyhow::Result<()>;
    /// A link that opens `name` of `member_id` in `area` for `lasts`.
    async fn view_url(
        &self,
        area: Area,
        member_id: MemberId,
        name: &str,
        lasts: Duration,
    ) -> anyhow::Result<String>;
}

/// The papers in S3: `<prefix><area>/<member_id>/<name>`.
pub struct S3Papers {
    client: aws_sdk_s3::Client,
    bucket: String,
    prefix: String,
}

impl S3Papers {
    /// The papers at `url` (`s3://<bucket>/<prefix>/`), with the task's credentials.
    ///
    /// # Errors
    /// `url` is not an S3 prefix.
    pub async fn new(url: &str) -> anyhow::Result<Self> {
        let (client, bucket, prefix) = crate::erasure::s3_at(url, "the members' papers").await?;
        Ok(Self {
            client,
            bucket,
            prefix,
        })
    }

    fn key(&self, area: Area, member_id: MemberId, name: &str) -> String {
        format!("{}{}{member_id}/{name}", self.prefix, area.folder())
    }
}

#[async_trait]
impl PaperStore for S3Papers {
    async fn put(
        &self,
        area: Area,
        member_id: MemberId,
        name: &str,
        body: Vec<u8>,
    ) -> anyhow::Result<()> {
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(self.key(area, member_id, name))
            // A page is a JPEG; what arrived is opened by its own first bytes.
            .content_type("image/jpeg")
            .body(body.into())
            .send()
            .await
            .context("keeping a paper")?;
        Ok(())
    }

    async fn get(
        &self,
        area: Area,
        member_id: MemberId,
        name: &str,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        let sent = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(self.key(area, member_id, name))
            .send()
            .await;
        match sent {
            Ok(object) => Ok(Some(
                object
                    .body
                    .collect()
                    .await
                    .context("reading a paper")?
                    .to_vec(),
            )),
            Err(error)
                if error.as_service_error().is_some_and(
                    aws_sdk_s3::operation::get_object::GetObjectError::is_no_such_key,
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(anyhow::Error::new(error).context("reading a paper")),
        }
    }

    async fn delete(
        &self,
        area: Area,
        member_id: MemberId,
        name: Option<&str>,
    ) -> anyhow::Result<()> {
        // A paper's name ends in its id, so its prefix names it alone.
        let mut listed = self
            .client
            .list_objects_v2()
            .bucket(&self.bucket)
            .prefix(self.key(area, member_id, name.unwrap_or_default()))
            .into_paginator()
            .send();
        while let Some(page) = listed.next().await {
            for object in page.context("listing papers")?.contents() {
                let Some(key) = object.key() else { continue };
                self.client
                    .delete_object()
                    .bucket(&self.bucket)
                    .key(key)
                    .send()
                    .await
                    .context("deleting a paper")?;
            }
        }
        Ok(())
    }

    async fn view_url(
        &self,
        area: Area,
        member_id: MemberId,
        name: &str,
        lasts: Duration,
    ) -> anyhow::Result<String> {
        let presigned = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(self.key(area, member_id, name))
            .response_content_disposition("inline")
            .presigned(aws_sdk_s3::presigning::PresigningConfig::expires_in(lasts)?)
            .await
            .map_err(|error| {
                anyhow::anyhow!("{}", aws_sdk_s3::error::DisplayErrorContext(error))
            })?;
        Ok(presigned.uri().to_owned())
    }
}

/// A paper painted.
#[derive(Debug, Default)]
pub struct Masked {
    /// Its pages as they are kept.
    pub pages: Vec<Vec<u8>>,
    /// The rows read on each page before the painting, each painted number's last six digits masked.
    pub rows: Vec<Vec<Row>>,
    /// The first seven digits of each number painted.
    pub fronts: Vec<String>,
    /// Why it waits for staff, if it does.
    pub waits_for: Option<MaskingWait>,
    /// Why nothing is taken from what was read, if nothing is: no page of it was clear.
    pub unread: Option<UnreadReason>,
    /// A page of it was not clear, or not read at all: what it says may be missing from what was read.
    pub partly_read: bool,
}

/// How often a page is painted and read again before it is left to staff.
const ROUNDS: usize = 3;
/// How long a staff member's link to a page opens it.
const VIEW_FOR: Duration = Duration::from_secs(300);

/// What papers are opened, read and kept with.
pub struct Papers {
    /// Where they are kept.
    pub store: Arc<dyn PaperStore>,
    /// Draws their pages.
    pub opener: Opener,
    /// Reads a page (Textract).
    pub reader: Arc<dyn TextReader>,
    /// The confidence below which a word is blurred (`x-member.certificates.confidence_floor`).
    pub confidence_floor: f32,
}

/// The name of page `page` (from 1) of the paper `name`.
pub(crate) fn page_name(name: &str, page: usize) -> String {
    format!("{name}/{page}.jpg")
}

/// Whether a page of `rows` was clear to the reader: it has words, and fewer than two in five were read below `floor`.
/// Of 66 photos of drawn papers the blurred had 53–78 % below it and the others at most 21 %.
fn is_clear(rows: &[Row], floor: f32) -> bool {
    let words = || rows.iter().flat_map(|row| &row.words);
    let blurred = words()
        .filter(|placed| placed.word.confidence < floor)
        .count();
    let all = words().count();
    blurred * 5 < all * 2
}

impl Papers {
    /// The rows of `page`, read; `None` when the reader refuses it.
    ///
    /// # Errors
    /// The reader does not answer.
    pub async fn rows(&self, page: &[u8]) -> anyhow::Result<Option<Vec<Row>>> {
        let words = self.reader.words(page).await?;
        words
            .map(|words| Ok(rows::rows(words, size(page)?)))
            .transpose()
    }

    /// `pages` read and painted. `names_someone`: the paper always shows a number (a seal certificate).
    ///
    /// # Errors
    /// The reader does not answer.
    pub async fn mask(&self, pages: Vec<Page>, names_someone: bool) -> anyhow::Result<Masked> {
        let mut paper = Masked::default();
        let mut numbers = 0;
        let (mut still_shown, mut unsure) = (false, false);
        let (mut refused, mut clear) = (false, 0);
        for Page { kept, as_sent } in pages {
            // The first reading is of the page as large as it was sent; what is painted, and read again, is the one kept.
            let mut rows = match &as_sent {
                Some(large) => self.rows(large).await?,
                None => None,
            };
            if rows.is_none() {
                rows = self.rows(&kept).await?;
            }
            let Some(mut rows) = rows else {
                refused = true;
                paper.pages.push(kept);
                paper.rows.push(Vec::new());
                continue;
            };
            clear += usize::from(is_clear(&rows, self.confidence_floor));
            let read = numbers::look(&rows);
            numbers::mask(&mut rows, &read);
            paper.rows.push(rows);
            numbers += read.masked + read.whole.len() + read.doubtful.len();
            unsure |= read.unsure || read.missed || !read.doubtful.is_empty();
            let (page, fronts, why) = self.cover(kept, read.whole).await?;
            paper.pages.push(page);
            paper.fronts.extend(fronts);
            still_shown |= why == Some(MaskingWait::StillShown);
            unsure |= why == Some(MaskingWait::Unsure);
        }
        paper.unread = match (clear, refused) {
            (0, true) => Some(UnreadReason::Refused),
            (0, false) => Some(UnreadReason::NoText),
            _ => None,
        };
        paper.partly_read = clear < paper.pages.len();
        // A number that shows first: it is the one reason that sends a paper painted before back to staff. One on a page
        // out of focus may be read as none.
        paper.waits_for = if still_shown {
            Some(MaskingWait::StillShown)
        } else if paper.partly_read || clear == 0 {
            Some(MaskingWait::Unread)
        } else if unsure || (names_someone && numbers == 0) {
            Some(MaskingWait::Unsure)
        } else {
            None
        };
        Ok(paper)
    }

    /// `page` with the numbers `found` on it painted, read again until none reads: the page, the first digits of each, and
    /// why it is left to staff, if it is.
    async fn cover(
        &self,
        mut page: Vec<u8>,
        mut found: Vec<numbers::Found>,
    ) -> anyhow::Result<(Vec<u8>, Vec<String>, Option<MaskingWait>)> {
        if found.is_empty() {
            return Ok((page, Vec::new(), None));
        }
        let mut painted: Vec<numbers::Found> = Vec::new();
        let (mut rows, mut doubtful) = (Vec::new(), false);
        for _ in 0..ROUNDS {
            let shapes: Vec<_> = found
                .iter()
                .flat_map(|number| number.cover.clone())
                .collect();
            painted.append(&mut found);
            page = tokio::task::spawn_blocking(move || {
                let mut pixels = open::pixels(&page)?;
                numbers::paint(&mut pixels, &shapes);
                open::jpeg(&pixels)
            })
            .await??;
            // A page read once and refused now would be refused, and paid for, at every try: staff look at it.
            let Some(read) = self.rows(&page).await? else {
                let fronts = painted.into_iter().map(|number| number.front).collect();
                return Ok((page, fronts, Some(MaskingWait::StillShown)));
            };
            rows = read;
            let again = numbers::look(&rows);
            // Read otherwise than before, what is left of a number may pass for a corporation's.
            doubtful |= again.missed || !again.doubtful.is_empty();
            found = again.whole;
            if found.is_empty() {
                break;
            }
        }
        let hidden = found.is_empty()
            && painted
                .iter()
                .all(|number| numbers::still_dated(&rows, number));
        let why = if hidden {
            doubtful.then_some(MaskingWait::Unsure)
        } else {
            Some(MaskingWait::StillShown)
        };
        let mut fronts: Vec<String> = painted.into_iter().map(|number| number.front).collect();
        fronts.sort();
        fronts.dedup();
        Ok((page, fronts, why))
    }

    /// Keeps the pages of `member_id`'s paper `name`, where staff find them when it waits for them.
    ///
    /// # Errors
    /// A page is not kept.
    pub async fn keep(
        &self,
        member_id: MemberId,
        name: &str,
        paper: &Masked,
    ) -> anyhow::Result<()> {
        let area = area(paper.waits_for.is_some());
        for (at, page) in (1..).zip(&paper.pages) {
            self.store
                .put(area, member_id, &page_name(name, at), page.clone())
                .await?;
        }
        Ok(())
    }

    /// A link to each page of `member_id`'s paper `name` whose masking is `masking`, and until when they open.
    ///
    /// # Errors
    /// A link cannot be signed.
    pub async fn links(
        &self,
        member_id: MemberId,
        name: &str,
        masking: Option<(i16, bool)>,
    ) -> anyhow::Result<(Vec<String>, chrono::DateTime<chrono::Utc>)> {
        let mut pages = Vec::new();
        if let Some((count, waiting)) = masking {
            service_shell::request::met(member_id);
            for at in 1..=usize::try_from(count)? {
                let page = page_name(name, at);
                pages.push(
                    self.store
                        .view_url(area(waiting), member_id, &page, VIEW_FOR)
                        .await?,
                );
            }
        }
        Ok((pages, chrono::Utc::now() + VIEW_FOR))
    }
}

/// Where a paper's pages are.
pub(crate) const fn area(waiting: bool) -> Area {
    if waiting {
        Area::Waiting
    } else {
        Area::Kept
    }
}

/// How wide and high a page is.
#[allow(
    clippy::cast_precision_loss,
    reason = "a page is a few thousand pixels"
)]
fn size(page: &[u8]) -> anyhow::Result<(f32, f32)> {
    let (width, height) =
        foundation_media_originals::dimensions(page).context("a page has no size")?;
    Ok((width as f32, height as f32))
}

#[cfg(test)]
mod tests {
    use super::{Area, Duration, PaperStore, S3Papers, VIEW_FOR};
    use foundation_shared_kernel::MemberId;
    use uuid::Uuid;

    /// S3 refuses the link once its time is over, and one any word of which was changed: the signature is of them all.
    #[tokio::test]
    async fn a_link_opens_one_page_for_five_minutes() -> anyhow::Result<()> {
        let papers = S3Papers {
            client: crate::erasure::synthetic_client(),
            bucket: "synthetic".to_owned(),
            prefix: "papers/".to_owned(),
        };
        assert_eq!(VIEW_FOR, Duration::from_secs(300));
        let member_id = MemberId::new(Uuid::nil());
        let link = papers
            .view_url(Area::Kept, member_id, "documents/one/1.jpg", VIEW_FOR)
            .await?;
        let (page, signed) = link.split_once('?').unwrap_or_default();
        assert!(
            page.ends_with(&format!("papers/kept/{member_id}/documents/one/1.jpg")),
            "{page}"
        );
        let signed: Vec<&str> = signed.split('&').collect();
        assert!(signed.contains(&"X-Amz-Expires=300"), "{signed:?}");
        assert!(
            signed.iter().any(|part| part
                .strip_prefix("X-Amz-Signature=")
                .is_some_and(|mark| mark.len() == 64)),
            "{signed:?}"
        );
        Ok(())
    }
}
