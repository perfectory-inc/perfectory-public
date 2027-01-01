//! A bucket for tests: its objects lie in the store that lanes write to in theirs, and the service's own client reads
//! them over HTTP.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{Context as _, Result};
use arrow_array::{ArrayRef, Float64Array, RecordBatch, StringArray};
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse as _, Response};
use axum::Router;
use bytes::Bytes;
use foundation_outbox::object_storage::{R2KeyNamespace, R2ObjectStorage, R2ObjectStorageConfig};
use foundation_serving_files::shape::{
    file_key, file_of, list_key, DatasetEdition, List, Name, Next, Pointer, EDITION_KEY,
};
use foundation_serving_files::shelf::Shelf as Lanes;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::{
    Bucket, COMPLEX, COMPLEX_EDGE, OTHER_CODE, PARCEL, PARCEL_DAILY, PARCEL_ID, PARCEL_NUMBER,
    REGION, UNIT, UNIT_PRICE,
};

const RUN: &str = "0a1b2c3d";
pub const CLOSED_KEY: &str = "serving/closed.json";

/// The bucket's objects, and which were asked for.
#[derive(Default)]
pub struct Shelf {
    /// The objects. Lanes may write there themselves.
    pub lanes: Arc<Lanes>,
    asked: Mutex<Vec<String>>,
    /// Answers every asking with a 503.
    pub refusing: AtomicBool,
}

/// A dataset's rows, texts in the order of their keys, and its facts.
pub struct Dataset {
    name: &'static str,
    rows: RecordBatch,
    facts: Value,
}

/// A dataset of these columns, the first of which is its key.
pub fn dataset(name: &'static str, columns: &[&str], rows: &[&[&str]]) -> Result<Dataset> {
    let mut rows = rows.to_vec();
    rows.sort_unstable();
    let columns = columns.iter().enumerate().map(|(at, column)| {
        let texts = StringArray::from_iter_values(rows.iter().map(|row| row[at]));
        (*column, Arc::new(texts) as ArrayRef)
    });
    Ok(Dataset {
        name,
        rows: RecordBatch::try_from_iter(columns)?,
        facts: json!({}),
    })
}

impl Dataset {
    pub fn with_facts(mut self, facts: Value) -> Self {
        self.facts = facts;
        self
    }
}

impl Shelf {
    /// An empty one, and the client of the service on it.
    pub async fn open() -> Result<(Arc<Self>, Bucket)> {
        let shelf = Arc::new(Self::default());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}", listener.local_addr()?);
        let app = Router::new()
            .fallback(object)
            .with_state(Arc::clone(&shelf));
        tokio::spawn(async move { axum::serve(listener, app).await });
        let store = R2ObjectStorage::from_config(R2ObjectStorageConfig {
            bucket_name: "bucket".to_owned(),
            endpoint,
            region: "auto".to_owned(),
            access_key_id: "local-access".to_owned(),
            secret_access_key: "local-secret".to_owned(),
            session_token: None,
            credential_process: None,
            credential_profile: None,
            namespace: R2KeyNamespace::Production,
        });
        Ok((shelf, Bucket(store.asked_once())))
    }

    pub async fn put(&self, key: &str, bytes: impl Into<Bytes>) {
        self.lanes.put(key.to_owned(), bytes).await;
    }

    pub async fn take(&self, key: &str) -> Option<Bytes> {
        self.lanes.objects.lock().await.remove(key)
    }

    /// Which objects were asked for since the last asking.
    pub async fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().await)
    }

    /// Closes these sections, and nothing else.
    pub async fn close(&self, sections: &Value) {
        let list = json!({ "schema_version": 1, "sections": sections });
        self.put(CLOSED_KEY, list.to_string()).await;
    }

    /// Changes the pointer.
    pub async fn point(&self, change: impl FnOnce(&mut Pointer)) -> Result<()> {
        let mut pointer = self.lanes.pointer().await?;
        change(&mut pointer);
        self.put(EDITION_KEY, serde_json::to_vec(&pointer)?).await;
        Ok(())
    }

    /// Puts an edition of these datasets in service; one that is not among them has no parcel's row.
    pub async fn publish(&self, edition: &str, datasets: Vec<Dataset>) -> Result<()> {
        let datasets = self.lists(datasets).await?;
        let change = |pointer: &mut Pointer| {
            *pointer = Pointer::default();
            pointer.edition.edition = edition.to_owned();
            pointer.edition.datasets = datasets;
        };
        self.point(change).await
    }

    /// Builds one beside the edition in service.
    pub async fn build(&self, edition: &str, datasets: Vec<Dataset>) -> Result<()> {
        let datasets = self.lists(datasets).await?;
        let edition = edition.to_owned();
        let next = Some(Next { edition, datasets });
        self.point(|pointer| pointer.next = next).await
    }

    /// Writes the files and the lists of an edition.
    async fn lists(&self, datasets: Vec<Dataset>) -> Result<BTreeMap<String, DatasetEdition>> {
        let mut lists = BTreeMap::new();
        for empty in [
            dataset(PARCEL, &["key", "document"], &[&["-", "{}"]])?,
            dataset(PARCEL_DAILY, &["key", "document"], &[&["-", "{}"]])?,
            dataset(
                PARCEL_ID,
                &["key", "born_in", "place_id"],
                &[&["-", "", ""]],
            )?,
            dataset(
                PARCEL_NUMBER,
                &["key", "born_in", "place_id"],
                &[&["-", "", ""]],
            )?,
            dataset(UNIT, &["key", "document"], &[&["-", "{}"]])?,
            dataset(UNIT_PRICE, &["key", "document"], &[&["-", "{}"]])?,
            dataset(
                COMPLEX,
                &["key", "summary", "document"],
                &[&["-", "{}", "{}"]],
            )?,
            dataset(REGION, &["key", "name"], &[&["-", ""]])?,
            dataset(OTHER_CODE, &["key", "code"], &[&["-", ""]])?,
            edges(&[("-", "", [0.0; 4])])?,
        ]
        .into_iter()
        .chain(datasets)
        {
            let (bytes, line) = file_of(&empty.rows, 16, RUN)?;
            self.put(&file_key(empty.name, &line.name), bytes).await;
            let facts = serde_json::from_value(empty.facts)?;
            let list = serde_json::to_vec(&List::new(vec![line], facts)?)?;
            let name = Name::of(&list, RUN);
            self.put(&list_key(empty.name, &name), list).await;
            lists.insert(empty.name.to_owned(), DatasetEdition { list: name });
        }
        Ok(lists)
    }
}

