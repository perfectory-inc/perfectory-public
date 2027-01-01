//! Made-up lands and documents for this crate's tests.

use std::sync::Arc;

use arrow_array::{ArrayRef, Int64Array, RecordBatch, StringArray};

use crate::shape::Name;

/// The run every file here is put there by.
pub const RUN: &str = "0a1b2c3d";

/// 64 characters that `text` alone decides.
fn noise(text: &str) -> String {
    Name::of(text.as_bytes(), RUN).sha256
}

/// The keys of a made-up town's lands, in order. As in the registry, nothing about one tells the next.
pub fn lands(town: u32, count: usize) -> Vec<String> {
    let mut lands: Vec<String> = (0..count)
        .map(|land| format!("99999{town:05}-{:.32}", noise(&format!("{town}/{land}"))))
        .collect();
    lands.sort_unstable();
    lands
}

/// A land's document. No codec shortens it by much more than half, so a thousand of them spread over a file.
pub fn document(land: &str) -> String {
    let text: String = (0..10)
        .map(|part| noise(&format!("{land}/{part}")))
        .collect();
    format!(r#"{{"land":"{land}","text":"{text}"}}"#)
}

/// A file's rows: a document and a number for each land.
pub fn rows(lands: &[String]) -> anyhow::Result<RecordBatch> {
    let documents: ArrayRef = Arc::new(StringArray::from_iter_values(
        lands.iter().map(|land| document(land)),
    ));
    let keys: ArrayRef = Arc::new(StringArray::from_iter_values(lands));
    let numbers: ArrayRef = Arc::new(Int64Array::from_iter_values((0..).take(lands.len())));
    Ok(RecordBatch::try_from_iter([
        ("key", keys),
        ("document", documents),
        ("number", numbers),
    ])?)
}
