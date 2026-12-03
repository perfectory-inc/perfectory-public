//! A provider's CSV file, read by `DuckDB`'s CSV reader: the one reading every Silver lane that loads
//! a provider's CSV shares (root ADR-0616 §3-1, ADR-0622 §2 "규칙 0"; W126). Before W126 each lane
//! had its own reader: a byte-at-a-time state machine (the land lanes), a port of Python's
//! `csv.reader` (the data.go.kr files) and this one (실거래, `rt_molit_silver_stage`).
//!
//! The provider's bytes are made UTF-8 by `encoding_rs` first ([`transcode_lossy`], or a lane's
//! strict decode). `DuckDB`'s `encodings` extension is not used: it passes a byte its table does
//! not map through unchanged (duckdb-encodings 2d1447a, the build `DuckDB` v2.0.0 names in
//! `.github/config/extensions/encodings.cmake`; `src/generated_encoded_functions.cpp`, "No mapping for
//! this byte: pass it through unchanged"), so a pair the provider's code page does not hold could
//! read as some other character instead of being refused.
//!
//! How `DuckDB` 2.0.0 reads the records with these options (measured in W126 against Python's
//! `csv.reader` and the readers it replaces): a quote at a cell's start opens a quoted cell, a
//! doubled quote inside one is a quote, a line end inside one is kept; `\n`, `\r\n` and a lone `\r`
//! end a record; an empty line is no record; a leading UTF-8 BOM is dropped; an empty cell is `""`
//! and never NULL (`nullstr` is a character no text holds), so only the padding of a short record
//! is NULL. A record with more cells than `width` comes with `width` of them. Records come in file
//! order: the scan is not parallel and `preserve_insertion_order` is on (`DuckDB`'s default).

use std::{io::Read, io::Write, path::Path};

use anyhow::{ensure, Context};
use duckdb::arrow::{
    array::{Array, StringArray},
    record_batch::RecordBatch,
};

/// The `read_csv(…)` of the UTF-8 file at `path`: every record as `width` VARCHAR cells `c000`, …,
/// a shorter record padded with NULL.
///
/// # Errors
/// The path holds a quote or a backslash, or the delimiter is not one ASCII punctuation byte other
/// than a quote.
pub(crate) fn read_csv(path: &Path, delimiter: u8, width: usize) -> anyhow::Result<String> {
    let path = path.to_string_lossy().replace('\\', "/");
    ensure!(
        !path.contains('\'') && !path.contains('\\'),
        "the CSV path {path:?} holds a quote or a backslash"
    );
    ensure!(
        delimiter.is_ascii_punctuation() && !matches!(delimiter, b'\'' | b'"' | b'\\'),
        "the CSV delimiter {delimiter:#04x} is not a plain punctuation byte"
    );
    let columns = (0..width)
        .map(|cell| format!("'c{cell:03}': 'VARCHAR'"))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "read_csv('{path}', header = false, columns = {{{columns}}}, delim = '{}', quote = '\"', escape = '\"', \
         strict_mode = false, null_padding = true, nullstr = chr(0), allow_quoted_nulls = false, \
         auto_detect = false, parallel = false)",
        char::from(delimiter)
    ))
}

/// Calls `each` with every record of the UTF-8 file at `path`, in file order: its number (the first
/// record is 1) and its cells, at most `width` of them. The result streams: a record is in memory
/// only while `each` holds it.
///
/// `connection` runs nothing else while the records stream: a query on it would end the stream.
///
/// # Errors
/// `DuckDB` cannot read the file, or `each` fails.
pub(crate) fn for_each_record(
    connection: &duckdb::Connection,
    path: &Path,
    delimiter: u8,
    width: usize,
    mut each: impl FnMut(u64, Vec<String>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut statement = connection.prepare(&format!(
        "SELECT * FROM {}",
        read_csv(path, delimiter, width)?
    ))?;
    // Start streaming, then use the fallible fetch API: Arrow::next panics on errors.
    let _ = statement.stream_arrow([])?;
    let mut record = 0_u64;
    while let Some(array) = statement.step()? {
        let batch = RecordBatch::from(&array);
        let cells = batch
            .columns()
            .iter()
            .map(|column| {
                column
                    .as_any()
                    .downcast_ref::<StringArray>()
                    .context("DuckDB's CSV reader gave a cell that is not VARCHAR")
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        for row in 0..batch.num_rows() {
            record += 1;
            let values = cells
                .iter()
                .take_while(|column| !column.is_null(row))
                .map(|column| column.value(row).to_owned())
                .collect();
            each(record, values)?;
        }
    }
    Ok(())
}

/// Writes `text` to a new file in `directory` (a stage's, the one place it reads) for `DuckDB` to
/// read; the file goes when the returned path drops.
///
/// # Errors
/// The file cannot be made or written.
pub(crate) fn stage_text(directory: &Path, text: &str) -> anyhow::Result<tempfile::TempPath> {
    let mut file = tempfile::Builder::new()
        .prefix("provider-")
        .suffix(".csv")
        .tempfile_in(directory)
        .context("cannot make the UTF-8 CSV file")?;
    file.write_all(text.as_bytes())
        .context("cannot write the UTF-8 CSV file")?;
    Ok(file.into_temp_path())
}

/// Writes `source`, text in `encoding`, to `out` as UTF-8, a byte sequence the encoding does not
/// hold becoming U+FFFD. `encoding_rs` reads such a sequence as WHATWG's decoders do: an ASCII byte
/// after a bad lead byte is read again as itself, so the delimiter, the quote and the line ends stay
/// where they were, and a record that held a bad sequence holds U+FFFD, which EUC-KR (code page 949)
/// cannot encode: the lane refuses that record by it.
///
/// # Errors
/// `source` cannot be read or `out` cannot be written.
pub(crate) fn transcode_lossy(
    mut source: impl Read,
    encoding: &'static encoding_rs::Encoding,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut input = vec![0_u8; 1 << 16];
    let mut text = String::with_capacity(1 << 17);
    loop {
        let read = source
            .read(&mut input)
            .context("cannot read the provider's CSV")?;
        let last = read == 0;
        let mut pending = &input[..read];
        loop {
            text.clear();
            let (result, consumed, _) = decoder.decode_to_string(pending, &mut text, last);
            out.write_all(text.as_bytes())
                .context("cannot write the UTF-8 CSV")?;
            pending = &pending[consumed..];
            if result == encoding_rs::CoderResult::InputEmpty {
                break;
            }
        }
        if last {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests;
