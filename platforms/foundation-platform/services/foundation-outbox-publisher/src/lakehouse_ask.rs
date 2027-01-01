//! Questions of the lakehouse that come with the run that asks them (`contract_check.py`): `DuckDB`'s
//! own SQL over the tables the run names, each read as `lakehouse.<namespace>.<name>`. No question is
//! in this repository, so one more is no release of the product.
//!
//! What a question may do is held twice: the run reads as the catalog's reader, which writes no table,
//! and `DuckDB` is locked before it sees the first (`DuckDbParquetStage::lock_to`): the named tables'
//! files, the catalog, one folder of the work store and the served files named alone, no other address, no file of the
//! machine, no setting.
//!
//! That folder holds the answers a run was asked to keep, each a Parquet file until the store's lifecycle takes it, and
//! what a lane leaves there to be compared. A question reads one as `kept('<name>')`, its key there without `.parquet`.
//!
//! What customers read, a question reads as `served."<dataset>"`, or `served."<dataset>/<start>"` for the keys that begin
//! so: the files the edition names that is being built, or the one in service while none is.
//!
//! stdin: one JSON object, `{"tables": ["<namespace>.<name>", …], "questions": ["SELECT …", …],
//! "rows": <the most rows of an answer>, "folder": "<the prefix of the kept answers>", "keep": "<name>" or none,
//! "served": ["<dataset>", "<dataset>/<start>", …] or none}`.
//! Answers, in the file `--answers` names: one JSON object a question, in the order asked,
//! `{"rows": [{…}]}`, with an `"error"` and no row when it was refused, failed or answered more rows
//! than that; the run goes on to the next. With `keep`, the answer to question N is the file `<name>/N` of the folder,
//! and its row here says only how many `rows` that has.

use std::path::Path;

use anyhow::{bail, ensure, Context};
use foundation_outbox::object_storage::WorkStoreSettings;
use foundation_publisher_core::{lakehouse_catalog::contract_table, serving_store::ServingStore};
use foundation_serving_files::{
    read::Files,
    shape::{file_key, list_key, FileLine, List},
};
use foundation_shared_kernel::settings;
use serde::{Deserialize, Serialize};

use crate::answers_file::{Answers, AnswersFile};
use crate::lakehouse_reader::LakehouseReader;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    tables: Vec<String>,
    questions: Vec<String>,
    rows: usize,
    folder: String,
    keep: Option<String>,
    #[serde(default)]
    served: Vec<String>,
}

#[derive(Debug, Serialize)]
struct Answer {
    rows: Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

pub(crate) async fn run(file: AnswersFile) -> anyhow::Result<()> {
    let asked: Asked = serde_json::from_reader(std::io::stdin().lock())
        .context("failed to read the questions from stdin")?;
    let tables = asked
        .tables
        .iter()
        .map(|table| contract_table(table))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let mut answers = Answers::open(&file)?;
    let work = settings::required(settings::names::LAKEHOUSE_QUERY_WORK)?;
    let reader = LakehouseReader::open(Path::new(&work)).await?;
    let store = WorkStoreSettings::from_env()?;
    let served = served(&asked.served).await?;
    reader
        .lock_to(&tables, (&store, &asked.folder), &served)
        .await?;
    for (number, question) in (1..).zip(&asked.questions) {
        let target = asked
            .keep
            .as_ref()
            .map(|name| store.url(&format!("{}{name}/{number}.parquet", asked.folder)));
        let answer = match answered(&reader, question, asked.rows, target.as_deref()) {
            Ok(rows) => Answer { rows, error: None },
            Err(error) => Answer {
                rows: Vec::new(),
                error: Some(format!("{error:#}")),
            },
        };
        answers.write(&answer)?;
    }
    answers.finish()
}

/// Each of `asked` with the keys of its files in the work store.
async fn served(asked: &[String]) -> anyhow::Result<Vec<(String, Vec<String>)>> {
    if asked.is_empty() {
        return Ok(Vec::new());
    }
    let files = Files::new(ServingStore::from_env().await?, &[], 0);
    let pointer = files.pointer().await?;
    let edition = pointer.coming().unwrap_or(pointer.edition);
    let mut served = Vec::with_capacity(asked.len());
    for name in asked {
        let (dataset, start) = name.split_once('/').unwrap_or((name, ""));
        let list = edition
            .datasets
            .get(dataset)
            .with_context(|| format!("edition {} has no {dataset}", edition.edition))?;
        let list: List =
            serde_json::from_slice(&files.whole(&list_key(dataset, &list.list)).await?)?;
        let keys: Vec<String> = list
            .files()
            .iter()
            .filter(|file| has_keys_from(file, start))
            .map(|file| file_key(dataset, &file.name))
            .collect();
        ensure!(!keys.is_empty(), "no file holds {name}");
        served.push((name.clone(), keys));
    }
    Ok(served)
}

/// Whether a key that begins with `start` may lie in `file`.
fn has_keys_from(file: &FileLine, start: &str) -> bool {
    file.last_key.as_str() >= start
        && (file.first_key.as_str() <= start || file.first_key.starts_with(start))
}

/// The rows `question` answers, no more than `most`: an answer past it is refused and never cut, since
/// a part of an answer reads like the whole. Kept as the file `target`, how many they are.
fn answered(
    reader: &LakehouseReader,
    question: &str,
    most: usize,
    target: Option<&str>,
) -> anyhow::Result<Vec<serde_json::Value>> {
    // On a line of its own, so a comment that ends the question does not take what closes it.
    let question = format!("{question}\n");
    reader.with_stage(|stage| stage.only_selects(&question))?;
    if let Some(target) = target {
        let rows = reader.with_stage(|stage| stage.keep(&question, target))?;
        return Ok(vec![serde_json::json!({ "rows": rows })]);
    }
    let mut rows = Vec::new();
    reader.with_stage(|stage| {
        stage.each_json_row(&question, |row| {
            if rows.len() == most {
                bail!("the answer has more than {most} rows");
            }
            rows.push(serde_json::from_str(&row).context("DuckDB wrote a row that is not JSON")?);
            Ok(())
        })
    })?;
    Ok(rows)
}

#[cfg(test)]
mod tests;
