//! A folder whose Silver table a stage of the publisher computes again from other tables, whole: its rows are the answer of
//! now, and the next answer takes their place.

use std::fmt::Write as _;

use anyhow::{ensure, Context};
use serde_json::{json, Value};

use crate::{
    built::{is_of_tables, kind_of},
    table::is_plain,
    Definition, Run, Split,
};

/// The publisher's command that computes one, and replaces its rows where the answer moved.
const COMMAND: &str = "run-computed-current-table";

/// The table, held to what its computation needs.
#[derive(Debug)]
pub struct Computed<'a> {
    /// The name without its layer, and what its job goes by.
    name: &'a str,
    definition: &'a Definition,
    stage: &'a str,
    run: &'a Run,
}

impl<'a> Computed<'a> {
    /// Whether the table of the folder at `place` under `datasets/` is one: a build of a Gold keeps its rows' versions.
    #[must_use]
    pub fn is_at(place: &str, definition: &Definition) -> bool {
        place.starts_with("silver/") && definition.split == Some(Split::Whole)
    }

    /// The table of the folder at `place` under `datasets/`, which has no SQL of its own (`sql` is empty).
    ///
    /// # Errors
    /// The place names no table, or the folder says less, or other, than such a table needs: its stage, the tables it reads,
    /// each column with its meaning, and a key of columns every row has.
    pub fn of(place: &'a str, definition: &'a Definition, sql: &str) -> anyhow::Result<Self> {
        let name = place
            .strip_prefix("silver/")
            .filter(|name| is_plain(name))
            .context(
                "a table computed from others is datasets/silver/<its name>, in words joined by _",
            )?;
        is_of_tables(definition)?;
        let stage = definition.stage.as_deref();
        let stage = stage.filter(|_| sql.is_empty()).context(
            "a stage computes it: no SQL of a folder is run for a table whose rows are replaced",
        )?;
        for (name, column) in &definition.columns {
            let said = column.meaning.as_ref();
            ensure!(
                is_plain(name)
                    && column.from.is_none()
                    && said.is_some_and(|text| !text.trim().is_empty()),
                "{name} is a column by its name and its meaning; the stage says where it is from"
            );
        }
        let run = definition
            .run
            .as_ref()
            .context("a table computed from others is a lane: it says its run")?;
        ensure!(
            run.changes_within_hours.is_none()
                && !run.says_of_a_load()
                && run.compared_within.is_none()
                && run.called.is_none()
                && !run.keeps,
            "its run says its size and whether each day starts it: the rest is of a load or of a build"
        );
        Ok(Self {
            name,
            definition,
            stage,
            run,
        })
    }

    /// Its name, `<layer>.<table>`.
    #[must_use]
    pub fn name(&self) -> String {
        format!("silver.{}", self.name)
    }

    /// The name of its constant in Rust.
    #[must_use]
    pub fn constant_name(&self) -> String {
        format!("SILVER_{}", self.name.to_ascii_uppercase())
    }

    /// Its constant.
    pub(crate) fn constant(&self) -> String {
        let Definition {
            title,
            key,
            sort,
            rules,
            columns,
            ..
        } = self.definition;
        let mut said = String::new();
        for (name, column) in columns {
            let (kind, required) = (kind_of(column).to_string(), column.required);
            writeln!(said, "        column(({name:?}, {kind:?}, {required})),").unwrap_or_default();
        }
        format!(
            "/// {title}.\npub const {constant}: LakehouseTableContract = loaded_table(\n    TableName::new({name:?}),\n    \
             None,\n    LakehouseRowVersions::Replaced {{\n        key: LakehouseRowKey::Columns(&{key:?}),\n    }},\n    \
             &[],\n    &{sort:?},\n    LakehouseWriteDistribution::Hash,\n    &{rules:?},\n    \
             LakehouseLoadUnit::Derived,\n    &[\n{said}    ],\n);\n\n",
            title = title.as_deref().unwrap_or_default(),
            constant = self.constant_name(),
            name = self.name(),
            sort = if sort.is_empty() { key } else { sort },
        )
    }

    /// The constant of its computation.
    pub(crate) fn computation(&self) -> String {
        let reads = self.definition.reads.values();
        let mut inputs = String::new();
        for table in reads.filter_map(|read| read.table.as_deref()) {
            write!(inputs, "TableName::new({table:?}), ").unwrap_or_default();
        }
        format!(
            "    ComputedCurrentTable {{\n        contract: &{contract},\n        inputs: &[{inputs}],\n        stage: \
             {stage:?},\n        follows_day: {day},\n    }},\n",
            contract = self.constant_name(),
            inputs = inputs.trim_end_matches(", "),
            stage = self.stage,
            day = self.run.each_day,
        )
    }

    /// Its lane's job and its entry among the platform's lanes.
    pub(crate) fn lane(&self) -> (String, Value) {
        let mut entry = json!({
            "role": self.name.replace('_', "-"),
            "command": COMMAND,
            "size": self.run.size.as_deref().unwrap_or(Run::SIZE),
            "handover": "none",
            "state": "table",
            "secrets": [],
            "environment": {"TABLE": self.name()},
            "work_dirs": [],
            "write_prefixes": [],
        });
        if self.run.each_day {
            entry["beat"] = json!({
                "every": "day",
                "at": format!(
                    "industrial_complex_lakehouse_contracts.json#/contracts/{}/computed/day",
                    self.name()
                ),
                "reason": "Its rows follow the day in Korea: its table's contract says when that moves.",
            });
        }
        (self.name.to_owned(), entry)
    }

    /// What its definition needs of its lane and the folder does not say.
    pub(crate) fn runs(&self) -> Value {
        json!({
            "job": self.name,
            "computed_by": COMMAND,
            "made_by": self.definition.stage_file(),
        })
    }
}

#[cfg(test)]
mod tests;
