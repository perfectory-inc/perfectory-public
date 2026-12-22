//! What the 건축물대장 exports share: the Bronze zip they read, and the JSON Lines or Parquet
//! handoff they write.

use std::{
    fs::{self, File},
    io::{BufWriter, Write as _},
    path::{Path, PathBuf},
};

use anyhow::{bail, Context};
use chrono::{DateTime, Utc};
use foundation_shared_kernel::settings;
use lakehouse_domain::LakehouseTableContract;

use crate::json_lines_parquet::JsonLinesParquet;

/// The form of a handoff's files.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputFormat {
    /// One JSON object per line.
    Jsonl,
    /// The lines as the table's Parquet.
    Parquet,
}

impl OutputFormat {
    /// The setting `name`; JSON Lines when it is not set.
    ///
    /// # Errors
    /// The setting is neither `jsonl` nor `parquet`.
    pub fn from_env(name: &str) -> anyhow::Result<Self> {
        match settings::one(name)?.as_deref() {
            None | Some("jsonl") => Ok(Self::Jsonl),
            Some("parquet") => Ok(Self::Parquet),
            Some(_) => bail!("{name} must be one of jsonl, parquet"),
        }
    }

    /// The name the setting and the run summary give it.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Jsonl => "jsonl",
            Self::Parquet => "parquet",
        }
    }
}

/// The required RFC3339 instant of the setting `name`.
///
/// # Errors
/// The setting is not set or not RFC3339.
pub fn utc_from_env(name: &str) -> anyhow::Result<DateTime<Utc>> {
    let raw = settings::required(name)?;
    Ok(DateTime::parse_from_rfc3339(&raw)
        .with_context(|| format!("{name} must be an RFC3339 timestamp, not {raw}"))?
        .to_utc())
}

/// The zip of source `slug` under `root`, where monthly releases accumulate.
///
/// A pin names its exact object. Without one, only a source holding a single zip is read: the first
/// of several could be a month nobody checked. `label` names the source in a refusal.
///
/// # Errors
/// The source or the pinned object is missing, or an unpinned source holds no zip or several.
pub fn locate_zip_object(
    root: &Path,
    slug: &str,
    pinned_object: Option<&str>,
    label: &str,
) -> anyhow::Result<PathBuf> {
    let source_root = root.join("bronze").join(format!("source={slug}"));
    if !source_root.is_dir() {
        bail!(
            "{label} Bronze source directory not found: {}",
            source_root.display()
        );
    }
    if let Some(object) = pinned_object {
        let pinned = source_root.join(object);
        if !pinned.is_file() {
            bail!(
                "pinned {label} Bronze object not found: {}",
                pinned.display()
            );
        }
        return Ok(pinned);
    }
    let mut zips = Vec::new();
    for entry in fs::read_dir(&source_root)
        .with_context(|| format!("failed to read {}", source_root.display()))?
    {
        let path = entry
            .with_context(|| format!("failed to read entry in {}", source_root.display()))?
            .path();
        if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
        {
            zips.push(path);
        }
    }
    if zips.len() > 1 {
        bail!(
            "{label} Bronze source {} holds {} zips; monthly snapshots are ambiguous; \
             set the source_object pin to the exact zip to export",
            source_root.display(),
            zips.len()
        );
    }
    zips.pop()
        .with_context(|| format!("no {label} Bronze zip found in {}", source_root.display()))
}

/// The object key of `object_path`: its path under `root`, with `/`.
///
/// # Errors
/// The object is not under `root`.
pub fn bronze_object_key(root: &Path, object_path: &Path) -> anyhow::Result<String> {
    let relative = object_path.strip_prefix(root).with_context(|| {
        format!(
            "Bronze object {} must be under local Bronze root {}",
            object_path.display(),
            root.display()
        )
    })?;
    Ok(relative.to_string_lossy().replace('\\', "/"))
}

/// Writes `bytes` to `path`, making its directory.
///
/// # Errors
/// The directory or the file cannot be written.
pub fn write_file(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    make_parent(path)?;
    fs::write(path, bytes).with_context(|| format!("failed to write {}", path.display()))
}

fn make_parent(path: &Path) -> anyhow::Result<()> {
    path.parent().map_or(Ok(()), |parent| {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))
    })
}

