//! A folder whose files a command of the publisher loads into the table its place names, by rules of its own: its SQL, or
//! how it reads a shape.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

use anyhow::{ensure, Context};
use serde_json::{json, Value};

use crate::{
    definition::{Distribution, EditionRead, Versions},
    table::is_plain,
    Column, Definition, Kind, Read, Run,
};

/// The columns that mean the same in every table: what a load writes on a row, and what is read off a shape.
const KNOWN: [&str; 13] = [
    "source_record_id",
    "source_part_id",
    "source_line_number",
    "source_snapshot_id",
    "bronze_object_key",
    "ingested_at_utc",
    "row_state",
    "geometry_srid",
    "bbox_min_x",
    "bbox_min_y",
    "bbox_max_x",
    "bbox_max_y",
    "geometry_checksum_sha256",
];
/// What the name of a file holds in the one ZIP of the nation that has a file a 시도, each named by letters.
const SIDO: &str = "{sido}";
/// The columns by which the Silver refresh tells whether a shape moved.
const SHAPE: [&str; 2] = ["geometry_wkb", "geometry_checksum_sha256"];

/// The table, held to what its contract and its lane need.
#[derive(Debug)]
pub struct Loaded<'a> {
    /// The name without its layer.
    name: &'a str,
    /// The folder's place under `datasets/`.
    place: &'a str,
    definition: &'a Definition,
    command: &'a str,
    versions: &'a Versions,
    run: &'a Run,
}

impl<'a> Loaded<'a> {
    /// The table of the folder at `place` under `datasets/`.
    ///
    /// # Errors
    /// The place names no table, or the folder says less, or other, than such a table needs: how its rows pile up and what
    /// one load brings, every column with its type and its meaning, what the command reads, and how its `pnu` is a parcel's.
    pub fn of(place: &'a str, definition: &'a Definition) -> anyhow::Result<Self> {
        let name = place
            .strip_prefix("silver/")
            .filter(|name| is_plain(name))
            .context(
                "a table a command loads is datasets/silver/<its name>, in words joined by _",
            )?;
        let command = definition.command.as_deref().unwrap_or_default();
        ensure!(
            ["run-", "export-"].iter().any(|kind| command.starts_with(kind)),
            "{command} is no command that loads: run-… is a lane, export-… the export of a Silver refresh"
        );
        ensure!(
            definition.steps.is_empty()
                && definition.functions.is_empty()
                && definition.stamps.is_none()
                && definition.as_of.is_none()
                && definition.unused.is_empty(),
            "{name}: steps and functions are a folder's SQL's, and stamps, as_of and unused are of a file whose cells it says"
        );
        let loaded = Self {
            name,
            place,
            definition,
            command,
            versions: definition
                .versions
                .as_ref()
                .context("it says its versions")?,
            run: definition.run.as_ref().context("it says its run")?,
        };
        loaded.says_every_column()?;
        loaded.says_what_it_reads()?;
        loaded.says_its_lane()?;
        Ok(loaded)
    }

    fn says_every_column(&self) -> anyhow::Result<()> {
        let Definition {
            columns,
            key,
            sort,
            partition,
            loads,
            pnu_from,
            ..
        } = self.definition;
        for (name, column) in columns {
            ensure!(is_plain(name), "{name} is no name of a column");
            ensure!(
                column.from.is_none(),
                "{name}: the command says where it is from"
            );
            let said = column.meaning.as_ref();
            ensure!(
                said.map_or_else(
                    || KNOWN.contains(&name.as_str()),
                    |text| !text.trim().is_empty()
                ),
                "{name} says no meaning"
            );
        }
        let none = Vec::new();
        let (newest_first, named) = match self.versions {
            Versions::Latest(latest) => (
                &latest.newest_first,
                latest
                    .removal
                    .iter()
                    .chain(&latest.not_content)
                    .collect::<Vec<_>>(),
            ),
            Versions::Edition(edition) => (&edition.newest_first, vec![&edition.column]),
            Versions::Events => (&none, Vec::new()),
        };
        let loads = loads.as_ref().context("it says what one load brings")?;
        let load = match (&loads.object, &loads.run) {
            (Some(column), None) => column,
            (None, Some(column)) if loads.before.is_none() && loads.after.is_none() => column,
            _ => anyhow::bail!("a load brings an object or a run, by the column that names it"),
        };
        ensure!(
            newest_first.is_empty() == matches!(self.versions, Versions::Events),
            "something orders its versions"
        );
        let every = key
            .iter()
            .chain(sort)
            .chain(newest_first)
            .chain(named)
            .chain([load]);
        for name in every {
            ensure!(columns.contains_key(name), "{name} is no column of it");
        }
        for part in partition {
            // Unquoted in YAML, `bucket(16, pk)` is two names cut at its comma.
            ensure!(
                columns.contains_key(partitioned(part)),
                "{part} parts it by no column of it: a column, or \"bucket(16, column)\" or \"truncate(2, column)\", quoted"
            );
        }
        for names in [key, sort, newest_first] {
            ensure!(
                names.iter().collect::<BTreeSet<_>>().len() == names.len(),
                "{names:?} says a column twice"
            );
        }
        ensure!(!key.is_empty(), "it says its key");
        ensure!(
            pnu_from.as_ref().map(|text| !text.trim().is_empty())
                == columns.contains_key("pnu").then_some(true),
            "a table with a pnu, and no other, says how it comes to be a parcel's (pnu_from)"
        );
        Ok(())
    }

