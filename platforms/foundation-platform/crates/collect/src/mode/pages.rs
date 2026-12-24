//! Every page of one pass: the provider announces its rows, the pages give them, and the rows are the edition.

use anyhow::ensure;
use async_trait::async_trait;
use serde_json::Value as JsonValue;
use sha2::{Digest as _, Sha256};

use crate::{
    bronze::Bronze,
    http::Http,
    seen::Seen,
    source::{Source, Task, Whole},
};

/// A table read page by page. Every answer adds its raw line to `lines`.
#[async_trait]
pub trait Book: Send + Sync {
    /// What the first answer tells and every page is asked by.
    type Table: Send + Sync;

    /// The rows a page holds.
    const PAGE_ROWS: u64;

    /// The table as it is now, and the rows it announces.
    async fn table(
        &self,
        http: &Http,
        lines: &mut Vec<String>,
    ) -> anyhow::Result<(Self::Table, u64)>;

    /// The rows of page `number`, from 1.
    async fn page(
        &self,
        table: &Self::Table,
        number: u64,
        http: &Http,
        lines: &mut Vec<String>,
    ) -> anyhow::Result<Vec<JsonValue>>;
}

/// One pass a run, landed when its rows are not the last landed pass's.
pub struct Pass<B> {
    pub book: B,
    /// A table that needs more pages is refused before any row is asked.
    pub max_pages: u64,
}

#[async_trait]
impl<B: Book> Source for Pass<B> {
    async fn plan(&self, _seen: &Seen, _http: &Http) -> anyhow::Result<Vec<Task>> {
        Ok(vec![Task("rows".to_owned())])
    }

    async fn fetch(&self, _task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()> {
        let mut lines = Vec::new();
        let (table, announced) = self.book.table(http, &mut lines).await?;
        ensure!(announced > 0, "the provider announces no rows");
        let pages = announced.div_ceil(B::PAGE_ROWS);
        ensure!(
            pages <= self.max_pages,
            "{announced} rows need {pages} pages, more than its {} (the per-run cap)",
            self.max_pages
        );
        let mut rows = Vec::new();
        for number in 1..=pages {
            rows.extend(self.book.page(&table, number, http, &mut lines).await?);
        }
        let whole = Whole::counted(rows.len() as u64, announced)?;
        let id = pass_id(&rows);
        if out.landed_last(&id) {
            return Ok(());
        }
        out.pass(&id, &lines, whole).await
    }
}

/// A pass's id: the start of the SHA-256 of its rows, sorted, so rows the provider merely reorders are the same edition.
#[must_use]
pub fn pass_id(rows: &[JsonValue]) -> String {
    let mut rows = rows.iter().map(JsonValue::to_string).collect::<Vec<_>>();
    rows.sort_unstable();
    let mut digest = Sha256::new();
    for row in &rows {
        digest.update(row.as_bytes());
        digest.update(b"\n");
    }
    let hex = format!("{:x}", digest.finalize());
    format!("rows_{}", &hex[..16])
}
