//! The reading every Silver lane's provider CSV shares (W126): what `DuckDB` 2.0.0's CSV reader makes of
//! the records, and what the transcode makes of a byte sequence the code page does not hold.

use std::path::Path;

use anyhow::Context as _;

use super::{for_each_record, read_csv, stage_text, transcode_lossy, transcode_strict};
use crate::duckdb_parquet_stage::DuckDbParquetStage;

fn records(text: &str, delimiter: u8, width: usize) -> anyhow::Result<Vec<(u64, Vec<String>)>> {
    let parent = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(parent.path())?;
    let utf8 = encoding_rs::UTF_8.new_decoder_without_bom_handling();
    let path =
        stage_text(stage.directory(), text.as_bytes(), utf8)?.context("the text is UTF-8")?;
    let mut all = Vec::new();
    for_each_record(
        stage.connection(),
        &path,
        delimiter,
        width,
        |record, cells| {
            all.push((record, cells));
            Ok(())
        },
    )?;
    Ok(all)
}

fn owned(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|cell| (*cell).to_owned()).collect()
}

#[test]
fn quotes_line_ends_and_empty_cells_read_as_duckdb_reads_them() -> anyhow::Result<()> {
    assert_eq!(
        records("\u{feff}a,b,c\r\n\"x,\"\"y\r\nz\",2,\n\nlast,1,2", b',', 4)?,
        [
            // The BOM is dropped; a doubled quote is a quote; a line end inside quotes is kept.
            (1, owned(&["a", "b", "c"])),
            (2, owned(&["x,\"y\r\nz", "2", ""])),
            // The empty line is no record.
            (3, owned(&["last", "1", "2"])),
        ]
    );
    Ok(())
}

#[test]
fn a_pipe_delimited_file_keeps_commas_quotes_and_empty_cells() -> anyhow::Result<()> {
    assert_eq!(
        records("a|b|c\r\n\"x|,\"\"y\nend\"|2|\ntail|1|", b'|', 4)?,
        [
            (1, owned(&["a", "b", "c"])),
            (2, owned(&["x|,\"y\nend", "2", ""])),
            (3, owned(&["tail", "1", ""])),
        ]
    );
    Ok(())
}

#[test]
fn a_record_comes_with_its_own_cells_up_to_the_width() -> anyhow::Result<()> {
    assert_eq!(
        records("a,b,c\n1,2\n1,2,3,4,5\n", b',', 4)?,
        [
            (1, owned(&["a", "b", "c"])),
            (2, owned(&["1", "2"])),
            (3, owned(&["1", "2", "3", "4"])),
        ]
    );
    Ok(())
}

#[test]
fn the_reader_refuses_a_path_or_delimiter_it_cannot_quote() {
    assert!(read_csv(Path::new("/tmp/it's.csv"), b',', 2).is_err());
    assert!(read_csv(Path::new("/tmp/a.csv"), b'"', 2).is_err());
    assert!(read_csv(Path::new("/tmp/a.csv"), b'|', 2).is_ok());
}

#[test]
fn a_sequence_the_code_page_does_not_hold_becomes_u_fffd_and_the_structure_stays(
) -> anyhow::Result<()> {
    let (text, _, unmappable) = encoding_rs::EUC_KR.encode("가,\"나\"\n");
    anyhow::ensure!(!unmappable, "the fixture is not code page 949 text");
    let mut bytes = text.into_owned();
    // An unmapped pair (the user-defined row 0xC9), then a lead byte before a comma: WHATWG's
    // decoder reads the comma again as itself.
    bytes.extend_from_slice(b"\xc9\xa1,\xb0,x\r\n");
    let mut out = Vec::new();
    transcode_lossy(bytes.as_slice(), encoding_rs::EUC_KR, &mut out)?;
    assert_eq!(
        String::from_utf8(out)?,
        "가,\"나\"\n\u{fffd},\u{fffd},x\r\n"
    );
    let strict = encoding_rs::EUC_KR.new_decoder_without_bom_handling();
    assert!(!transcode_strict(
        bytes.as_slice(),
        strict,
        &mut Vec::new()
    )?);
    Ok(())
}

#[test]
fn a_pair_split_across_two_reads_decodes_whole() -> anyhow::Result<()> {
    // One ASCII byte, then two-byte pairs: the first read (64 KiB) ends inside a pair.
    let text = format!("a{}", "가".repeat(40_000));
    let (bytes, _, _) = encoding_rs::EUC_KR.encode(&text);
    let mut out = Vec::new();
    transcode_lossy(&bytes[..], encoding_rs::EUC_KR, &mut out)?;
    assert_eq!(String::from_utf8(out)?, text);
    let (strict, mut out) = (
        encoding_rs::EUC_KR.new_decoder_without_bom_handling(),
        Vec::new(),
    );
    assert!(transcode_strict(&bytes[..], strict, &mut out)?);
    assert_eq!(String::from_utf8(out)?, text);
    // The file that ends inside a pair is not text.
    let strict = encoding_rs::EUC_KR.new_decoder_without_bom_handling();
    assert!(!transcode_strict(
        &bytes[..bytes.len() - 1],
        strict,
        &mut Vec::new()
    )?);
    Ok(())
}
