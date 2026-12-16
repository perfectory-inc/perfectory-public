//! 전유공용면적 Silver rows as Parquet handoff parts under an R2 manifest, the layout the hub
//! part lanes load part by part and resume (root ADR-0391 addendum; ADR-0092, ADR-0357).
//!
//! The manifest is the one `silver_refresh::validate_manifest` checks: every part full but the
//! last, named `part-NNNN.parquet` under one `run=`, rows that add up, published after the
//! last part so a reader never sees an incomplete release. A part is the rows' JSON Lines, each
//! naming its part, written as Parquet by `DuckDB` (`json_lines_parquet`) into a local file and
//! then copied to its object, as the HUB parts are (W138).

use std::{fs, path::PathBuf};

use anyhow::{ensure, Context};
use foundation_publisher_silver::{
    json_lines_parquet::JsonLinesParquet,
    silver_handoff_io::{HandoffSink, OutputSink},
};
use lakehouse_application::{
    building_register_unit_area_silver_part_row_to_jsonl, BuildingRegisterUnitAreaSilverRow,
};
use lakehouse_domain::SILVER_BUILDING_REGISTER_UNIT_AREAS;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub(super) struct Part {
    pub object_key: String,
    pub rows: u64,
    pub bytes: u64,
}

/// The manifest's fields, the hub engine's `Report` without its layout-only counters.
#[derive(Debug, Serialize)]
struct Manifest<'a> {
    schema_version: u32,
    status: &'static str,
    input_object_key: &'a str,
    source_snapshot_id: &'a str,
    output_object_prefix: &'a str,
    vintage: &'a str,
    rows_per_part: u64,
    rows_read: u64,
    rows_emitted: u64,
    rejected_rows: u64,
    pnu_ok: u64,
    pnu_bad: u64,
    parts: &'a [Part],
}

/// Where a release's parts and manifest go, from the lane's handoff prefix and the ZIP's name.
pub(super) struct Layout {
    pub prefix: String,
    pub input_object_key: String,
    pub source_snapshot_id: String,
    pub vintage: String,
    pub rows_per_part: u64,
    /// `run=<id>`: the parts of one export, never mixed with another's.
    pub attempt: String,
}

impl Layout {
    fn stem(&self) -> anyhow::Result<&str> {
        self.input_object_key
            .rsplit('/')
            .next()
            .and_then(|name| name.strip_suffix(".zip"))
            .filter(|stem| !stem.is_empty())
            .context("the unit-area input object must name a ZIP")
    }

    pub fn manifest_key(&self) -> anyhow::Result<String> {
        Ok(format!("{}/{}/manifest.json", self.prefix, self.stem()?))
    }

    fn part_key(&self, number: usize) -> anyhow::Result<String> {
        Ok(format!(
            "{}/{}/{}/part-{number:04}.parquet",
            self.prefix,
            self.stem()?,
            self.attempt
        ))
    }
}

/// One part being written: its local file and the object it goes to.
struct OpenPart {
    writer: JsonLinesParquet,
    path: PathBuf,
    key: String,
    rows: u64,
}

/// Writes rows into parts of `rows_per_part` and, on `finish`, the manifest after the last part.
pub(super) struct PartWriter<O> {
    layout: Layout,
    open: O,
    /// Where a part is written before it is copied to its object.
    directory: tempfile::TempDir,
    current: Option<OpenPart>,
    parts: Vec<Part>,
    pnu_ok: u64,
    rows: u64,
}

impl<O: FnMut(&OutputSink) -> anyhow::Result<HandoffSink>> PartWriter<O> {
    pub fn new(layout: Layout, open: O) -> anyhow::Result<Self> {
        ensure!(layout.rows_per_part > 0, "a part holds at least one row");
        ensure!(
            layout.prefix.starts_with("work/") && !layout.prefix.ends_with('/'),
            "the handoff prefix must be a work/ key prefix"
        );
        layout.stem()?;
        Ok(Self {
            layout,
            open,
            directory: tempfile::Builder::new()
                .prefix(".unit-area-parts-")
                .tempdir()
                .context("failed to make the unit-area part directory")?,
            current: None,
            parts: Vec::new(),
            pnu_ok: 0,
            rows: 0,
        })
    }

    pub fn write_rows(
        &mut self,
        mut rows: &[BuildingRegisterUnitAreaSilverRow],
    ) -> anyhow::Result<()> {
        while !rows.is_empty() {
            if self
                .current
                .as_ref()
                .is_none_or(|part| part.rows >= self.layout.rows_per_part)
            {
                self.finish_part()?;
                let number = self.parts.len() + 1;
                let key = self.layout.part_key(number)?;
                let path = self
                    .directory
                    .path()
                    .join(format!("part-{number:04}.parquet"));
                self.current = Some(OpenPart {
                    writer: JsonLinesParquet::new(
                        &SILVER_BUILDING_REGISTER_UNIT_AREAS,
                        path.clone(),
                        None,
                    )?,
                    path,
                    key,
                    rows: 0,
                });
            }
            let part = self.current.as_mut().context("no open part")?;
            let room = usize::try_from(self.layout.rows_per_part - part.rows)?;
            let (now, rest) = rows.split_at(room.min(rows.len()));
            for row in now {
                let line = building_register_unit_area_silver_part_row_to_jsonl(row, &part.key)
                    .context("failed to serialize a unit-area part row")?;
                part.writer.write_line(&line)?;
            }
            let written = u64::try_from(now.len())?;
            part.rows += written;
            self.rows += written;
            self.pnu_ok += u64::try_from(now.iter().filter(|row| row.pnu.is_some()).count())?;
            rows = rest;
        }
        Ok(())
    }

    fn finish_part(&mut self) -> anyhow::Result<()> {
        if let Some(mut part) = self.current.take() {
            part.writer
                .flush()
                .context("failed to finish a unit-area handoff part")?;
            let mut sink = (self.open)(&OutputSink::R2Object(part.key.clone()))?;
            let mut file = fs::File::open(&part.path)
                .with_context(|| format!("failed to open {}", part.path.display()))?;
            std::io::copy(&mut file, &mut sink).context("failed to write a unit-area part")?;
            drop(file);
            let bytes = sink.finish()?;
            fs::remove_file(&part.path)
                .with_context(|| format!("failed to remove {}", part.path.display()))?;
            self.parts.push(Part {
                object_key: part.key,
                rows: part.rows,
                bytes,
            });
        }
        Ok(())
    }

    /// Publishes the manifest; `lines_read` is the source lines the rows came from, one row each.
    pub fn finish(mut self, lines_read: u64) -> anyhow::Result<Vec<Part>> {
        self.finish_part()?;
        ensure!(
            self.rows > 0 && self.rows == lines_read,
            "the unit-area export wrote {} rows from {lines_read} source lines; a line is one row",
            self.rows
        );
        let manifest = Manifest {
            schema_version: 1,
            status: "complete",
            input_object_key: &self.layout.input_object_key,
            source_snapshot_id: &self.layout.source_snapshot_id,
            output_object_prefix: &self.layout.prefix,
            vintage: &self.layout.vintage,
            rows_per_part: self.layout.rows_per_part,
            rows_read: lines_read,
            rows_emitted: self.rows,
            rejected_rows: 0,
            pnu_ok: self.pnu_ok,
            pnu_bad: self.rows - self.pnu_ok,
            parts: &self.parts,
        };
        let mut sink = (self.open)(&OutputSink::R2Object(self.layout.manifest_key()?))?;
        serde_json::to_writer(&mut sink, &manifest)?;
        sink.finish()?;
        Ok(self.parts)
    }
}