/// The edges of complexes' boundaries: the id, the name, and the ends.
pub fn edges(edges: &[(&str, &str, [f64; 4])]) -> Result<Dataset> {
    let text = |of: fn(&(&str, &str, [f64; 4])) -> String| -> ArrayRef {
        Arc::new(StringArray::from_iter_values(edges.iter().map(of)))
    };
    let end = |at: usize| -> ArrayRef {
        Arc::new(Float64Array::from_iter_values(
            edges.iter().map(move |(_, _, ends)| ends[at]),
        ))
    };
    Ok(Dataset {
        name: COMPLEX_EDGE,
        rows: RecordBatch::try_from_iter([
            ("key", text(|edge| edge.0.to_owned())),
            ("name", text(|edge| edge.1.to_owned())),
            ("x1", end(0)),
            ("y1", end(1)),
            ("x2", end(2)),
            ("y2", end(3)),
        ])?,
        facts: json!({}),
    })
}

/// An object as S3 gives it: whole, or the range asked for.
async fn object(State(shelf): State<Arc<Shelf>>, request: Request) -> Response {
    let key = request.uri().path().trim_start_matches("/bucket/");
    shelf.asked.lock().await.push(key.to_owned());
    if shelf.refusing.load(Ordering::Relaxed) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let Some(object) = shelf.lanes.objects.lock().await.get(key).cloned() else {
        let body = "<Error><Code>NoSuchKey</Code><Message>no such key</Message></Error>";
        return (StatusCode::NOT_FOUND, body).into_response();
    };
    let range = request
        .headers()
        .get(header::RANGE)
        .and_then(|range| range.to_str().ok());
    match range.map(|range| part(range, &object)) {
        None => object.into_response(),
        Some(Ok(part)) => (StatusCode::PARTIAL_CONTENT, part).into_response(),
        Some(Err(error)) => (StatusCode::RANGE_NOT_SATISFIABLE, error.to_string()).into_response(),
    }
}

fn part(range: &str, object: &Bytes) -> Result<Bytes> {
    let ends = range.strip_prefix("bytes=").context("no bytes")?;
    let (first, last) = ends.split_once('-').context("no ends")?;
    let (first, last): (usize, usize) = (first.parse()?, last.parse()?);
    anyhow::ensure!(first <= last && last < object.len(), "past the end");
    Ok(object.slice(first..=last))
}
