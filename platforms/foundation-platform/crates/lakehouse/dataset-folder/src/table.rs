//! A folder that reads a source's file into the table its place names.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    iter,
};

use anyhow::{ensure, Context};
use serde_json::{json, Map, Value};

use crate::{Column, Definition, Kind, Place, Read, Stamps};

/// The parts of a lot in the building HUB's files, by the names every table of one gives them: its `pnu` is composed of them.
const LOT: [&str; 5] = ["sigungu_cd", "bjdong_cd", "san_gubun", "bonbeon", "bubeon"];

impl Stamps {
    /// The columns the load adds.
    const fn columns(self) -> &'static [&'static str] {
        match self {
            Self::HubRelease => &[
                "pnu",
                "vintage",
                "source_record_id",
                "source_part_id",
                "source_line_number",
                "source_snapshot_id",
                "ingested_at_utc",
                "row_state",
            ],
            Self::VworldRelease => &[
                "source_record_id",
                "source_snapshot_id",
                "ingested_at_utc",
                "row_state",
            ],
        }
    }

    /// The tables the load reads beside the file: the codes by which a lot is composed, or a release known to be whole.
    const fn reads(self) -> &'static [&'static str] {
        match self {
            Self::HubRelease => &[
                "silver.legal_dong_code_change",
                "silver.sigungu_crosswalk",
                "silver.legal_dong_code",
            ],
            Self::VworldRelease => &["silver.legal_dong_code", "silver.legal_dong_code_change"],
        }
    }

    /// What the slug of its sources starts with.
    const fn provider(self) -> &'static str {
        match self {
            Self::HubRelease => "hubgokr__",
            Self::VworldRelease => "vworldkr__",
        }
    }
}

/// The table, held to what its source's file can give.
#[derive(Debug)]
pub struct Table<'a> {
    /// The name without its layer.
    name: &'a str,
    definition: &'a Definition,
    stamps: Stamps,
    /// The source's slug.
    source: &'a str,
    /// The file within the ZIP.
    member: &'a str,
}

impl<'a> Table<'a> {
    /// The table of the folder at `place` under `datasets/`.
    ///
    /// # Errors
    /// The place names no table, or the folder says less, or other, than a table of its source's files needs: one source
    /// with its file's name, each column with its place and its meaning, every place of a line said once, a key of its own
    /// columns, and a column of the lot.
    pub fn of(place: &'a str, definition: &'a Definition) -> anyhow::Result<Self> {
        let name = place
            .strip_prefix("silver/")
            .filter(|name| is_plain(name))
            .context("a table read from a source's file is datasets/silver/<its name>, in words joined by _")?;
        let stamps = definition.stamps.context("it says its stamps")?;
        let (source, member) = match &definition.reads.iter().collect::<Vec<_>>()[..] {
            [(
                name,
                Read {
                    bronze: Some(source),
                    member: Some(member),
                    table: None,
                    ..
                },
            )] if *name == "file" => (source.as_str(), member.as_str()),
            _ => anyhow::bail!("it reads `file`: a `bronze` source and its `member`"),
        };
        ensure!(
            source.strip_prefix(stamps.provider()).is_some_and(is_plain),
            "{source} is no source of {stamps:?}"
        );
        let table = Self {
            name,
            definition,
            stamps,
            source,
            member,
        };
        ensure!(
            definition.run.as_ref().is_none_or(|run| {
                run.changes_within_hours.is_some()
                    && run.size.is_none()
                    && run.called.is_none()
                    && !run.keeps
                    && !run.says_of_a_load()
            }),
            "its lane says within how many hours its source changes, and nothing else"
        );
        table.says_every_cell()?;
        table.is_keyed_by_its_columns()?;
        Ok(table)
    }

    fn columns(&self) -> impl Iterator<Item = (&str, &Column)> {
        let columns = self.definition.columns.iter();
        columns.map(|(name, column)| (name.as_str(), column))
    }

