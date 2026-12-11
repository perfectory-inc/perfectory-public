//! The one handoff every tile bake reads (`lakehouse_tile_bake` `ServedSummary`, `served_gold_common`
//! "The handoff"): create-only JSONL parts in one directory, each named in the summary with its row
//! count and the SHA-256 of its bytes.

use std::{
    fs::File,
    io::{BufWriter, Write as _},
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use sha2::{Digest, Sha256};

/// The served-summary schema the bake reads.
pub(crate) const SUMMARY_SCHEMA: &str = "foundation-platform.polygon_served_gold.v2";

/// One part of the handoff, as the summary records it.
#[derive(Debug, serde::Serialize)]
pub(crate) struct Part {
    pub path: String,
    pub rows: u64,
    pub sha256: String,
}

/// Writes handoff lines into create-only parts of at most `per_part` lines, numbered on from the
/// last part this writer opened.
pub(crate) struct Parts {
    directory: PathBuf,
    per_part: u64,
    next: u32,
    open: Option<(BufWriter<File>, Sha256, u64, String)>,
    written: Vec<Part>,
}

impl Parts {
    /// Parts in `directory`, which must already exist.
    pub(crate) fn new(directory: &Path, per_part: u64) -> Self {
        Self {
            directory: directory.to_path_buf(),
            per_part: per_part.max(1),
            next: 0,
            open: None,
            written: Vec::new(),
        }
    }

    /// Appends `line` (without its newline) to the open part, opening the next when it is full.
    pub(crate) fn push(&mut self, line: &str) -> anyhow::Result<()> {
        if self
            .open
            .as_ref()
            .is_some_and(|(_, _, lines, _)| *lines >= self.per_part)
        {
            self.close()?;
        }
        if self.open.is_none() {
            let name = format!("part-{:05}.jsonl", self.next);
            self.next += 1;
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.directory.join(&name))
                .with_context(|| format!("cannot create the handoff part {name}"))?;
            self.open = Some((BufWriter::new(file), Sha256::new(), 0, name));
        }
        let (file, digest, lines, _) = self.open.as_mut().context("a part is open")?;
        for bytes in [line.as_bytes(), b"\n"] {
            file.write_all(bytes)?;
            digest.update(bytes);
        }
        *lines += 1;
        Ok(())
    }

    fn close(&mut self) -> anyhow::Result<()> {
        if let Some((mut file, digest, lines, name)) = self.open.take() {
            file.flush()?;
            file.get_ref().sync_all()?;
            self.written.push(Part {
                path: name,
                rows: lines,
                sha256: format!("{:x}", digest.finalize()),
            });
        }
        Ok(())
    }

    /// Closes the open part; returns every part written, in order.
    pub(crate) fn finish(mut self) -> anyhow::Result<Vec<Part>> {
        self.close()?;
        Ok(self.written)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_fill_numbered_parts_whose_digest_is_their_bytes() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let mut parts = Parts::new(directory.path(), 2);
        for line in ["a", "b", "c"] {
            parts.push(line)?;
        }
        let parts = parts.finish()?;
        let named: Vec<_> = parts
            .iter()
            .map(|part| (part.path.as_str(), part.rows))
            .collect();
        assert_eq!(named, [("part-00000.jsonl", 2), ("part-00001.jsonl", 1)]);
        let bytes = std::fs::read(directory.path().join("part-00001.jsonl"))?;
        assert_eq!(bytes, b"c\n");
        assert_eq!(parts[1].sha256, format!("{:x}", Sha256::digest(&bytes)));
        // Create-only: a second writer over the same directory refuses the first name.
        let mut again = Parts::new(directory.path(), 2);
        assert!(again.push("d").is_err());
        Ok(())
    }
}
