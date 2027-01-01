//! A folder whose SQL builds the table its place names from other tables, in one pass.

use std::{collections::BTreeSet, fmt::Write as _};

use anyhow::{ensure, Context};
use serde_json::{json, Value};

use crate::{table::is_plain, Column, Definition, Kind, Run, Split};

/// The columns the build writes beside the folder's own, after them where the folder does not say their place.
const STAMPS: [(&str, Kind); 2] = [
    ("source_snapshot_id", Kind::String),
    ("published_at_utc", Kind::Timestamp),
];
/// The columns that keep a table's versions, which are made from its shape (`gold_versions_table`).
const OF_VERSIONS: [&str; 2] = ["version_seq", "row_state"];
/// The name the SQL reads a number's place by, and the tables behind it (`place_door::door_sql`).
const DOOR: &str = "door";
const BEHIND_THE_DOOR: [&str; 3] = [
    "gold.place_id_registry",
    "gold.place_number",
    "silver.legal_dong_code_current",
];

/// The table, held to what its build needs.
#[derive(Debug)]
pub struct Built<'a> {
    /// The name without its layer.
    name: &'a str,
    /// The folder's place under `datasets/`.
    place: &'a str,
    definition: &'a Definition,
    run: &'a Run,
    /// Whether its SQL reads [`DOOR`].
    through_door: bool,
}

impl<'a> Built<'a> {
    /// The table of the folder at `place` under `datasets/`, whose SQL is `sql`.
    ///
    /// # Errors
    /// The place names no table, or the folder says less, or other, than a table built whole needs: the tables it reads
    /// with their columns, each column of its own with its meaning or the name a table it reads has for it, and a key of
    /// columns every row has.
    pub fn of(place: &'a str, definition: &'a Definition, sql: &str) -> anyhow::Result<Self> {
        let name = place
            .strip_prefix("gold/")
            .filter(|name| is_plain(name))
            .context(
                "a table built from others is datasets/gold/<its name>, in words joined by _",
            )?;
        ensure!(
            definition.split == Some(Split::Whole),
            "{name} is built whole: no other way is there yet"
        );
        ensure!(
            definition.stamps.is_none()
                && definition.as_of.is_none()
                && definition.unused.is_empty(),
            "{name}: stamps, as_of and unused are of a source's file"
        );
        let reads = &definition.reads;
        ensure!(
            !reads.is_empty()
                && reads
                    .values()
                    .all(|read| read.table.is_some() && !read.columns.is_empty()),
            "{name} reads tables, by the columns it names"
        );
        let run = definition
            .run
            .as_ref()
            .context("a table built from others is a lane: it says its run ({} when there is nothing to say)")?;
        ensure!(
            run.changes_within_hours.is_none(),
            "{name} changes when the tables it reads do"
        );
        let built = Self {
            name,
            place,
            definition,
            run,
            through_door: words(sql).any(|word| word == DOOR),
        };
        built.says_every_column()?;
        Ok(built)
    }

    fn says_every_column(&self) -> anyhow::Result<()> {
        let Definition {
            reads,
            columns,
            key,
            ..
        } = self.definition;
        let handed = reads
            .values()
            .flat_map(|read| &read.columns)
            .collect::<BTreeSet<_>>();
        for (name, column) in columns {
            ensure!(
                is_plain(name) && !OF_VERSIONS.contains(&name.as_str()),
                "{name} is no name of a built table's column"
            );
            ensure!(
                column.from.is_none(),
                "{name}: the SQL says where it is from"
            );
            let said = column.meaning.as_ref();
            ensure!(
                said.map_or_else(|| handed.contains(name), |text| !text.trim().is_empty()),
                "{name} says no meaning, and no table it reads has a column of the name"
            );
            let stamp = STAMPS.iter().find(|(stamp, _)| stamp == name);
            ensure!(
                stamp.is_none_or(|(_, kind)| column.required && kind_of(column) == *kind),
                "{name} is the build's to write: a required {stamp:?}"
            );
        }
        ensure!(
            !key.is_empty()
                && key.iter().collect::<BTreeSet<_>>().len() == key.len()
                && key
                    .iter()
                    .all(|name| columns.get(name).is_some_and(|column| column.required)),
            "the key is its columns every row has, each once"
        );
        Ok(())
    }