    /// Refuses a column without its place or meaning, and a line of which a cell is said twice or never.
    fn says_every_cell(&self) -> anyhow::Result<()> {
        let mut places = self
            .definition
            .unused
            .keys()
            .copied()
            .collect::<BTreeSet<_>>();
        let (unused, mut names) = (places.len(), BTreeSet::new());
        for (name, column) in self.columns() {
            ensure!(
                is_plain(name) && !self.stamps.columns().contains(&name),
                "{name} is no name of a source's column"
            );
            let said =
                |text: &Option<String>| text.as_ref().is_some_and(|text| !text.trim().is_empty());
            ensure!(said(&column.meaning), "{name} says no meaning");
            let (own, kind) = match (&column.from, self.stamps) {
                (Some(Place::At(at)), Stamps::HubRelease) => {
                    (places.insert(*at), column.kind.is_none())
                }
                (Some(Place::Named(header)), Stamps::VworldRelease) => (names.insert(header), true),
                _ => anyhow::bail!("{name} says no place such a file has"),
            };
            ensure!(own, "{name} is read from where another is");
            ensure!(kind, "{name} is text, as every cell of such a file");
            ensure!(
                !column.required,
                "{name}: the load says which columns a row must have"
            );
        }
        ensure!(
            unused + self.definition.columns.len() == self.width()
                && (self.stamps == Stamps::VworldRelease || places.into_iter().eq(0..self.width()))
                && self.definition.unused.keys().all(|at| *at < self.width())
                && self
                    .definition
                    .unused
                    .values()
                    .all(|what| !what.trim().is_empty()),
            "columns and unused are not every cell of a line, each once"
        );
        Ok(())
    }

    fn is_keyed_by_its_columns(&self) -> anyhow::Result<()> {
        let Definition {
            key,
            as_of,
            columns,
            ..
        } = self.definition;
        ensure!(
            !key.is_empty()
                && key.iter().collect::<BTreeSet<_>>().len() == key.len()
                && key
                    .iter()
                    .chain(as_of)
                    .all(|name| columns.contains_key(name)),
            "the key and the as_of are its columns, each once"
        );
        let lot: &[&str] = match self.stamps {
            Stamps::HubRelease => &LOT,
            Stamps::VworldRelease => &["pnu"],
        };
        ensure!(
            lot.iter().all(|name| columns.contains_key(*name)),
            "it has the columns of its lot, {lot:?}"
        );
        Ok(())
    }