fn create(path: &Path) -> anyhow::Result<BufWriter<File>> {
    make_parent(path)?;
    let file =
        File::create(path).with_context(|| format!("failed to create {}", path.display()))?;
    Ok(BufWriter::new(file))
}

/// A handoff of one table: its rows' JSON lines in, the files of its format out.
pub enum HandoffWriter {
    /// JSON Lines.
    Jsonl(JsonlWriter),
    /// Parquet by the table's contract.
    Parquet(Box<JsonLinesParquet>),
}

impl HandoffWriter {
    /// One file at `path`, or a directory of files of `chunk_rows` rows each, emptied first.
    ///
    /// # Errors
    /// The output cannot be made.
    pub fn new(
        contract: &'static LakehouseTableContract,
        path: &Path,
        chunk_rows: Option<usize>,
        format: OutputFormat,
    ) -> anyhow::Result<Self> {
        Ok(match format {
            OutputFormat::Jsonl => Self::Jsonl(JsonlWriter::new(path, chunk_rows)?),
            OutputFormat::Parquet => Self::Parquet(Box::new(JsonLinesParquet::new(
                contract,
                path.to_path_buf(),
                chunk_rows,
            )?)),
        })
    }

    /// Adds one row's line.
    ///
    /// # Errors
    /// The line cannot be written.
    pub fn write_line(&mut self, line: &str) -> anyhow::Result<()> {
        match self {
            Self::Jsonl(writer) => writer.write_line(line),
            Self::Parquet(writer) => writer.write_line(line),
        }
    }

    /// Finishes the files.
    ///
    /// # Errors
    /// A file cannot be finished.
    pub fn flush(&mut self) -> anyhow::Result<()> {
        match self {
            Self::Jsonl(writer) => writer.flush(),
            Self::Parquet(writer) => writer.flush(),
        }
    }
}

/// JSON Lines in one file, or in `part-NNNNNN.jsonl` files of a number of rows each.
pub struct JsonlWriter {
    /// The directory and the rows of one file, when there are several.
    parts: Option<(PathBuf, usize)>,
    /// The file being written; none before the first part's first row.
    file: Option<BufWriter<File>>,
    files: usize,
    rows: usize,
}

impl JsonlWriter {
    /// One file at `path`, or a directory of files of `chunk_rows` rows each, emptied first.
    ///
    /// # Errors
    /// The file or the directory cannot be made.
    pub fn new(path: &Path, chunk_rows: Option<usize>) -> anyhow::Result<Self> {
        let (parts, file) = if let Some(rows) = chunk_rows {
            if path.is_file() {
                bail!("the parts' output is not a directory: {}", path.display());
            }
            if path.exists() {
                fs::remove_dir_all(path)
                    .with_context(|| format!("failed to clear {}", path.display()))?;
            }
            fs::create_dir_all(path)
                .with_context(|| format!("failed to create {}", path.display()))?;
            (Some((path.to_path_buf(), rows)), None)
        } else {
            (None, Some(create(path)?))
        };
        Ok(Self {
            parts,
            file,
            files: 0,
            rows: 0,
        })
    }

    /// Adds one line.
    ///
    /// # Errors
    /// The line cannot be written, or its file cannot be made.
    pub fn write_line(&mut self, line: &str) -> anyhow::Result<()> {
        if let Some((directory, rows)) = &self.parts {
            if self.file.is_none() || self.rows >= *rows {
                self.files += 1;
                self.rows = 0;
                let next = create(&directory.join(format!("part-{:06}.jsonl", self.files)))?;
                if let Some(mut full) = self.file.replace(next) {
                    full.flush()?;
                }
            }
        }
        let file = self.file.as_mut().context("no JSON Lines file is open")?;
        file.write_all(line.as_bytes())?;
        file.write_all(b"\n")?;
        self.rows += 1;
        Ok(())
    }

    /// Adds each line of `jsonl` that is not blank.
    ///
    /// # Errors
    /// As [`write_line`](Self::write_line).
    pub fn write_jsonl(&mut self, jsonl: &str) -> anyhow::Result<()> {
        jsonl
            .lines()
            .filter(|line| !line.trim().is_empty())
            .try_for_each(|line| self.write_line(line))
    }

    /// Writes what is buffered.
    ///
    /// # Errors
    /// The file cannot be written.
    pub fn flush(&mut self) -> anyhow::Result<()> {
        if let Some(file) = self.file.as_mut() {
            file.flush()?;
        }
        Ok(())
    }
}
