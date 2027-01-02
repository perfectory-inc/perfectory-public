//! A board of posts, newest first, each a page of its own with files: a post is read once, and again when its listed row
//! changes or when it was not read whole.
//!
//! What was read is told by the lines Bronze holds ([`told`]), so nothing else keeps it. Every read is a line, a failed one
//! too, and the lines land as they come (`bronze_line_objects`): a run cut short loses only its last minutes. A file is
//! stored once by its content, whatever it is but a page in its place, and the line names it by hash.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, PoisonError},
};

use anyhow::{bail, ensure, Context as _};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use foundation_publisher_core::provider_outcome::is_stop;
use foundation_shared_kernel::ObjectKeyPrefix;
use serde_json::{json, Value as JsonValue};
use sha2::{Digest as _, Sha256};

use crate::{
    bronze::Bronze,
    bronze_line_objects::JsonLinesWriter,
    data_go_kr::kst_date,
    http::Http,
    media_store::{store_spooled_received, MediaStore, Stored},
    received::Rule,
    seen::Seen,
    sources::onbid,
    spec::{Extent, Posts, Walked},
};

/// How many posts in a row may fail before the site is taken not to answer.
const FAILURES: usize = 5;

/// One provider's board.
#[async_trait]
pub trait Board: Send + Sync {
    /// Page `number` of the list, from 1.
    async fn page(&self, number: u32, http: &Http) -> anyhow::Result<Page>;

    /// What asking for one listed post came to.
    async fn post(&self, listed: &Listed, http: &Http) -> anyhow::Result<Post>;

    /// The line Bronze keeps of one read.
    fn line(&self, read: Read<'_>) -> JsonValue;
}

/// A post as its list states it.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    /// The provider's own id of it.
    pub id: String,
    pub row: JsonValue,
}

/// One page of a list.
#[derive(Debug, Default, PartialEq)]
pub struct Page {
    pub rows: Vec<Listed>,
    /// How many posts the provider says the whole list holds.
    pub total: Option<u64>,
    /// No page follows this one.
    pub last: bool,
    /// The answer as served, for a list that is kept.
    pub served: Option<String>,
}

/// What asking for one post came to.
#[derive(Debug, PartialEq)]
pub enum Post {
    /// The answer as served, and the files it names.
    Found { body: JsonValue, files: Vec<File> },
    /// The provider says there is no such post, with this status.
    Gone(u16),
    /// An answer that is no post.
    Unread { body: JsonValue, why: String },
}

/// A file a post names.
#[derive(Debug, PartialEq)]
pub struct File {
    /// What its line says of it before it is asked.
    pub said: JsonValue,
    /// Where it is; none when the post names no file to ask for.
    pub url: Option<String>,
    /// The provider marks it taken down: it is not asked.
    pub withdrawn: bool,
}

impl File {
    /// A file in the lines of [`envelope`].
    #[must_use]
    pub fn named(
        title: Option<String>,
        id: Option<String>,
        size: Option<i64>,
        url: Option<String>,
    ) -> Self {
        Self {
            said: json!({
                "file_sequence": null,
                "file_title": title,
                "provider_file_id": id,
                "provider_file_size": size,
                "source_url": url,
            }),
            url,
            withdrawn: false,
        }
    }
}

/// How one read ended. The first two settle the post.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Read,
    Gone,
    /// A file did not come for a reason a later run can get past.
    Incomplete,
    Failed,
}

impl Outcome {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Gone => "gone",
            Self::Incomplete => "incomplete",
            Self::Failed => "failed",
        }
    }
}

/// One post as it was read.
#[derive(Debug)]
pub struct Read<'a> {
    pub listed: &'a Listed,
    /// What its listed row was then ([`print`]).
    pub print: &'a str,
    pub requested_at: DateTime<Utc>,
    pub status: Option<u16>,
    pub outcome: Outcome,
    pub error: Option<String>,
    pub body: JsonValue,
    /// Its files, each with what became of it.
    pub files: Vec<JsonValue>,
}

/// The line of a 분양공고 board named `source`: the same envelope for every provider.
#[must_use]
pub fn envelope(source: &str, read: Read<'_>) -> JsonValue {
    json!({
        "notice_source": source,
        "notice_id": read.listed.id,
        "list_fingerprint": read.print,
        "list_row": read.listed.row,
        "requested_at_utc": read.requested_at.to_rfc3339(),
        "http_status": read.status,
        "read_outcome": read.outcome.name(),
        "error": read.error,
        "body": read.body,
        "attachments": read.files,
    })
}

/// How the files of a board are read.
pub const RULE: Rule = Rule { told, version: 1 };