    /// How many cells a line has.
    fn width(&self) -> usize {
        self.definition.columns.len() + self.definition.unused.len()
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

    fn title(&self) -> &str {
        self.definition.title.as_deref().unwrap_or_default()
    }

    /// Its constant.
    pub(crate) fn constant(&self) -> String {
        let (function, more) = match self.stamps {
            Stamps::HubRelease => ("hub_release", ""),
            Stamps::VworldRelease => ("vworld_release", "_typed"),
        };
        let mut columns = String::new();
        for (name, column) in self.columns() {
            let text = if more.is_empty() {
                format!("{name:?}")
            } else {
                let kind = column.kind.unwrap_or(Kind::String).to_string();
                format!("({name:?}, {kind:?})")
            };
            writeln!(columns, "        {text},").unwrap_or_default();
        }
        let key = self
            .definition
            .key
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        // A lot's rows lie together, by what tells them apart.
        let second = self.definition.as_of.as_deref().into_iter();
        let second = second
            .chain(key.iter().copied())
            .find(|name| *name != "pnu");
        let order = iter::once("pnu").chain(second).collect::<Vec<_>>();
        format!(
            "/// {title}.\npub const {constant}: LakehouseTableContract = {function}_table(\n    \
             TableName::new({name:?}),\n    &{key:?},\n    &{order:?},\n    \
             &{function}_columns::<{named}, {all}>([\n{columns}    ]),\n);\n\n",
            title = self.title(),
            constant = self.constant_name(),
            name = self.name(),
            named = self.definition.columns.len(),
            all = self.definition.columns.len() + self.stamps.columns().len(),
        )
    }

    /// The name its lane goes by in a run's settings and its evidence.
    fn id(&self) -> String {
        self.name.replace('_', "-")
    }

    fn export(&self) -> String {
        format!("export-{}-silver-handoff", self.id())
    }

    /// The header of its source's file, each name with the column read from it; none for a file without one.
    fn header(&self) -> Vec<(&str, Option<&str>)> {
        if self.stamps == Stamps::HubRelease {
            return Vec::new();
        }
        let mut columns = self.columns();
        let mut next = || {
            columns.find_map(|(name, column)| match &column.from {
                Some(Place::Named(header)) => Some((header.as_str(), Some(name))),
                _ => None,
            })
        };
        let unused = &self.definition.unused;
        (0..self.width())
            .map_while(|at| {
                unused
                    .get(&at)
                    .map(|what| (what.as_str(), None))
                    .or_else(&mut next)
            })
            .collect()
    }

    /// Its lane's constant, when it is one.
    pub(crate) fn lane_constant(&self) -> String {
        if self.definition.run.is_none() {
            return String::new();
        }
        let (mut header, mut columns) = (String::new(), String::new());
        for (name, column) in self.header() {
            write!(header, "\n            {name:?},").unwrap_or_default();
            write!(columns, "\n            {column:?},").unwrap_or_default();
        }
        format!(
            "    FolderLane {{\n        id: {id:?},\n        table: &{table},\n        export: {export:?},\n        \
             env_prefix: {prefix:?},\n        member: {member:?},\n        header: &[{header}],\n        \
             columns: &[{columns}],\n        \
             source_document: {document:?},\n    }},\n",
            id = self.id(),
            table = self.constant_name(),
            export = self.export(),
            prefix = format!("FOUNDATION_PLATFORM_{}", self.name.to_ascii_uppercase()),
            member = self.member,
            document = self.source_document().to_string(),
        )
    }

    /// What its lane reads its source by, when it is one: a code version counts it (`code_versions.py`).
    pub(crate) fn source(&self) -> Option<Value> {
        self.definition.run.as_ref()?;
        let header = self.header().into_iter().collect::<BTreeMap<_, _>>();
        let mut source = json!({"document": self.source_document()});
        if !header.is_empty() {
            source["header"] = json!(header);
        }
        Some(source)
    }

    /// What the refresh and the export read of a lane (`silver_refresh/lane.rs`, `hub_register_silver_export`).
    fn source_document(&self) -> Value {
        let mut document = json!({
            "schema_version": 1,
            "source": format!("bronze/source={}", self.source),
            "handoff_prefix": format!("work/{}", self.source),
            "handoff_suffix": ".parquet",
        });
        let mut refresh = json!({
            "lane": self.id(),
            "table": self.name(),
            "export": self.export(),
            // A bucket of the key is compared and committed by itself.
            "compare": {"bucket_prefix_length": 2},
        });
        match self.stamps {
            Stamps::HubRelease => {
                let mut columns = Map::new();
                for (name, column) in self.columns() {
                    if let Some(Place::At(at)) = column.from {
                        columns.insert(name.to_owned(), json!({"index": at}));
                    }
                }
                document["inner_file"] = json!(self.member);
                document["csv_delimiter"] = json!("|");
                document["encoding"] = json!("utf-8");
                document["has_header"] = json!(false);
                document["column_count"] = json!(self.width());
                document["columns"] = Value::Object(columns);
                document["unused"] = json!(self.definition.unused.iter().collect::<Vec<_>>());
                document["handoff_layout"] = json!("manifest_parts");
                document["rows_per_part"] = json!(1_000_000);
                document["max_row_bytes"] = json!(1_048_576);
                refresh["roles"] = json!({"source": self.source});
            }
            Stamps::VworldRelease => {
                let member = self.member.replace('.', "\\.");
                let member = member.replace("{region}", "(?P<region>[0-9]{2})");
                let member = member.replace("{vintage}", "(?P<vintage>[0-9]{8})");
                refresh["source"] = json!(self.source);
                refresh["member_name"] = json!(format!("^{member}$"));
                refresh["completeness"] =
                    json!({"load_granularity": "sido", "regions_from": "silver.legal_dong_code"});
            }
        }
        document["silver_refresh"] = refresh;
        document
    }

    /// Its lane's job and its entry among the platform's lanes, when it is one.
    pub(crate) fn lane(&self) -> Option<(String, Value)> {
        self.definition.run.as_ref()?;
        let mut entry = json!({
            "role": format!("silver-{}", self.id()),
            "command": "run-silver-refresh",
            "size": "xlarge",
            "handover": "none",
            "state": "table",
            "secrets": [],
            "environment": {"LANE": self.id()},
            "work_dirs": ["DUCKDB_ROOT"],
        });
        if self.stamps == Stamps::VworldRelease {
            entry["editions"] = json!(true);
        }
        Some((format!("silver_refresh_{}", self.name), entry))
    }

    /// What the definitions and the grants need of its lane and the folder does not say.
    pub(crate) fn runs(&self) -> Value {
        json!({
            "job": format!("silver_refresh_{}", self.name),
            "export": self.export(),
            "sources": [self.source],
            "handoff": format!("work/{}", self.source),
            "reads": self.stamps.reads(),
        })
    }
}

/// Whether `name` is words of small letters joined by `_`, as a table's and a column's.
pub fn is_plain(name: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
    name.starts_with(|first: char| first.is_ascii_lowercase()) && name.bytes().all(allowed)
}
