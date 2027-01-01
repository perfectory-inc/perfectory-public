//! A bucket for tests: its objects lie in the store that lanes write to in theirs, and the service's own client reads
//! them over HTTP.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use arrow_array::{ArrayRef, BooleanArray, Float64Array, Int64Array, RecordBatch, StringArray};
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse as _, Response};
use axum::Router;
use bytes::Bytes;
use foundation_outbox::object_storage::{R2KeyNamespace, R2ObjectStorage, R2ObjectStorageConfig};
use foundation_serving_files::shape::{
    file_key, file_of, list_key, DatasetEdition, FileLine, List, Name, Next, Pointer, EDITION_KEY,
    KEY,
};
use foundation_serving_files::shelf::Shelf as Lanes;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::{
    Bucket, Keeper, Reading, COMPLEX, COMPLEX_EDGE, FACILITY, FACTORY_POINTS, FACTORY_REGION,
    HIGHWAY_ACCESS, OTHER_CODE, PARCEL, PARCEL_DAILY, PARCEL_ID, PARCEL_NUMBER, REGION,
    REGION_MOVE, STORE, UNIT, UNIT_PRICE,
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
    /// How many milliseconds a part of an object is waited for.
    pub late: AtomicU64,
}

/// A dataset's files and its facts.
pub struct Dataset {
    pub name: &'static str,
    pub files: Vec<(FileLine, Bytes)>,
    facts: Value,
}

/// A dataset of these rows, which are alike, in the order of their keys. A column is of texts unless its values are
/// numbers or truths; one of objects or lists is of their JSON.
pub fn dataset(name: &'static str, rows: &[Value]) -> Result<Dataset> {
    let mut rows = rows.to_vec();
    rows.sort_by_key(|row| row[KEY].as_str().map(str::to_owned));
    let columns = rows.first().and_then(Value::as_object).context("no row")?;
    let columns = columns.keys().map(|column| {
        let values = || rows.iter().map(|row| &row[column]);
        let text = |value: &Value| match value {
            Value::Null => None,
            Value::String(text) => Some(text.clone()),
            other => Some(other.to_string()),
        };
        let column_of: ArrayRef = if values().any(Value::is_boolean) {
            Arc::new(values().map(Value::as_bool).collect::<BooleanArray>())
        } else if values().any(Value::is_i64) {
            Arc::new(values().map(Value::as_i64).collect::<Int64Array>())
        } else if values().any(Value::is_f64) {
            Arc::new(values().map(Value::as_f64).collect::<Float64Array>())
        } else {
            Arc::new(values().map(text).collect::<StringArray>())
        };
        (column, column_of)
    });
    dataset_of(name, &RecordBatch::try_from_iter(columns)?)
}

/// A dataset of `rows`, which are in the order of their keys.
pub fn dataset_of(name: &'static str, rows: &RecordBatch) -> Result<Dataset> {
    let (bytes, line) = file_of(rows, 16, RUN)?;
    Ok(Dataset {
        name,
        files: vec![(line, bytes)],
        facts: json!({}),
    })
}

/// A dataset of whole files, each as it lies under its key; the keys are in order.
pub fn whole(name: &'static str, files: &[(&str, &'static str)]) -> Dataset {
    let files = files.iter().map(|(key, body)| {
        let line = FileLine {
            first_key: (*key).to_owned(),
            last_key: (*key).to_owned(),
            name: Name::of(body.as_bytes(), RUN),
            bytes: body.len() as u64,
            tail_bytes: 0,
            made_of: String::new(),
        };
        (line, Bytes::from_static(body.as_bytes()))
    });
    Dataset {
        name,
        files: files.collect(),
        facts: json!({}),
    }
}