    fn says_what_it_reads(&self) -> anyhow::Result<()> {
        let reads = &self.definition.reads;
        for (name, read) in reads {
            let from = [&read.bronze, &read.table, &read.control];
            ensure!(
                from.iter().filter(|from| from.is_some()).count() == 1
                    && read.columns.is_empty()
                    && read.delimited.is_none()
                    && (!read.head_only || read.table.is_some()),
                "{name} is a source of Bronze, a table, or what a collector wrote; the command says which columns it reads"
            );
            let by_region = read.member.is_some() && !is_of_the_nation(read);
            ensure!(
                by_region != read.regions.is_empty()
                    && read.pending.iter().all(|region| read.regions.contains(region))
                    && read.regions.iter().all(|region| {
                        region.len() == read.regions[0].len()
                            && region.bytes().all(|digit| digit.is_ascii_digit())
                    })
                    && read.regions.iter().collect::<BTreeSet<_>>().len() == read.regions.len(),
                "{name}: a member has the regions a release is made of, digits of one length and each once"
            );
        }
        ensure!(self.sources().next().is_some(), "it reads a source's files");
        let by_region = reads.values().any(|read| read.member.is_some());
        let changes = self.changes();
        ensure!(
            !by_region
                || (self.refreshes()
                    && self.sources().count() == 1 + usize::from(changes.is_some())),
            "only an export of one source, and of its `changes`, reads a file a region"
        );
        ensure!(
            changes.is_none_or(|read| read.member.is_none()),
            "the command says which files its changes are"
        );
        Ok(())
    }

    fn says_its_lane(&self) -> anyhow::Result<()> {
        let run = self.run;
        let named = [&run.called, &run.job, &run.with];
        ensure!(
            named.into_iter().flatten().all(|name| is_plain(name)) && run.compared_within.is_none(),
            "its run is called words joined by _, and its command is its export"
        );
        if run.with.is_some() {
            ensure!(
                run.called.is_none()
                    && run.job.is_none()
                    && run.size.is_none()
                    && run.changes_within_hours.is_none(),
                "the run of another table makes it: that one says the run"
            );
        } else if self.refreshes() {
            ensure!(
                run.size.is_none()
                    && run.after_whole.is_none()
                    && self.definition.contracts.is_empty(),
                "a Silver refresh has one size, and is given no contract"
            );
            ensure!(
                !run.keeps || self.sources().count() == 1,
                "what an export keeps is of one source"
            );
            let columns = &self.definition.columns;
            ensure!(
                run.same_within_metres.is_none()
                    || SHAPE.iter().all(|name| columns.contains_key(*name)),
                "a shape is compared by {SHAPE:?}"
            );
        } else {
            ensure!(
                run.job.is_some()
                    && !run.keeps
                    && run.compared_by.is_none()
                    && run.rows_per_part.is_none()
                    && run.same_within_metres.is_none(),
                "a lane of its own command says its job, and nothing of a Silver refresh"
            );
        }
        Ok(())
    }

    /// Whether the Silver refresh runs it: the command exports a release, which is then compared with the table.
    fn refreshes(&self) -> bool {
        self.command.starts_with("export-")
    }

