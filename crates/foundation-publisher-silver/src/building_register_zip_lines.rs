//! Shared bounded physical-line reader for building-register single-file ZIP inputs.
use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
    path::Path,
};

use anyhow::{bail, Context};
use zip::ZipArchive;

/// The longest line read from a provider's file.
const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;

/// 디렉터리를 제외한 유일한 ZIP 파일 항목의 인덱스를 반환한다.
/// # Errors
/// ZIP 항목을 읽을 수 없거나 파일이 정확히 하나가 아니면 실패한다.
pub fn single_file_entry_index<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
) -> anyhow::Result<usize> {
    let mut file_indexes = Vec::new();
    for index in 0..archive.len() {
        let entry = archive
            .by_index_raw(index)
            .with_context(|| format!("failed to inspect zip entry {index}"))?;
        if !entry.is_dir() {
            file_indexes.push(index);
        }
    }
    match file_indexes.as_slice() {
        [index] => Ok(*index),
        [] => bail!("HUB Bronze zip must contain one TXT file, found no file entries"),
        indexes => bail!(
            "HUB Bronze zip must contain one TXT file, found {} file entries",
            indexes.len()
        ),
    }
}

/// 공통 바이트 상한 안에서 원문과 실제 줄 번호를 한 줄씩 전달한다.
/// # Errors
/// ZIP 읽기·UTF-8 해석·크기 검사 또는 호출자의 처리가 실패하면 오류를 반환한다.
pub fn decode_zip_lines(
    object_path: &Path,
    max_rows: Option<usize>,
    on_line: impl FnMut(&str, u64) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    decode_zip_lines_with_limit(object_path, max_rows, MAX_LINE_BYTES, on_line)
}

fn decode_zip_lines_with_limit(
    object_path: &Path,
    max_rows: Option<usize>,
    max_line_bytes: usize,
    mut on_line: impl FnMut(&str, u64) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let file = File::open(object_path)
        .with_context(|| format!("failed to open HUB Bronze zip {}", object_path.display()))?;
    let mut archive = ZipArchive::new(file)
        .with_context(|| format!("failed to read HUB Bronze zip {}", object_path.display()))?;
    let entry_index = single_file_entry_index(&mut archive)?;
    let entry = archive
        .by_index(entry_index)
        .with_context(|| format!("failed to open zip entry {entry_index}"))?;
    let mut reader = BufReader::new(entry);
    let mut physical_line = 0_u64;
    let mut decoded = 0_usize;
    loop {
        if matches!(max_rows, Some(limit) if decoded >= limit) {
            break;
        }
        let mut line = String::new();
        // Limit allocation before read_line sees an arbitrarily long provider row.
        let mut bounded = (&mut reader).take(u64::try_from(max_line_bytes)? + 2);
        let read = bounded
            .read_line(&mut line)
            .with_context(|| format!("failed to read line {}", physical_line.saturating_add(1)))?;
        if read == 0 {
            break;
        }
        physical_line = physical_line
            .checked_add(1)
            .context("ZIP physical line number overflow")?;
        if !line.ends_with('\n') && !reader.fill_buf()?.is_empty() {
            bail!("ZIP source line {physical_line} exceeds byte bound");
        }
        if line.ends_with('\n') {
            line.pop();
            if line.ends_with('\r') {
                line.pop();
            }
        }
        if line.len() > max_line_bytes {
            bail!("ZIP source line {physical_line} exceeds byte bound");
        }
        if line.trim().is_empty() {
            continue;
        }
        on_line(&line, physical_line)?;
        decoded = decoded
            .checked_add(1)
            .context("ZIP decoded row count overflow")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn zip_with(path: &Path, content: &[u8]) -> anyhow::Result<()> {
        let mut archive = zip::ZipWriter::new(File::create(path)?);
        archive.start_file("one.txt", zip::write::SimpleFileOptions::default())?;
        archive.write_all(content)?;
        archive.finish()?;
        Ok(())
    }

    #[test]
    fn tiny_line_budget_rejects_before_callback_and_preserves_physical_blank_ordinal(
    ) -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("lines.zip");
        zip_with(&path, b"\r\nabc\r\n12345\n")?;
        let mut seen = Vec::new();
        let error = decode_zip_lines_with_limit(&path, None, 4, |line, ordinal| {
            seen.push((line.to_owned(), ordinal));
            Ok(())
        })
        .err()
        .context("line larger than four bytes must fail")?;
        assert!(error.to_string().contains("exceeds byte bound"));
        assert_eq!(seen, [("abc".to_owned(), 2)]);
        Ok(())
    }
}
