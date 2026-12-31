//! A dataset folder that gives one section of a document: no table holds it.
//!
//! The SQL returns a row for each place that has a value. This module packs the row's columns into the value's one text,
//! here and in no SQL file, holds each value to the folder's JSON Schema, and leaves a 시도's rows in a file for the writer
//! of the document's files. What it shapes counts by the engine's one version ([`super::CODE_VERSION`]).

use std::path::Path;

use anyhow::{bail, ensure, Context};
use duckdb::Connection;
use foundation_shared_kernel::pnu::sido_range;
use serde::Deserialize;
use serde_json::Value;

use super::{DatasetStage, Definition, Output, Split};
use crate::{
    duckdb_parquet_stage::each_json_row,
    kind_versions_parts::build_in_parts,
    kind_versions_stage::{fill, sql_dir, KindVersionsStage},
};

/// The column of the value: the JSON text a document's file holds for the place.
pub(super) const VALUE: &str = "value";

/// The columns of `built`, by the key of the document's files.
pub(super) const BUILT_COLUMNS: &str =
    "place_unit VARCHAR, place_id VARCHAR, value VARCHAR, other_source BOOLEAN";

/// A value is its place's, whichever number the source wrote it under.
const BUILD_SQL: &str = "\
INSERT INTO built BY NAME \
WITH @parcels@document AS (\n@sql@\n) \
SELECT place_unit, place_id, CAST(to_json(value) AS VARCHAR) AS value, other_source \
FROM (SELECT place_id, @value@ AS value, @other_source@ AS other_source FROM document) \
JOIN (SELECT place_id, place_unit FROM served) USING (place_id) WHERE @targets@";

/// The file of a document a section goes to: what a day changes lies apart from what seldom does.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DocumentFile {
    /// What a month or a year changes.
    Slow,
    /// What a day changes.
    Daily,
}

/// What a folder says of its section beside the SQL.
#[derive(Debug)]
pub struct Section {
    /// What it is called.
    pub title: String,
    /// The file it goes to.
    pub file: DocumentFile,
    /// The inputs a value is from when its row says `other_source`.
    pub other_sources: Vec<String>,
    /// Whether the source has a row of every lot.
    pub every_parcel: bool,
    /// Whether the value is an object, its fields the SQL's columns.
    object: bool,
    schema: jsonschema::Validator,
}

impl Section {
    /// # Errors
    /// The definition names what only a table has, an other source that is no input, or a `value` that is no JSON Schema.
    pub(super) fn of(definition: &Definition) -> anyhow::Result<Self> {
        let title = definition.title.clone().context("a section has a title")?;
        let file = definition.file.context("a section goes to a file")?;
        let value = definition.value.as_ref().context("a section has a value")?;
        ensure!(
            definition.key.is_empty()
                && definition.split == Split::Sido
                && definition.removed_when.is_none()
                && definition.parcel.is_none()
                && definition.renumbering_reissues.is_empty(),
            "{title} is a section of a document: its key is the place, and no table holds it"
        );
        for name in &definition.other_sources {
            ensure!(
                definition.reads.contains_key(name),
                "{title}: the other source {name} is no input"
            );
        }
        let schema = jsonschema::validator_for(value)
            .map_err(|error| anyhow::anyhow!("{title}: its value is no JSON Schema: {error}"))?;
        Ok(Self {
            title,
            file,
            other_sources: definition.other_sources.clone(),
            every_parcel: definition.every_parcel,
            object: value["type"] == "object",
            schema,
        })
    }

    /// The statement of [`KindVersionsStage::build`], but for what the run fills in.
    pub(super) fn build_sql(&self) -> String {
        let (own, other_source) = if self.other_sources.is_empty() {
            ("place_id", "false")
        } else {
            ("place_id, other_source", "other_source")
        };
        let fields = format!("struct_pack(*COLUMNS(* EXCLUDE ({own})))");
        let value = if self.object { fields.as_str() } else { VALUE };
        fill(
            BUILD_SQL,
            &[("value", value), ("other_source", other_source)],
        )
    }

    /// Refuses `built` when a value is not what the schema says.
    fn hold(&self, connection: &Connection) -> anyhow::Result<()> {
        let mut refused = 0_u64;
        let mut first = None;
        each_json_row(
            connection,
            "SELECT place_id, CAST(value AS JSON) AS value FROM built",
            |row| {
                let row: Value = serde_json::from_str(&row).context("a row is not JSON")?;
                if let Err(why) = self.schema.validate(&row[VALUE]) {
                    refused += 1;
                    first.get_or_insert_with(|| {
                        format!("{}: {why} at {}", row["place_id"], why.instance_path())
                    });
                }
                Ok(())
            },
        )?;
        ensure!(
            refused == 0,
            "{}: {refused} values are not what its folder says, the first of place {}",
            self.title,
            first.unwrap_or_default()
        );
        Ok(())
    }
}

impl DatasetStage {
    /// What the folder says of its section; `None` of one that writes a table.
    #[must_use]
    pub const fn section(&self) -> Option<&Section> {
        match &self.output {
            Output::Section(section) => Some(section),
            Output::Table { .. } => None,
        }
    }

    /// Builds the section of the places born in `sido`, as `load_region` left them, and writes its rows to the Parquet
    /// file `file` in the order of the document's key; returns how many.
    ///
    /// Of a 시도 built `whole` they are the places that have a value, and one without a row has none. Else they are the
    /// places `targets` names, and one whose value went has a row of no value.
    ///
    /// # Errors
    /// Refuses, writing nothing, a folder that writes a table, a place with two values, a value that says nothing, one
    /// its schema refuses and what the folder's own checks do.
    pub fn section_rows(
        &self,
        connection: &Connection,
        sido: &str,
        whole: bool,
        file: &Path,
    ) -> anyhow::Result<u64> {
        let Output::Section(section) = &self.output else {
            bail!("{} is a table, not a section", self.output.name());
        };
        let title = &section.title;
        // The stamps are a table's: a document's files say what they were built from once, for every row.
        build_in_parts(self, connection, whole, "0", "0")?;
        let (twice, nothing): (i64, i64) = connection.query_row(
            "SELECT count(*) - count(DISTINCT place_id), \
               count(*) FILTER (WHERE coalesce(value, 'null') IN ('null', '[]', '{}')) FROM built",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        ensure!(
            twice == 0 && nothing == 0,
            "{title}: 시도 {sido} has {twice} values more than places, and {nothing} that say nothing"
        );
        section.hold(connection)?;
        for check in self.result_checks() {
            let breaches: i64 = connection.query_row(&check.sql, [], |row| row.get(0))?;
            ensure!(
                breaches == 0,
                "{title}: 시도 {sido} breaks {}, {breaches} times",
                check.name
            );
        }
        let rows = if whole {
            "SELECT place_unit, place_id, value, other_source FROM built".to_owned()
        } else {
            let of_sido =
                sido_range("t.place_unit", sido).with_context(|| format!("{sido:?} is no 시도"))?;
            format!(
                "SELECT t.place_unit, t.place_id, b.value, coalesce(b.other_source, false) AS other_source \
                 FROM targets t LEFT JOIN built b USING (place_id) WHERE {of_sido}"
            )
        };
        let file = sql_dir(file)?;
        connection.execute_batch(&format!(
            "COPY ({rows} ORDER BY place_unit, place_id) TO '{file}' (FORMAT parquet, COMPRESSION zstd);"
        ))?;
        Ok(connection.query_row(
            &format!("SELECT count(*)::UBIGINT FROM read_parquet('{file}')"),
            [],
            |row| row.get(0),
        )?)
    }
}