/// An edge of the boundary of the complex `id`, its south end first.
pub fn edge(id: &str, name: &str, [x1, y1, x2, y2]: [f64; 4]) -> Value {
    json!({ "key": id, "name": name, "x1": x1, "y1": y1, "x2": x2, "y2": y2 })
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
        self.publish_alone(edition, empty()?.into_iter().chain(datasets))
            .await
    }

    /// Puts an edition of these datasets and no other in service. Of two of one name the later counts.
    pub async fn publish_alone(
        &self,
        edition: &str,
        datasets: impl IntoIterator<Item = Dataset>,
    ) -> Result<()> {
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
        let datasets = self.lists(empty()?.into_iter().chain(datasets)).await?;
        let edition = edition.to_owned();
        let next = Some(Next { edition, datasets });
        self.point(|pointer| pointer.next = next).await
    }

    /// Writes the files and the lists of an edition.
    async fn lists(
        &self,
        datasets: impl IntoIterator<Item = Dataset>,
    ) -> Result<BTreeMap<String, DatasetEdition>> {
        let mut lists = BTreeMap::new();
        for dataset in datasets {
            let mut lines = Vec::new();
            for (line, bytes) in dataset.files {
                self.put(&file_key(dataset.name, &line.name), bytes).await;
                lines.push(line);
            }
            let facts = serde_json::from_value(dataset.facts)?;
            let list = serde_json::to_vec(&List::new(lines, facts)?)?;
            let name = Name::of(&list, RUN);
            self.put(&list_key(dataset.name, &name), list).await;
            lists.insert(dataset.name.to_owned(), DatasetEdition { list: name });
        }
        Ok(lists)
    }
}

/// Every dataset, each of one row that is of nothing.
pub fn empty() -> Result<Vec<Dataset>> {
    Ok(vec![
        dataset(PARCEL, &[json!({ "key": "-", "document": {} })])?,
        dataset(PARCEL_DAILY, &[json!({ "key": "-", "document": {} })])?,
        dataset(
            PARCEL_ID,
            &[json!({ "key": "-", "born_in": "", "place_id": "" })],
        )?,
        dataset(
            PARCEL_NUMBER,
            &[json!({ "key": "-", "born_in": "", "place_id": "" })],
        )?,
        dataset(UNIT, &[json!({ "key": "-", "document": {} })])?,
        dataset(UNIT_PRICE, &[json!({ "key": "-", "document": {} })])?,
        dataset(
            COMPLEX,
            &[json!({ "key": "-", "summary": {}, "document": {} })],
        )?,
        dataset(
            REGION,
            &[json!({ "key": "-", "name": "", "full_name": "", "lat": 0.5, "lon": 0.5 })],
        )?,
        dataset(
            REGION_MOVE,
            &[json!({ "key": "-", "now": "", "full_name": "" })],
        )?,
        dataset(OTHER_CODE, &[json!({ "key": "-", "code": "" })])?,
        dataset(COMPLEX_EDGE, &[edge("-", "", [0.5; 4])])?,
        dataset(
            FACILITY,
            &[
                json!({ "key": "-", "kind": "", "row_key": "", "name": "", "detail": "", "lat": 0.5, "lon": 0.5 }),
            ],
        )?,
        dataset(
            HIGHWAY_ACCESS,
            &[json!({ "key": "-", "route_name": "", "facility_name": "" })],
        )?,
        dataset(
            STORE,
            &[json!({ "key": "-", "lat": 0.5, "lon": 0.5, "stores": 0 })],
        )?,
        dataset(
            FACTORY_REGION,
            &[json!({ "key": "-", "unknown_industry": 0, "unplaced": 0 })],
        )?,
        whole(FACTORY_POINTS, &[]),
    ])
}

/// What a request reads of an edition of these datasets.
pub async fn reading(datasets: Vec<Dataset>) -> Result<Reading> {
    let (shelf, bucket) = Shelf::open().await?;
    shelf.close(&json!({})).await;
    shelf.publish("first", datasets).await?;
    let (keeper, serving) = Keeper::new(bucket, CLOSED_KEY.to_owned());
    keeper.look().await;
    serving.reading().context("no edition is open")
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
    if range.is_some() {
        let late = shelf.late.load(Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(late)).await;
    }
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