    fn sources(&self) -> impl Iterator<Item = (&str, &str)> {
        let reads = self.definition.reads.iter();
        reads.filter_map(|(name, read)| Some((name.as_str(), read.bronze.as_deref()?)))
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

    fn row_versions(&self) -> String {
        match self.versions {
            Versions::Events => "LakehouseRowVersions::Events { canonical_reader: None }".to_owned(),
            Versions::Latest(latest) => format!(
                "LakehouseRowVersions::LatestPerKey(LakehouseCurrentRowLatest {{\n        key: &{:?},\n        newest_first: \
                 &{:?},\n        removal_column: {:?},\n        not_content: &{:?},\n        keep_ties: {},\n    }})",
                self.definition.key, latest.newest_first, latest.removal, latest.not_content, !latest.one_row,
            ),
            Versions::Edition(edition) => format!(
                "LakehouseRowVersions::Editions {{\n        edition_column: {:?},\n        newest_first: &{:?},\n        per: \
                 &[],\n        read: LakehouseEditionRead::{},\n    }}",
                edition.column,
                edition.newest_first,
                match edition.read {
                    EditionRead::Newest => "Newest",
                    EditionRead::Pinned => "Pinned",
                },
            ),
        }
    }

    fn load_unit(&self) -> String {
        let Some(loads) = &self.definition.loads else {
            return String::new();
        };
        loads.run.as_ref().map_or_else(
            || {
                format!(
                    "LakehouseLoadUnit::Object {{\n        column: {:?},\n        object_prefix: {:?},\n        \
                     object_suffix_separator: {:?},\n    }}",
                    loads.object.as_deref().unwrap_or_default(),
                    loads.before,
                    loads.after,
                )
            },
            |run| format!("LakehouseLoadUnit::Run {{ column: {run:?} }}"),
        )
    }

    /// Its constant.
    pub(crate) fn constant(&self) -> String {
        let Definition {
            title,
            key,
            sort,
            partition,
            distribution,
            rules,
            columns,
            ..
        } = self.definition;
        let current = match self.versions {
            Versions::Edition(edition) => edition.current.as_deref(),
            Versions::Latest(_) | Versions::Events => None,
        };
        let mut said = String::new();
        for (name, column) in columns {
            let (kind, required) = (kind_of(column).to_string(), column.required);
            writeln!(said, "        column(({name:?}, {kind:?}, {required})),").unwrap_or_default();
        }
        format!(
            "/// {title}.\npub const {constant}: LakehouseTableContract = loaded_table(\n    TableName::new({name:?}),\n    \
             {current:?},\n    {versions},\n    &{partition:?},\n    &{sort:?},\n    \
             LakehouseWriteDistribution::{distribution},\n    &{rules:?},\n    {load},\n    &[\n{said}    ],\n);\n\n",
            title = title.as_deref().unwrap_or_default(),
            constant = self.constant_name(),
            name = self.name(),
            versions = self.row_versions(),
            sort = if sort.is_empty() { key } else { sort },
            distribution = match distribution {
                Distribution::Hash => "Hash",
                Distribution::Range => "Range",
            },
            load = self.load_unit(),
        )
    }

    /// The name its lane goes by: what it is called, else the table's.
    fn called(&self) -> &str {
        self.run.called.as_deref().unwrap_or(self.name)
    }

    /// [`Self::called`] as its role and `LANE` write it.
    fn id(&self) -> String {
        self.called().replace('_', "-")
    }

    fn job(&self) -> String {
        let refresh = || format!("silver_refresh_{}", self.called());
        self.run.job.clone().unwrap_or_else(refresh)
    }

    /// The work store's prefix its export hands its rows through, of one that has it.
    fn handoff(&self) -> Option<String> {
        let Some(read) = self.by_region() else {
            let (_, source) = self.sources().next().filter(|_| self.run.keeps)?;
            return Some(format!("work/{source}"));
        };
        let source = read.bronze.as_deref()?;
        // The nation's ZIP holds the files of more than one table.
        Some(if is_of_the_nation(read) {
            format!("work/{source}_{}", self.called())
        } else {
            format!("work/{source}")
        })
    }

    /// The input of a file a region, if it reads one.
    fn by_region(&self) -> Option<&Read> {
        let mut reads = self.definition.reads.values();
        reads.find(|read| read.member.is_some())
    }

    /// The source of the daily changes laid on the files of a release.
    fn changes(&self) -> Option<&Read> {
        self.by_region()?;
        self.definition.reads.get("changes")
    }

    /// What the Silver refresh reads of its lane (`silver_refresh/lane.rs`).
    fn source_document(&self) -> Value {
        let mut refresh = json!({
            "lane": self.id(),
            "table": self.name(),
            "export": self.command,
            "compare": {"bucket_prefix_length": self.run.compared_by.unwrap_or(Run::COMPARED_BY)},
        });
        let mut document = json!({"schema_version": 1});
        if let Some(read) = self.by_region() {
            let digits = read.regions.first().map_or(0, String::len);
            let digits = format!("(?P<region>[0-9]{{{digits}}})");
            let member = read
                .member
                .as_deref()
                .unwrap_or_default()
                .replace('.', "\\.");
            let member = member.replace("{region}", &digits).replace(SIDO, "[a-z]+");
            let member = member.replace("{vintage}", "(?P<vintage>[0-9]{8})");
            refresh["source"] = json!(read.bronze);
            refresh["member_name"] = json!(format!("^{member}$"));
            refresh["completeness"] = if is_of_the_nation(read) {
                json!({"load_granularity": "national", "count": 1, "regions_from": "silver.legal_dong_code"})
            } else {
                json!({"load_granularity": "listed", "regions": read.regions})
            };
            if let Some(changes) = self.changes() {
                refresh["changes_source"] = json!(changes.bronze);
            }
            document["handoff_suffix"] = json!(".parquet");
        } else {
            refresh["roles"] = json!(self.sources().collect::<BTreeMap<_, _>>());
        }
        if let Some(rows) = self.run.rows_per_part {
            refresh["export_chunk_rows"] = json!(rows);
        }
        if let Some(metres) = self.run.same_within_metres {
            refresh["compare"]["geometry_tolerance"] = json!({
                "geometry_column": SHAPE[0],
                "checksum_column": SHAPE[1],
                "metres": metres,
                "reason": format!("datasets/{}/dataset.yaml", self.place),
            });
        }
        if let Some(handoff) = self.handoff() {
            document["handoff_prefix"] = json!(handoff);
        }
        document["silver_refresh"] = refresh;
        document
    }

    /// What its lane reads its source by, when the Silver refresh runs it: a code version counts it (`code_versions.py`).
    pub(crate) fn source(&self) -> Option<Value> {
        (self.refreshes() && self.run.with.is_none())
            .then(|| json!({"document": self.source_document()}))
    }

    /// Its lane as the Silver refresh has it, when that runs it.
    pub(crate) fn refresh_constant(&self) -> String {
        self.source().map_or_else(String::new, |source| {
            format!(
                "    FolderRefresh {{\n        table: {:?},\n        source_document: {:?},\n    }},\n",
                self.name(),
                source["document"].to_string(),
            )
        })
    }

    /// Its lane's job and its entry among the platform's lanes, when it is one.
    pub(crate) fn lane(&self) -> Option<(String, Value)> {
        if self.run.with.is_some() {
            return None;
        }
        let mut entry = json!({
            "role": format!("silver-{}", self.id()),
            "handover": "none",
            "state": "table",
            "secrets": [],
        });
        if self.refreshes() {
            entry["command"] = json!("run-silver-refresh");
            entry["size"] = json!("xlarge");
            entry["environment"] = json!({"LANE": self.id()});
            entry["work_dirs"] = json!(["DUCKDB_ROOT"]);
            if self.by_region().is_some() {
                entry["editions"] = json!(true);
            }
        } else {
            let bronze = self
                .sources()
                .map(|(_, source)| format!("bronze/source={source}/"));
            let control = self.definition.reads.values();
            let control = control.filter_map(|read| read.control.as_ref());
            let control = control.map(|place| format!("control/{place}/"));
            entry["command"] = json!(self.command);
            entry["size"] = json!(self.run.size.as_deref().unwrap_or(Run::SIZE));
            entry["environment"] = json!({});
            entry["work_dirs"] = json!([]);
            entry["write_prefixes"] = json!([]);
            entry["read_prefixes"] = json!(bronze.chain(control).collect::<BTreeSet<_>>());
            if !self.definition.contracts.is_empty() {
                let files = self.definition.contracts.iter();
                let files = files.map(|(name, file)| (name.to_ascii_uppercase(), json!(file)));
                entry["platform_files"] = Value::Object(files.collect());
            }
            if let Some(collector) = &self.run.after_whole {
                entry["after_whole"] = json!({
                    "collector": collector,
                    "reason": format!("datasets/{}/dataset.yaml", self.place),
                });
            }
        }
        Some((self.job(), entry))
    }

    /// What the definitions and the grants need of its lane and the folder does not say; of a table another's run makes,
    /// that one.
    pub(crate) fn runs(&self) -> Value {
        if let Some(table) = &self.run.with {
            return json!(format!("silver.{table}"));
        }
        json!({
            "job": self.job(),
            "command": self.command,
            "refreshes": self.refreshes(),
            "sources": self.sources().map(|(_, source)| source).collect::<Vec<_>>(),
            "handoff": self.handoff(),
        })
    }
}

/// Whether the files of `read` are the nation's, all in one ZIP.
fn is_of_the_nation(read: &Read) -> bool {
    read.member
        .as_ref()
        .is_some_and(|member| member.contains(SIDO))
}

/// The column `part` of a partition goes by: itself, or the one its transform is of.
fn partitioned(part: &str) -> &str {
    let transform = ["bucket(", "truncate("].iter().find_map(|name| {
        let (width, column) = part
            .strip_prefix(name)?
            .strip_suffix(')')?
            .split_once(", ")?;
        width.parse::<u32>().ok().map(|_| column)
    });
    transform.unwrap_or(part)
}

fn kind_of(column: &Column) -> Kind {
    column.kind.unwrap_or(Kind::String)
}

#[cfg(test)]
mod tests;