    /// Its name, `<layer>.<table>`.
    #[must_use]
    pub fn name(&self) -> String {
        format!("gold.{}", self.name)
    }

    /// The name of its constant in Rust.
    #[must_use]
    pub fn constant_name(&self) -> String {
        format!("GOLD_{}", self.name.to_ascii_uppercase())
    }

    /// Its constant: what one current row is. The table that keeps its versions is made from it.
    pub(crate) fn constant(&self) -> String {
        let Definition {
            title,
            key,
            rules,
            columns,
            ..
        } = self.definition;
        let own = columns
            .iter()
            .map(|(name, column)| (name.as_str(), kind_of(column), column.required));
        let stamps = STAMPS
            .iter()
            .filter(|(name, _)| !columns.contains_key(*name))
            .map(|(name, kind)| (*name, *kind, true));
        let mut said = String::new();
        for (name, kind, required) in own.chain(stamps) {
            let kind = kind.to_string();
            writeln!(said, "        column(({name:?}, {kind:?}, {required})),").unwrap_or_default();
        }
        format!(
            "/// {title}.\npub const {constant}: LakehouseTableContract = built_table(\n    \
             TableName::new({name:?}),\n    &{key:?},\n    &{rules:?},\n    &[\n{said}    ],\n);\n\n",
            title = title.as_deref().unwrap_or_default(),
            constant = self.constant_name(),
            name = self.name(),
        )
    }

    /// The name its lane's role goes by.
    fn id(&self) -> String {
        self.name.replace('_', "-")
    }

    fn job(&self) -> String {
        format!("gold_{}_versions_build", self.name)
    }

    /// The publisher's command that builds it.
    fn build(&self) -> String {
        format!("build-{}-versions", self.id())
    }

    /// The tables behind the door, when its SQL goes through it, that it does not read by itself.
    fn behind_the_door(&self) -> Vec<&'static str> {
        let reads = self.definition.reads.values();
        let own = reads
            .filter_map(|read| read.table.as_deref())
            .collect::<BTreeSet<_>>();
        let behind = BEHIND_THE_DOOR.into_iter();
        behind
            .filter(|table| self.through_door && !own.contains(table))
            .collect()
    }

    /// Its build's constant.
    pub(crate) fn build_constant(&self) -> String {
        format!(
            "    FolderBuild {{\n        table: {table:?},\n        job: {job:?},\n        folder: {folder:?},\n    }},\n",
            table = self.name(),
            job = self.build(),
            folder = self.place,
        )
    }

    /// Its lane's job and its entry among the platform's lanes.
    pub(crate) fn lane(&self) -> (String, Value) {
        let entry = json!({
            "role": format!("gold-{}-versions", self.id()),
            "command": "run-gold-versions",
            "size": self.run.size.as_deref().unwrap_or(Run::SIZE),
            "handover": "none",
            "state": "table",
            "secrets": [],
            "environment": {"BUILD": self.build()},
            "work_dirs": [],
        });
        (self.job(), entry)
    }

    /// Of what the folder says (`said`), what its rows are made by: its lane's version counts this and no word more
    /// (`code_versions.py`). What a column means or the table is called makes no row, and a column's type is its contract's,
    /// which the catalog moves the table to.
    pub(crate) fn shapes(&self, said: &Value) -> Value {
        let mut shapes = json!({"table": self.name(), "sql": self.definition.sql});
        for field in ["key", "split", "reads"] {
            shapes[field] = said[field].clone();
        }
        shapes
    }

    /// What the definitions and the grants need of its lane and the folder does not say.
    pub(crate) fn runs(&self) -> Value {
        json!({"job": self.job(), "build": self.build(), "reads": self.behind_the_door()})
    }
}

fn kind_of(column: &Column) -> Kind {
    column.kind.unwrap_or(Kind::String)
}

/// The words of `sql`, its comments out.
fn words(sql: &str) -> impl Iterator<Item = &str> {
    sql.lines()
        .filter_map(|line| line.split("--").next())
        .flat_map(|line| line.split(|letter: char| !letter.is_alphanumeric() && letter != '_'))
}
