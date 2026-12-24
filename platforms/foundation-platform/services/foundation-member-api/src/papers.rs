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
//! or deleted is nowhere. The numbers' first digits are sealed with the member's own key.

pub mod numbers;
pub mod open;

use std::{sync::Arc, time::Duration};

use anyhow::Context as _;
use async_trait::async_trait;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::certificate::{Line, TextReader};
use crate::vault::Vault;
use crate::AppState;
use open::Opener;

/// Where in the bucket a paper is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Area {
    /// As it was uploaded, until it is painted: the bucket's lifecycle deletes what is left a day later.
    Arriving,
    /// Its pages, until staff paint them.
    Waiting,
    /// Its painted pages.
    Kept,
}

impl Area {
    /// Every area.
    pub const ALL: [Self; 3] = [Self::Arriving, Self::Waiting, Self::Kept];

    /// Its folder.
    const fn folder(self) -> &'static str {
        match self {
            Self::Arriving => "arriving/",
            Self::Waiting => "waiting/",
            Self::Kept => "kept/",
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
        member_id: Uuid,
        name: &str,
        body: Vec<u8>,
    ) -> anyhow::Result<()>;
    /// `name` of `member_id` in `area`, if it is there.
    async fn get(&self, area: Area, member_id: Uuid, name: &str)
        -> anyhow::Result<Option<Vec<u8>>>;
    /// Deletes the paper `name` of `member_id` from `area`, every page of it, or with none all their papers; what is gone
    /// already is a success.
    async fn delete(&self, area: Area, member_id: Uuid, name: Option<&str>) -> anyhow::Result<()>;
    /// A link that opens `name` of `member_id` in `area` for `lasts`.
    async fn view_url(
        &self,
        area: Area,
        member_id: Uuid,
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

    fn key(&self, area: Area, member_id: Uuid, name: &str) -> String {
        format!("{}{}{member_id}/{name}", self.prefix, area.folder())
    }
}

#[async_trait]
impl PaperStore for S3Papers {
    async fn put(
        &self,
        area: Area,
        member_id: Uuid,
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
        member_id: Uuid,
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

    async fn delete(&self, area: Area, member_id: Uuid, name: Option<&str>) -> anyhow::Result<()> {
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
        member_id: Uuid,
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

/// Why a paper waits for staff (`member.paper_masking.waits_for`).
pub mod waits {
    /// The reader did not take a page, found no text, or did not answer for [`super::READ_FOR`].
    pub const UNREAD: &str = "unread";
    /// A number still reads after every covering, or one was covered in the wrong place.
    pub const SHOWN: &str = "still_shown";
    /// The paper should show a number and none was read, or one may be a person's or a corporation's.
    pub const UNSURE: &str = "unsure";
}

/// A paper painted.
#[derive(Debug, Default)]
pub struct Masked {
    /// Its pages as they are kept.
    pub pages: Vec<Vec<u8>>,
    /// What was read before the painting, page by page, each painted number's last six digits masked.
    pub lines: Vec<Line>,
    /// The first seven digits of each number painted.
    pub fronts: Vec<String>,
    /// Why it waits for staff, if it does ([`waits`]).
    pub waits_for: Option<&'static str>,
    /// Whether it was never sent to the reader, the day's reading being used up.
    pub held: bool,
}

impl Masked {
    /// `pages` as they came, left to staff; `held`: never sent to the reader.
    pub(crate) fn unread(pages: Vec<Vec<u8>>, held: bool) -> Self {
        Self {
            pages,
            waits_for: Some(waits::UNREAD),
            held,
            ..Self::default()
        }
    }
}

/// How often a page is painted and read again before it is left to staff.
const ROUNDS: usize = 3;
/// How long a paper is tried with the reader before it is left to staff.
const READ_FOR: Duration = Duration::from_hours(1);
/// How long a paper waits for a day whose reading is used up: less than the day the bucket keeps what arrived.
const HELD_FOR: Duration = Duration::from_hours(20);
/// How long a paper may take to open apart from a request.
const OPENS_WITHIN: Duration = Duration::from_secs(300);
/// How often papers that arrived are looked for.
const MASK_EVERY: Duration = Duration::from_secs(5);
/// How long after a paper failed the next pass comes.
const TRY_AGAIN: Duration = Duration::from_secs(60);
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
}

/// The name of page `page` (from 1) of the paper `name`.
pub(crate) fn page_name(name: &str, page: usize) -> String {
    format!("{name}/{page}.jpg")
}

impl Papers {
    /// `pages` read and painted. `names_someone`: the paper always shows a number (a seal certificate).
    ///
    /// # Errors
    /// The reader does not answer.
    pub async fn mask(&self, pages: Vec<Vec<u8>>, names_someone: bool) -> anyhow::Result<Masked> {
        let mut paper = Masked::default();
        let (mut numbers, mut refused) = (0, false);
        let (mut left, mut unsure) = (None, false);
        for (at, page) in (1_u32..).zip(pages) {
            let Some(mut lines) = self.reader.lines(&page).await? else {
                refused = true;
                paper.pages.push(page);
                continue;
            };
            let size = size(&page)?;
            let read = numbers::look(&lines, size);
            for line in &mut lines {
                line.page = at;
                line.text = numbers::masked(&line.text, &read);
            }
            paper.lines.append(&mut lines);
            numbers += read.masked + read.whole.len() + read.doubtful.len();
            unsure |= read.unsure || !read.doubtful.is_empty();
            let (page, fronts, why) = self.cover(page, size, read.whole).await?;
            paper.pages.push(page);
            paper.fronts.extend(fronts);
            left = left.or(why);
        }
        paper.waits_for = if refused || paper.lines.is_empty() {
            Some(waits::UNREAD)
        } else if left.is_some() {
            left
        } else if unsure || (names_someone && numbers == 0) {
            Some(waits::UNSURE)
        } else {
            None
        };
        Ok(paper)
    }

    /// `page` with the numbers `found` on it painted, read again until none reads: the page, the first digits of each, and
    /// why it is left to staff, if it is ([`waits`]).
    async fn cover(
        &self,
        mut page: Vec<u8>,
        size: (f32, f32),
        mut found: Vec<numbers::Found>,
    ) -> anyhow::Result<(Vec<u8>, Vec<String>, Option<&'static str>)> {
        if found.is_empty() {
            return Ok((page, Vec::new(), None));
        }
        let mut painted: Vec<numbers::Found> = Vec::new();
        let (mut lines, mut doubtful) = (Vec::new(), false);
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
            let Some(read) = self.reader.lines(&page).await? else {
                let fronts = painted.into_iter().map(|number| number.front).collect();
                return Ok((page, fronts, Some(waits::SHOWN)));
            };
            lines = read;
            let again = numbers::look(&lines, size);
            // Read otherwise than before, what is left of a number may pass for a corporation's.
            doubtful |= !again.doubtful.is_empty();
            found = again.whole;
            if found.is_empty() {
                break;
            }
        }
        let hidden = found.is_empty()
            && painted
                .iter()
                .all(|number| numbers::still_dated(&lines, size, number));
        let why = if hidden {
            doubtful.then_some(waits::UNSURE)
        } else {
            Some(waits::SHOWN)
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
    pub async fn keep(&self, member_id: Uuid, name: &str, paper: &Masked) -> anyhow::Result<()> {
        let area = area(paper.waits_for.is_some());
        for (at, page) in (1..).zip(&paper.pages) {
            self.store
                .put(area, member_id, &page_name(name, at), page.clone())
                .await?;
        }
        Ok(())
    }

    /// What staff see of `member_id`'s paper `name` whose masking is `masking`: `pages`, a link to each, until
    /// `url_expires_at`, and `masking` (`running` while it has none, `waiting` for staff, `done`).
    ///
    /// # Errors
    /// A link cannot be signed.
    pub async fn shown(
        &self,
        member_id: Uuid,
        name: &str,
        masking: Option<(i16, bool)>,
        card: &mut Value,
    ) -> anyhow::Result<()> {
        let (pages, url_expires_at) = self.links(member_id, name, masking).await?;
        card["pages"] = json!(pages);
        card["url_expires_at"] = json!(url_expires_at);
        card["masking"] = json!(match masking {
            None => "running",
            Some((_, true)) => "waiting",
            Some((_, false)) => "done",
        });
        Ok(())
    }

    /// A link to each page of `member_id`'s paper `name` whose masking is `masking`, and until when they open.
    ///
    /// # Errors
    /// A link cannot be signed.
    pub async fn links(
        &self,
        member_id: Uuid,
        name: &str,
        masking: Option<(i16, bool)>,
    ) -> anyhow::Result<(Vec<String>, chrono::DateTime<chrono::Utc>)> {
        let mut pages = Vec::new();
        if let Some((count, waiting)) = masking {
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
const fn area(waiting: bool) -> Area {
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

/// Which paper a masking is of.
#[derive(Debug, Clone, Copy)]
pub enum PaperId {
    /// `member.broker_document`.
    Document(Uuid),
    /// `member.business_certificate`.
    Certificate(Uuid),
}

/// The newest masking of the paper `column` (`d.document_id`) names, as (pages, whether it waits for staff): joined
/// into a read of papers.
#[must_use]
pub fn newest(of: &str, column: &str) -> String {
    format!(
        "LEFT JOIN LATERAL (SELECT k.pages, k.waits_for FROM member.paper_masking k WHERE k.{of} = {column} \
         ORDER BY k.masked_at DESC, k.masking_id DESC LIMIT 1) k ON true"
    )
}

/// Whether the paper `column` names is not painted yet: the service has not come to it, or it waits for staff.
#[must_use]
pub fn unpainted(of: &str, column: &str) -> String {
    format!(
        "(SELECT k.waits_for IS NOT NULL FROM member.paper_masking k WHERE k.{of} = {column} \
          ORDER BY k.masked_at DESC, k.masking_id DESC LIMIT 1) IS DISTINCT FROM false"
    )
}

/// How many pages a day reads (`x-member.papers`).
#[derive(Debug, Clone, Copy)]
pub struct DaysReading {
    /// Every member's together: a page is paid for whoever sent it.
    pub all: i64,
    /// One member's, so none of them alone uses up the others'.
    pub each: i64,
}

/// Whether the last day read as much as it may, of `member_id`'s papers or of everyone's.
///
/// Asked before each reading; from four fifths of everyone's on, it alarms. The papers read at the same moment may each go past it once.
///
/// # Errors
/// The store cannot be read.
pub async fn reading_is_spent(
    pool: &sqlx::PgPool,
    member_id: Uuid,
    DaysReading { all: most, each }: DaysReading,
) -> sqlx::Result<bool> {
    let (read, theirs): (i64, i64) = sqlx::query_as(
        "SELECT coalesce(sum(k.pages), 0), \
                coalesce(sum(k.pages) FILTER (WHERE coalesce(d.member_id, c.member_id) = $1), 0) \
         FROM member.paper_masking k LEFT JOIN member.broker_document d USING (document_id) \
         LEFT JOIN member.business_certificate c ON c.certificate_id = k.certificate_id \
         WHERE k.staff_subject IS NULL AND NOT k.held AND k.masked_at > now() - interval '1 day'",
    )
    .bind(member_id)
    .fetch_one(pool)
    .await?;
    if read < most && read * 5 >= most * 4 {
        tracing::error!(read, most, "the day's reading of papers is nearly used up");
    }
    Ok(read >= most || theirs >= each)
}

/// Records what came of `member_id`'s paper `id`, its numbers' first digits (`paper.fronts`) sealed as `sealed`; nothing
/// when it was recorded before.
///
/// # Errors
/// The store refuses the write.
pub async fn record(
    tx: &mut sqlx::PgConnection,
    id: PaperId,
    paper: &Masked,
    sealed: Option<Vec<u8>>,
) -> anyhow::Result<bool> {
    let (document, certificate) = match id {
        PaperId::Document(id) => (Some(id), None),
        PaperId::Certificate(id) => (None, Some(id)),
    };
    let done = sqlx::query(
        "INSERT INTO member.paper_masking \
         (masking_id, document_id, certificate_id, pages, numbers, waits_for, held) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(document)
    .bind(certificate)
    .bind(i16::try_from(paper.pages.len())?)
    .bind(sealed)
    .bind(paper.waits_for)
    .bind(paper.held)
    .execute(tx)
    .await?;
    Ok(done.rows_affected() > 0)
}

/// The first digits of `paper`'s numbers sealed to `member_id`'s paper `id`; none when it shows none.
///
/// # Errors
/// The vault does not seal.
pub async fn seal(
    vault: &dyn Vault,
    member_id: Uuid,
    id: Uuid,
    paper: &Masked,
) -> anyhow::Result<Option<Vec<u8>>> {
    if paper.fronts.is_empty() {
        return Ok(None);
    }
    let fronts = paper.fronts.join(",");
    Ok(Some(
        vault.seal(member_id, "paper_numbers", id, &fronts).await?,
    ))
}

/// Paints the papers that arrived every [`MASK_EVERY`] while the service runs; one that fails is tried again
/// [`TRY_AGAIN`] later, since the pages it read before it failed are paid for again.
pub async fn mask_arrived(state: AppState) {
    let mut every = tokio::time::interval(MASK_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        match mask_waiting(&state).await {
            Ok(true) => {}
            Ok(false) => tokio::time::sleep(TRY_AGAIN).await,
            Err(error) => {
                tracing::warn!(error = format!("{error:#}"), "arrived papers were not read");
            }
        }
    }
}

/// A document that arrived and is not painted: its id, member, kind, name and when it was uploaded.
type Arrived = (Uuid, Uuid, String, String, chrono::DateTime<chrono::Utc>);

/// Paints each uploaded document that has no masking yet, the oldest first: whether none failed.
///
/// # Errors
/// The store does not say which they are.
pub async fn mask_waiting(state: &AppState) -> anyhow::Result<bool> {
    let arrived: Vec<Arrived> = sqlx::query_as(
        "SELECT d.document_id, d.member_id, d.document_type, d.object_key, d.recorded_at FROM member.broker_document d \
         JOIN member.member_current v ON v.member_id = d.member_id AND v.left_at IS NULL \
         WHERE NOT EXISTS (SELECT FROM member.paper_masking k WHERE k.document_id = d.document_id) \
         ORDER BY d.recorded_at, d.document_id",
    )
    .fetch_all(&state.pool)
    .await?;
    let mut every = true;
    for document in &arrived {
        let document_id = document.0;
        if let Err(error) = mask_document(state, document).await {
            every = false;
            tracing::warn!(%document_id, error = format!("{error:#}"), "a paper is not painted yet");
        }
    }
    Ok(every)
}

async fn mask_document(state: &AppState, arrived: &Arrived) -> anyhow::Result<()> {
    let papers = &state.papers;
    let (document_id, member_id, kind, name, recorded_at) = arrived;
    let waited = (chrono::Utc::now() - *recorded_at)
        .to_std()
        .unwrap_or_default();
    // A pass after the day has room again reads it; one as old as the bucket keeps what arrived is staff's to paint.
    let spent = reading_is_spent(&state.pool, *member_id, state.queries.days_reading).await?;
    if spent && waited < HELD_FOR {
        return Ok(());
    }
    let most = state.queries.document_pages;
    let opened = match papers.store.get(Area::Arriving, *member_id, name).await? {
        Some(file) => papers.opener.open(&file, most, OPENS_WITHIN).await?,
        None => None,
    };
    // It does not open: no page of it is kept, and staff see that there is none.
    let Some(pages) = opened.map(|opened| opened.pages) else {
        return kept(state, arrived, &Masked::default()).await;
    };
    if spent {
        return kept(state, arrived, &Masked::unread(pages, true)).await;
    }
    let read = async {
        let paper = papers.mask(pages.clone(), kind == SEAL_CERTIFICATE).await?;
        kept(state, arrived, &paper).await
    };
    match read.await {
        // Whatever step fails, no paper is read, and paid for, without end.
        Err(error) if waited > READ_FOR => {
            tracing::warn!(%document_id, error = format!("{error:#}"), "a paper is left to staff");
            kept(state, arrived, &Masked::unread(pages, false)).await
        }
        done => done,
    }
}

/// Keeps `paper`, what became of the document that `arrived`, and deletes the file that was uploaded.
async fn kept(
    state: &AppState,
    (document_id, member_id, kind, name, _): &Arrived,
    paper: &Masked,
) -> anyhow::Result<()> {
    let papers = &state.papers;
    papers.keep(*member_id, name, paper).await?;
    let sealed = seal(&*state.vault, *member_id, *document_id, paper).await?;
    let deed = if kind == crate::title_deed::KIND {
        Some(crate::title_deed::reading(&*state.vault, paper).await?)
    } else {
        None
    };
    let mut tx = state.pool.begin().await?;
    if record(&mut tx, PaperId::Document(*document_id), paper, sealed).await? {
        if let Some(deed) = deed {
            crate::title_deed::record(&mut tx, *document_id, deed).await?;
        }
    }
    tx.commit().await?;
    // It is painted and written down: no failure from here on has it read again, or kept as it arrived.
    if let Err(error) = papers
        .store
        .delete(Area::Arriving, *member_id, Some(name))
        .await
    {
        tracing::warn!(%document_id, error = format!("{error:#}"), "an uploaded paper is left for the bucket to delete");
    }
    Ok(())
}

/// The document that always shows whose it is.
const SEAL_CERTIFICATE: &str = "seal_certificate";