/// What the lines of one object tell of the posts they read: how the read ended and what the listed row was.
///
/// # Errors
/// A line is no read of a post.
pub fn told(
    _: &Seen,
    lines: &mut dyn Iterator<Item = anyhow::Result<JsonValue>>,
) -> anyhow::Result<BTreeMap<String, String>> {
    lines
        .map(|line| {
            let line = line?;
            let id = match (&line["notice_id"], &line["notice_sequence"]) {
                (JsonValue::String(id), _) => id.clone(),
                (_, JsonValue::Number(id)) => id.to_string(),
                _ => bail!("a line names no post"),
            };
            let outcome = line["read_outcome"]
                .as_str()
                .with_context(|| format!("the read of {id} says no outcome"))?;
            let print = line["list_fingerprint"].as_str().unwrap_or_default();
            Ok((id, given(outcome, print)))
        })
        .collect()
}

/// What a post says in [`Seen`].
fn given(outcome: &str, print: &str) -> String {
    format!("{outcome} {print}")
}

/// Whether a post read so is read again only when it is listed otherwise.
fn is_settled(outcome: &str) -> bool {
    [Outcome::Read.name(), Outcome::Gone.name()].contains(&outcome)
}

/// Whether a listed post is asked: never read, listed otherwise than when it was read, or not settled on an earlier day.
fn owed(seen: &Seen, id: &str, print: &str, at: DateTime<Utc>) -> bool {
    let last = seen.get(id).and_then(|given| given.split_once(' '));
    let (Some((outcome, before)), Some(when)) = (last, seen.when(id)) else {
        return true;
    };
    before != print || (!is_settled(outcome) && kst_date(when) < kst_date(at))
}

/// What tells one version of a listed row from another: the hash of the `fields` the provider changes with the post, in
/// that order. A list without such fields never changes a post.
#[must_use]
pub fn print(row: &JsonValue, fields: &[String]) -> String {
    if fields.is_empty() {
        return String::new();
    }
    let values = fields.iter().map(|field| row[field.as_str()].clone());
    let values = JsonValue::Array(values.collect()).to_string();
    format!("{:x}", Sha256::digest(values))
}

/// Reads every owed post of `board` into `out`, and keeps the answers of its list in `lists`. What was read lands also when
/// the walk fails.
///
/// # Errors
/// A page of the list does not come, the provider stops the collector, the site does not answer, or the ledger or the
/// store refuses.
pub async fn walk(
    board: &dyn Board,
    posts: &Posts,
    http: &Http,
    out: &mut Bronze<'_>,
    lists: Option<&mut Bronze<'_>>,
) -> anyhow::Result<()> {
    let files = Files {
        http,
        store: out.media.context("source.yaml says no media")?,
        prefix: onbid::media_prefix()?,
        became: Mutex::default(),
    };
    let mut writer = out.lines_as_they_come()?;
    let into = Some((&files, &mut writer));
    let walked = pages(board, posts, http, out, lists, into).await;
    let became = files.became.into_inner();
    println!(
        "{} files: {}",
        out.dataset.slug,
        json!(became.unwrap_or_else(PoisonError::into_inner))
    );
    out.came(&writer.finish().await?);
    walked.map(|_| ())
}

/// How many posts [`walk`] would read now: the same pages of the list are asked, no post is, and nothing lands.
///
/// # Errors
/// A page of the list does not come.
pub async fn count(
    board: &dyn Board,
    posts: &Posts,
    http: &Http,
    out: &Bronze<'_>,
) -> anyhow::Result<usize> {
    pages(board, posts, http, out, None, None).await
}

/// Walks the list and reads each owed post `into` its files and lines, when given. Answers how many were owed.
async fn pages(
    board: &dyn Board,
    posts: &Posts,
    http: &Http,
    out: &Bronze<'_>,
    mut lists: Option<&mut Bronze<'_>>,
    mut into: Option<(&Files<'_>, &mut JsonLinesWriter<'_>)>,
) -> anyhow::Result<usize> {
    let mut known: BTreeSet<String> = out.seen.items().map(|(id, ..)| id.to_owned()).collect();
    let (mut asked, mut in_a_row, mut total) = (BTreeSet::new(), 0, None);
    let mut failed = 0;
    for number in 1_u32.. {
        let page = board
            .page(number, http)
            .await
            .with_context(|| format!("page {number} of the list"))?;
        if number == 1 {
            out.dataset
                .check_rows(Extent::Whole, page.rows.len() as u64)?;
        }
        total = page.total.or(total);
        if let (Some(lists), Some(served)) = (lists.as_deref_mut(), page.served) {
            lists.listing(number, served.into_bytes()).await?;
        }
        let mut owes = false;
        for listed in &page.rows {
            let print = print(&listed.row, &posts.changed_by);
            // A post made meanwhile moves the others over a page's edge.
            if !owed(&out.seen, &listed.id, &print, out.at()) || !asked.insert(listed.id.clone()) {
                continue;
            }
            owes = true;
            known.insert(listed.id.clone());
            let Some((files, writer)) = into.as_mut() else {
                continue;
            };
            let read = read(board, listed, &print, http, files).await?;
            let why = read.error.clone();
            let lost = read.outcome == Outcome::Failed;
            let line = serde_json::to_string(&board.line(read))?;
            writer.push_group(&[line]).await?;
            in_a_row = if lost { in_a_row + 1 } else { 0 };
            failed += usize::from(lost);
            ensure!(
                in_a_row < FAILURES,
                "{in_a_row} posts in a row were not read, the last: {}",
                why.unwrap_or_default()
            );
        }
        let all_known = total.is_none_or(|total| known.len() as u64 >= total);
        if page.last || (posts.walked == Walked::UntilKnown && !owes && all_known) {
            break;
        }
    }
    ensure!(
        failed == 0 || failed < asked.len(),
        "none of the {failed} posts asked was read"
    );
    Ok(asked.len())
}

