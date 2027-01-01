//! A provider's CSV file, read by `DuckDB`'s CSV reader: the one reading every Silver lane that loads
//! a provider's CSV shares. Before W126 each lane
//! had its own reader: a byte-at-a-time state machine (the land lanes), a port of Python's
//! `csv.reader` (the data.go.kr files) and this one (실거래, `rt_molit_silver_stage`).
//!
//! The provider's bytes are made UTF-8 by `encoding_rs` first ([`transcode_lossy`], or
//! [`transcode_strict`] for a lane that refuses the file). `DuckDB`'s `encodings` extension is not used: it passes a byte its table does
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
pub fn read_csv(path: &Path, delimiter: u8, width: usize) -> anyhow::Result<String> {
    read_csv_with(path, delimiter, width, "parallel = false")
}

/// The `read_csv(…)` of [`read_csv`] past the file's first line (a header [`first_record`] read),
/// scanned on every thread the engine has: the records come in no particular order, so a lane that
/// maps each record on its own (an export's `SELECT` that writes Parquet) reads them this way. The
/// options are [`read_csv`]'s, so a record reads the same either way (W138, 2026-12-11: the land-use
/// plan of 세종, 1,366,698 rows, the same rows as the one-record-at-a-time export).
///
/// # Errors
/// As [`read_csv`].
pub fn read_csv_after_header(path: &Path, delimiter: u8, width: usize) -> anyhow::Result<String> {
    read_csv_with(path, delimiter, width, "skip = 1, parallel = true")
}

/// The first record of the UTF-8 file at `path` (its header), at most `width` cells; `None` for a
/// file without one.
///
/// # Errors
/// `DuckDB` cannot read the file.
pub fn first_record(
    connection: &duckdb::Connection,
    path: &Path,
    delimiter: u8,
    width: usize,
) -> anyhow::Result<Option<Vec<String>>> {
    let mut first = None;
    let mut statement = connection.prepare(&format!(
        "SELECT * FROM {} LIMIT 1",
        read_csv(path, delimiter, width)?
    ))?;
    let mut rows = statement.query([])?;
    if let Some(row) = rows.next()? {
        let mut cells = Vec::new();
        for cell in 0..width {
            match row.get::<_, Option<String>>(cell)? {
                Some(value) => cells.push(value),
                None => break,
            }
        }
        first = Some(cells);
    }
    Ok(first)
}

fn read_csv_with(path: &Path, delimiter: u8, width: usize, scan: &str) -> anyhow::Result<String> {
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
         auto_detect = false, {scan})",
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
pub fn for_each_record(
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

/// Writes `source`, text `decoder` reads strictly, to a new UTF-8 file in `directory` (a stage's, the
/// one place it reads) for `DuckDB` to read; the file goes when the returned path drops. `None` when
/// `source` is not text in that encoding.
///
/// # Errors
/// As [`transcode_strict`], or the file cannot be made.
pub fn stage_text(
    directory: &Path,
    source: impl Read,
    decoder: encoding_rs::Decoder,
) -> anyhow::Result<Option<tempfile::TempPath>> {
    let mut file = tempfile::Builder::new()
        .prefix("provider-")
        .suffix(".csv")
        .tempfile_in(directory)
        .context("cannot make the UTF-8 CSV file")?;
    Ok(transcode_strict(source, decoder, &mut file)?.then(|| file.into_temp_path()))
}

/// Writes `source`, text in `encoding`, to `out` as UTF-8, a byte sequence the encoding does not
/// hold becoming U+FFFD. `encoding_rs` reads such a sequence as WHATWG's decoders do: an ASCII byte
/// after a bad lead byte is read again as itself, so the delimiter, the quote and the line ends stay
/// where they were, and a record that held a bad sequence holds U+FFFD, which EUC-KR (code page 949)
/// cannot encode: the lane refuses that record by it.
///
/// # Errors
/// `source` cannot be read or `out` cannot be written.
pub fn transcode_lossy(
    source: impl Read,
    encoding: &'static encoding_rs::Encoding,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    transcode(source, out, |bytes, text, last| {
        let (result, taken, _) = decoder.decode_to_string(bytes, text, last);
        Some((result == encoding_rs::CoderResult::InputEmpty, taken))
    })
    .map(|_| ())
}

/// Writes `source` to `out` as UTF-8 as `decoder` reads it; `false` at the first byte sequence its
/// encoding does not hold, and `out` then ends before it.
///
/// # Errors
/// `source` cannot be read or `out` cannot be written.
pub fn transcode_strict(
    source: impl Read,
    mut decoder: encoding_rs::Decoder,
    out: &mut impl Write,
) -> anyhow::Result<bool> {
    transcode(source, out, |bytes, text, last| {
        match decoder.decode_to_string_without_replacement(bytes, text, last) {
            (encoding_rs::DecoderResult::Malformed(..), _) => None,
            (result, taken) => Some((result == encoding_rs::DecoderResult::InputEmpty, taken)),
        }
    })
}

/// Writes `source` to `out`, 64 KiB at a time. `decode` puts what it reads of its bytes in the text
/// and answers whether that was all of them and how many it took, or `None` to stop: the answer is
/// then `false`.
fn transcode(
    mut source: impl Read,
    out: &mut impl Write,
    mut decode: impl FnMut(&[u8], &mut String, bool) -> Option<(bool, usize)>,
) -> anyhow::Result<bool> {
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
            let Some((all, taken)) = decode(pending, &mut text, last) else {
                return Ok(false);
            };
            out.write_all(text.as_bytes())
                .context("cannot write the UTF-8 CSV")?;
            pending = &pending[taken..];
            if all {
                break;
            }
        }
        if last {
            return Ok(true);
        }
    }
}

#[cfg(test)]
mod tests;

/// Unicode's `White_Space`, which Rust's `str::trim` trims (`char::is_whitespace`), as an RE2 class.
/// `trim(text, characters)` would say the same and took three times as long on 세종's 1.37 million
/// records (W138).
const WHITE_SPACE: &str = "[\\x{09}-\\x{0D}\\x{20}\\x{85}\\x{A0}\\x{1680}\\x{2000}-\\x{200A}\\x{2028}\\x{2029}\\x{202F}\\x{205F}\\x{3000}]";

/// `expression` trimmed as Rust's `str::trim` trims it.
pub fn unicode_trim(expression: &str) -> String {
    format!("regexp_replace({expression}, '^{WHITE_SPACE}+|{WHITE_SPACE}+$', '', 'g')")
}
