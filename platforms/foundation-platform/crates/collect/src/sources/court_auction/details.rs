//! 물건상세: what one property answers, its photos stored apart.

use std::collections::BTreeMap;

use anyhow::Context as _;
use futures_util::stream::{self, StreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use tokio::time::Instant;

use super::{
    asking::{body, constant, Asking, Question},
    due::Listed,
    photos::{keep, PhotoStore, Photos},
    Court, PARTS,
};
use crate::{bronze::Bronze, bronze_line_objects::JsonLinesWriter, sources::onbid};

/// How a property is asked, and what its answer is.
#[derive(Clone, Debug, Deserialize)]
pub struct ItemDetail {
    pub dataset_slug: String,
    pub operation: String,
    path: String,
    pace_group: String,
    headers: BTreeMap<String, String>,
    pub request_object: String,
    request_constants: BTreeMap<String, String>,
    /// A field of the request, and the field of a listed row it is taken from.
    pub key_fields: BTreeMap<String, String>,
    pub in_progress_field: String,
    pub in_progress_value: String,
    pub sale_date_field: String,
    pub resale_order_field: String,
    pub status_field: String,
    pub result_pointer: String,
    pub photos: PhotoNames,
    /// Where a photo's base64 is.
    pub photo_file_field: String,
    pub photo_max_bytes: u64,
    /// How many of one answer's photos are stored together.
    pub photos_at_once: usize,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PhotoNames {
    pub list_field: String,
}

impl ItemDetail {
    pub(super) fn body(&self, key: &str) -> JsonValue {
        let asked = self.key_fields.keys().zip(key.split(PARTS));
        let asked = asked.map(|(field, part)| (field.clone(), json!(part)));
        let search = ("srchInfo".to_owned(), json!({}));
        body(
            &self.request_object,
            asked
                .chain(constant(&self.request_constants))
                .chain([search]),
        )
    }
}

/// Whether `result` is one: a site that is asked too much answers in time, and with nothing in it.
pub(super) fn is_said(result: &JsonValue) -> bool {
    result.as_object().is_some_and(|result| !result.is_empty())
}

/// What a run read of the properties; their lines went to Bronze as they came.
#[derive(Debug, Default, Serialize)]
pub struct Details {
    /// How many were due.
    due: usize,
    asked: usize,
    failed: usize,
    photos: Photos,
}

/// One property's answer.
struct Read {
    line: String,
    failed: bool,
    photos: Photos,
}

/// Asks `asked` until `until`, as many together as the pace allows, and lands the lines as they come.
///
/// # Errors
/// The store or the ledger refuses; what was read lands all the same.
pub async fn read(
    court: &Court,
    asking: &Asking<'_>,
    asked: &[Listed],
    out: &mut Bronze<'_>,
    until: Instant,
) -> anyhow::Result<Details> {
    let media = out.media.context("the photos have no store")?;
    let store = PhotoStore::new(onbid::media_prefix()?, media.head);
    let mut lines = out.parts(&court.item_detail.operation)?;
    let read = into(court, asking, asked, &store, &mut lines, until).await;
    out.came(&lines.finish().await?);
    read
}

async fn into(
    court: &Court,
    asking: &Asking<'_>,
    asked: &[Listed],
    store: &PhotoStore<'_>,
    lines: &mut JsonLinesWriter<'_>,
    until: Instant,
) -> anyhow::Result<Details> {
    let mut read = Details {
        due: asked.len(),
        ..Details::default()
    };
    // Built here, run only as the stream polls them: a closure held by the stream is not general enough to be sent.
    let reads: Vec<_> = asked
        .iter()
        .map(|property| one(court, asking, property, store, until))
        .collect();
    let at_once = asking.at_once(&court.item_detail.pace_group);
    let mut answers = stream::iter(reads).buffered(at_once);
    while let Some(answer) = answers.next().await {
        // An answer the time cut off is the first of those not asked.
        let Some(answer) = answer? else {
            break;
        };
        read.asked += 1;
        read.failed += usize::from(answer.failed);
        read.photos.absorb(answer.photos);
        lines.push_group(&[answer.line]).await?;
    }
    Ok(read)
}

async fn one(
    court: &Court,
    asking: &Asking<'_>,
    property: &Listed,
    store: &PhotoStore<'_>,
    until: Instant,
) -> anyhow::Result<Option<Read>> {
    let detail = &court.item_detail;
    let question = Question {
        operation: &detail.operation,
        path: &detail.path,
        headers: &detail.headers,
        pace_group: &detail.pace_group,
        body: detail.body(&property.key),
        print: Some(&property.print),
    };
    let Some(mut answer) = asking.ask(question, until).await? else {
        return Ok(None);
    };
    let why = match answer.read {
        Ok((_, text)) => {
            // The whole answer, for the line keeps all but the photos' bytes.
            let mut whole: JsonValue = serde_json::from_str(&text)?;
            match whole.pointer_mut(&detail.result_pointer) {
                Some(result) if is_said(result) => {
                    let photos = keep(result, detail, store).await?;
                    answer.line["read_outcome"] = json!("read");
                    answer.line["photo_count"] = json!(photos.photos);
                    answer.line["body"] = json!(whole.to_string());
                    return Ok(Some(Read {
                        line: answer.line.to_string(),
                        failed: false,
                        photos,
                    }));
                }
                _ => {
                    asking.said_nothing(&detail.path);
                    (format!("nothing at {}", detail.result_pointer), Some(text))
                }
            }
        }
        Err(why) => why,
    };
    answer.read = Err(why);
    Ok(Some(Read {
        line: answer.into_line(),
        failed: true,
        photos: Photos::default(),
    }))
}