/// Reads one post and stores its files.
///
/// # Errors
/// The provider stops the collector.
async fn read<'a>(
    board: &dyn Board,
    listed: &'a Listed,
    print: &'a str,
    http: &Http,
    files: &Files<'_>,
) -> anyhow::Result<Read<'a>> {
    let mut read = Read {
        listed,
        print,
        requested_at: Utc::now(),
        status: Some(200),
        outcome: Outcome::Failed,
        error: None,
        body: JsonValue::Null,
        files: Vec::new(),
    };
    match board.post(listed, http).await {
        Ok(Post::Found { body, files: named }) => {
            read.body = body;
            read.outcome = Outcome::Read;
            for (place, file) in named.into_iter().enumerate() {
                let (mut said, became) = files.keep(file).await?;
                said["file_sequence"] = json!(place + 1);
                said["store_outcome"] = json!(became);
                if [FAILED, NO_FILE].contains(&became) {
                    read.outcome = Outcome::Incomplete;
                }
                read.files.push(said);
            }
        }
        Ok(Post::Gone(status)) => {
            read.status = Some(status);
            read.outcome = Outcome::Gone;
        }
        Ok(Post::Unread { body, why }) => {
            read.body = body;
            read.error = Some(why);
        }
        Err(error) if is_stop(&error) => return Err(error),
        Err(error) => {
            read.status = None;
            read.error = Some(format!("{error:#}"));
        }
    }
    Ok(read)
}

/// What became of a file that a later run asks again; every other word but [`NO_FILE`] settles it.
const FAILED: &str = "failed";
/// A page came in its place, a login's or an error's: it is not kept as the file, which is asked again.
const NO_FILE: &str = "no_file";

struct Files<'a> {
    http: &'a Http,
    store: MediaStore<'a>,
    prefix: ObjectKeyPrefix,
    /// What became of the files asked for, by their format, for the run's log.
    became: Mutex<BTreeMap<String, u64>>,
}

impl Files<'_> {
    fn count(&self, became: &str, format: &str) {
        let mut counts = self.became.lock().unwrap_or_else(PoisonError::into_inner);
        *counts.entry(format!("{became} {format}")).or_default() += 1;
    }

    /// What the line says of `file`, and what became of it.
    ///
    /// # Errors
    /// The provider stops the collector.
    async fn keep(&self, file: File) -> anyhow::Result<(JsonValue, &'static str)> {
        let File {
            mut said,
            url,
            withdrawn,
        } = file;
        if withdrawn {
            return Ok((said, "withdrawn"));
        }
        // An answer cannot send the collector to another host.
        let Some(url) = url.filter(|url| self.http.serves(url)) else {
            return Ok((said, "no_reference"));
        };
        said["source_url"] = json!(url);
        let fetched_at = Utc::now();
        let spooled = match self.http.file(&url).await {
            Ok(Ok(spooled)) => spooled,
            Ok(Err(status)) => {
                said["http_status"] = json!(status.as_u16());
                self.count("gone", status.as_str());
                return Ok((said, "gone"));
            }
            Err(error) if is_stop(&error) => return Err(error),
            Err(error) => {
                said["error"] = json!(format!("{error:#}"));
                self.count(FAILED, "to come");
                return Ok((said, FAILED));
            }
        };
        let is_page = spooled.is_no_file();
        said["sha256"] = json!(spooled.sha256.as_str());
        said["media_format"] = json!(spooled.format.extension());
        said["size_bytes"] = json!(spooled.size_bytes);
        said["fetched_at_utc"] = json!(fetched_at.to_rfc3339());
        let became = if is_page && !spooled.attached {
            said["error"] = json!(String::from_utf8_lossy(&spooled.start));
            NO_FILE
        } else {
            match store_spooled_received(&spooled, &self.prefix, self.store).await {
                Ok(Stored::New(_)) => "stored",
                Ok(Stored::Deduplicated(_)) => "deduplicated",
                Ok(Stored::Oversize) => "oversize",
                Ok(Stored::UnknownFormat | Stored::Gone) => FAILED,
                Err(error) => {
                    said["error"] = json!(format!("{error:#}"));
                    FAILED
                }
            }
        };
        let format = spooled.format.extension();
        self.count(became, if is_page { "page" } else { format });
        Ok((said, became))
    }
}

/// The text of `field`; none when it is empty.
#[must_use]
pub fn text(row: &JsonValue, field: &str) -> Option<String> {
    let text = row[field].as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests;
