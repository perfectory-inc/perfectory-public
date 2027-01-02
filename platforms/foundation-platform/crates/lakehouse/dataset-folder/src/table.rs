//! A folder that reads a source's file into the table its place names.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

use anyhow::{ensure, Context};
use serde_json::{json, Map, Value};

use crate::{Column, Definition, Kind, Place, Read, Run, Stamps, TableOfRun, Versions};

/// The parts of a lot in the building HUB's files, by the names every table of one gives them: its `pnu` is composed of them.
const LOT: [&str; 5] = ["sigungu_cd", "bjdong_cd", "san_gubun", "bonbeon", "bubeon"];

/// What stands for the month in the name of a file of the building HUB that holds one: each file is then a release, and its
/// key starts with the month.
const MONTH: &str = "{YYYYMM}";

/// How many equal rows the source's file had, null for one: of a file whose cells do not tell two such things apart. The load
/// adds it, last, to the table of V-World's files whose folder names it.
const COUNTED: &str = "source_row_count";

impl Stamps {
    /// The columns the load adds.
    const fn columns(self) -> &'static [&'static str] {
        match self {
            Self::HubRelease => &[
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
    /// The `{region}` of each file a release is made of, where they are not the code list's 시도.
    regions: &'a [String],
    /// The source's daily changes, laid on its full files.
    changes: Option<&'a Read>,
    /// The run that loads it with others, by its folder's name, and what that one says of it.
    run_by: Option<(&'a str, &'a TableOfRun)>,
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
        let mut reads = definition.reads.iter().collect::<BTreeMap<_, _>>();
        let changes = reads.remove(&"changes".to_owned());
        let file = if changes.is_some() { "full" } else { "file" };
        let (source, member, regions) = match &reads.into_iter().collect::<Vec<_>>()[..] {
            [(
                name,
                Read {
                    bronze: Some(source),
                    member: Some(member),
                    table: None,
                    regions,
                    ..
                },
            )] if *name == file => (source.as_str(), member.as_str(), regions),
            _ => anyhow::bail!("it reads `{file}`: a `bronze` source and its `member`"),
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
            regions,
            changes,
            run_by: None,
        };
        table.says_every_cell()?;
        table.is_keyed_by_its_columns()?;
        table.says_its_order_and_its_lane()?;
        match stamps {
            Stamps::HubRelease => table.says_a_month_of_the_hub()?,
            Stamps::VworldRelease => table.says_a_release_of_v_world()?,
        }
        Ok(table)
    }

    /// The table as one of those the run of the folder `name` loads.
    ///
    /// # Errors
    /// It has a run of its own, or its releases are not whole files of the nation, a month each: a run of several loads no
    /// other.
    pub(crate) fn run_by(self, name: &'a str, said: &'a TableOfRun) -> anyhow::Result<Self> {
        ensure!(
            self.definition.run.is_none(),
            "the run of {name} loads it: it says none of its own"
        );
        ensure!(
            self.stamps == Stamps::HubRelease && !self.is_by_month(),
            "the run of {name} loads the building HUB's files that are whole a month"
        );
        ensure!(
            said.called.as_deref().is_none_or(is_plain),
            "the run of {name} calls it words joined by _"
        );
        Ok(Self {
            run_by: Some((name, said)),
            ..self
        })
    }

    /// The columns read from the file.
    fn columns(&self) -> impl Iterator<Item = (&str, &Column)> {
        let columns = self.definition.columns.iter();
        let columns = columns.map(|(name, column)| (name.as_str(), column));
        columns.filter(|(name, column)| {
            column.lot.is_none() && (!self.is_counted() || *name != COUNTED)
        })
    }

    /// The columns the load composes of a building file's lots: `pnu` of the line's own, then those of its others.
    fn lots(&self) -> impl Iterator<Item = &str> {
        let own =
            (self.stamps == Stamps::HubRelease && self.parcel_of().is_none()).then_some("pnu");
        own.into_iter()
            .chain(self.other_lots().map(|(name, _)| name))
    }

    fn other_lots(&self) -> impl Iterator<Item = (&str, &[String; 5])> {
        let columns = self.definition.columns.iter();
        columns.filter_map(|(name, column)| Some((name.as_str(), column.lot.as_ref()?)))
    }

    /// The column by which a row of a file that names no whole lot reaches its parcel, and the register's.
    fn parcel_of(&self) -> Option<(&str, &str)> {
        self.columns()
            .find_map(|(name, column)| Some((name, column.parcel_of.as_deref()?)))
    }

    /// Whether each file of a release holds one month, and says nothing of another.
    fn is_by_month(&self) -> bool {
        self.stamps == Stamps::HubRelease && self.member.contains(MONTH)
    }

    /// Whether the load counts equal rows in [`COUNTED`].
    fn is_counted(&self) -> bool {
        self.stamps == Stamps::VworldRelease && self.definition.columns.contains_key(COUNTED)
    }

    /// Refuses a column without its place or meaning, and a line of which a cell is said twice or never.
    fn says_every_cell(&self) -> anyhow::Result<()> {
        let mut places = self
            .definition
            .unused
            .keys()
            .copied()
            .collect::<BTreeSet<_>>();
        let mut names = BTreeSet::new();
        for (name, column) in self.columns() {
            ensure!(
                is_plain(name)
                    && !self.stamps.columns().contains(&name)
                    && self.lots().all(|lot| lot != name),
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
                (Some(Place::Renamed([header, _])), Stamps::VworldRelease)
                    if self.changes.is_some() =>
                {
                    (names.insert(header), true)
                }
                _ => anyhow::bail!("{name} says no place such a file has"),
            };
            ensure!(own, "{name} is read from where another is");
            ensure!(kind, "{name} is text, as every cell of such a file");
            ensure!(
                !column.required || self.stamps == Stamps::VworldRelease,
                "{name}: the load says which columns a row must have"
            );
        }
        ensure!(
            (self.stamps == Stamps::VworldRelease || places.into_iter().eq(0..self.width()))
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
            Stamps::HubRelease if self.parcel_of().is_none() => &LOT,
            // A file a 시도 is of lots; one of the nation may be of codes or of offices.
            Stamps::VworldRelease if self.is_by_sido() => &["pnu"],
            Stamps::HubRelease | Stamps::VworldRelease => &[],
        };
        ensure!(
            lot.iter().all(|name| columns.contains_key(*name)),
            "it has the columns of its lot, {lot:?}"
        );
        Ok(())
    }

    /// Refuses an order of other columns than the table's, and a lane that says what no source's file needs.
    fn says_its_order_and_its_lane(&self) -> anyhow::Result<()> {
        let Definition {
            sort, columns, run, ..
        } = self.definition;
        ensure!(
            sort.iter().collect::<BTreeSet<_>>().len() == sort.len()
                && sort
                    .iter()
                    .all(|name| self.lots().any(|lot| lot == name) || columns.contains_key(name)),
            "the sort is of its columns, each once"
        );
        let Some(run) = run else { return Ok(()) };
        ensure!(
            run.size.is_none()
                && !run.keeps
                && [&run.job, &run.with, &run.disk_max, &run.after_whole]
                    .iter()
                    .all(|said| said.is_none())
                && run.rows_per_part.is_none()
                && run.same_within_metres.is_none(),
            "its lane says within how many hours its source changes, what it is called and by what a release is compared"
        );
        ensure!(
            run.called.as_deref().is_none_or(is_plain),
            "its lane is called words joined by _"
        );
        Ok(())
    }

    /// Whether a release is a file for each 시도 of the code list.
    fn is_by_sido(&self) -> bool {
        self.regions.is_empty() && self.member.contains("{region}")
    }

    /// Whether the nation's file has one name whenever it is put up: a release is then the newest of them.
    fn is_one_file(&self) -> bool {
        self.stamps == Stamps::VworldRelease && !self.member.contains('{')
    }

    fn says_a_month_of_the_hub(&self) -> anyhow::Result<()> {
        let Definition {
            rules,
            versions,
            run,
            key,
            columns,
            ..
        } = self.definition;
        ensure!(
            run.as_ref().is_none_or(|run| {
                let within = self.is_by_month().then(|| &key[0]);
                run.changes_within_hours.is_some()
                    && run.compared_within.as_ref() == within
                    && (within.is_none() || run.compared_by.is_none())
            }),
            "its lane says within how many hours its source changes and, of files of a month each, that one is compared \
             within the column its key starts with"
        );
        ensure!(
            columns
                .values()
                .skip_while(|column| column.lot.is_none())
                .all(|column| column.lot.is_some()),
            "the columns of its other lots are last"
        );
        for (name, parts) in self.other_lots() {
            let Column {
                from,
                kind,
                meaning,
                required,
                ..
            } = &columns[name];
            ensure!(
                is_plain(name)
                    && name != "pnu"
                    && from.is_none()
                    && kind.is_none()
                    && !required
                    && meaning.as_ref().is_some_and(|text| !text.trim().is_empty())
                    && !key.iter().any(|part| part == name)
                    && parts.iter().collect::<BTreeSet<_>>().len() == parts.len()
                    && parts
                        .iter()
                        .all(|part| self.columns().any(|(column, _)| column == part)),
                "{name} is the number of a lot of five of its columns, and says what lot"
            );
        }
        let registers = columns
            .values()
            .filter_map(|column| column.parcel_of.as_ref());
        let registers = registers.collect::<Vec<_>>();
        ensure!(
            registers.len() <= 1
                && registers.iter().all(|register| {
                    let parts = register.split('.').collect::<Vec<_>>();
                    parts.len() == 3 && parts.iter().all(|part| is_plain(part))
                })
                && (registers.is_empty() || !LOT.iter().all(|name| columns.contains_key(*name))),
            "a file that names no whole lot, and no other, says the one column of a register its parcel is found by"
        );
        ensure!(
            rules.is_empty()
                && versions.is_none()
                && self.regions.is_empty()
                && self.changes.is_none()
                && self.says_no_changes(),
            "rules, versions, regions and changes are of V-World's files"
        );
        Ok(())
    }

    fn says_a_release_of_v_world(&self) -> anyhow::Result<()> {
        let Definition {
            rules,
            key,
            columns,
            versions,
            run,
            ..
        } = self.definition;
        let last = columns.last();
        ensure!(
            !self.is_counted()
                || last.is_some_and(|(name, column)| {
                    name == COUNTED
                        && column.from.is_none()
                        && column.kind == Some(Kind::Int)
                        && !column.required
                }),
            "{COUNTED} is the load's: an int, last, and from nowhere in the file"
        );
        ensure!(
            match versions {
                None => true,
                Some(Versions::Latest(latest)) =>
                    latest.removal.is_none() && latest.not_content.is_empty() && !latest.one_row
                        && !latest.newest_first.is_empty()
                        && latest.newest_first.iter().all(|name| {
                            self.stamps.columns().contains(&name.as_str())
                        }),
                Some(_) => false,
            },
            "of its versions it says only what orders them, where that is not the edition and then the load"
        );
        ensure!(
            !rules.is_empty() || columns.contains_key("pnu"),
            "a table of no lot says its rules"
        );
        ensure!(
            self.regions.iter().collect::<BTreeSet<_>>().len() == self.regions.len()
                && self.regions.iter().all(|region| {
                    region.len() == 2 && region.bytes().all(|digit| digit.is_ascii_digit())
                })
                && (self.is_one_file()
                    || ["{region}", "{vintage}"].iter().all(|part| self.member.contains(part)))
                && (self.regions.is_empty() || !self.is_one_file()),
            "a file has its {{region}} and its {{vintage}} in its name, or is the one of its nation; the regions are two \
             digits, each once"
        );
        ensure!(self.delimited().len() == 1, "one byte parts the cells");
        ensure!(
            self.definition.closed_at_once_when.is_none()
                || (self.changes.is_none()
                    && versions.is_none()
                    && run.as_ref().is_some_and(|run| run.compared_within.is_none())
                    && key.iter().all(|name| columns.get(name).is_some_and(|column| column.required))),
            "two releases in a row close a key of a lane whose every release is the whole table, ordered by its edition, and \
             every row has its key"
        );
        if let Some(run) = run {
            ensure!(
                run.changes_within_hours.is_some() || self.is_one_file(),
                "its lane says within how many hours its source changes"
            );
            ensure!(
                run.compared_within.iter().all(|name| key.contains(name)),
                "a release is compared within a column of the key"
            );
        }
        self.says_its_changes()
    }

    /// Refuses changes of another source, or of names the full files and the table do not have.
    fn says_its_changes(&self) -> anyhow::Result<()> {
        let Some(changes) = self.changes else {
            ensure!(
                self.says_no_changes(),
                "gone_when and named_by are of its `changes`"
            );
            return Ok(());
        };
        let Definition {
            columns,
            gone_when,
            named_by,
            ..
        } = self.definition;
        ensure!(
            self.is_by_sido()
                && changes.bronze.as_deref() == Some(self.source)
                && changes.table.is_none()
                && changes.delimited.is_none()
                && changes.regions.is_empty()
                && changes
                    .member
                    .as_deref()
                    .is_some_and(|member| member.ends_with("_{region}_{vintage}.csv")),
            "its changes are files of its own source, parted as the full ones: a `member` of each {{region}} and {{vintage}}"
        );
        ensure!(
            self.renamed().count() <= 1,
            "the changes name one column otherwise, at most"
        );
        ensure!(
            named_by.iter().all(|name| columns.contains_key(name))
                && gone_when.as_ref().is_none_or(|sql| !sql.trim().is_empty()),
            "a change names a row by its columns"
        );
        Ok(())
    }

    const fn says_no_changes(&self) -> bool {
        self.definition.gone_when.is_none() && self.definition.named_by.is_empty()
    }

    /// The names the full file gives its columns and the changes do not, each with theirs.
    fn renamed(&self) -> impl Iterator<Item = (&str, &str)> {
        self.columns().filter_map(|(_, column)| match &column.from {
            Some(Place::Renamed([full, change])) => Some((full.as_str(), change.as_str())),
            _ => None,
        })
    }

    /// What the name of a file of changes starts with.
    fn changes_start(&self) -> Option<&str> {
        let member = self.changes?.member.as_deref()?;
        member.split_once('{').map(|(start, _)| start)
    }

    fn gone_when(&self) -> &str {
        self.definition.gone_when.as_deref().unwrap_or("false")
    }

    /// Whether a line cut short is joined with those that complete it.
    fn joins_broken_lines(&self) -> bool {
        let mut reads = self.definition.reads.values();
        reads.any(|read| read.joins_broken_lines)
    }

    /// How many cells a line has.
    fn width(&self) -> usize {
        self.columns().count() + self.definition.unused.len()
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
        let function = match self.stamps {
            Stamps::HubRelease => "hub_release",
            Stamps::VworldRelease => "vworld_release",
        };
        let mut columns = String::new();
        for (name, column) in self.columns() {
            let text = if self.stamps == Stamps::HubRelease {
                format!("{name:?}")
            } else {
                let kind = column.kind.unwrap_or(Kind::String).to_string();
                // Every row of a lot has it.
                let required = column.required || name == "pnu";
                format!("({name:?}, {kind:?}, {required})")
            };
            writeln!(columns, "        {text},").unwrap_or_default();
        }
        let key = self
            .definition
            .key
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let lots = self.lots().collect::<Vec<_>>();
        // A lot's rows lie together, by what tells them apart.
        let second = self.definition.as_of.as_deref().into_iter();
        let second = second
            .chain(key.iter().copied())
            .find(|name| *name != "pnu");
        let sort = &self.definition.sort;
        let order = if sort.is_empty() {
            let lot = (self.parcel_of().is_none()).then_some("pnu");
            lot.into_iter().chain(second).collect::<Vec<_>>()
        } else {
            sort.iter().map(String::as_str).collect()
        };
        let more = match self.stamps {
            Stamps::HubRelease => String::new(),
            Stamps::VworldRelease => self.how_its_rows_pile_up(),
        };
        let named = self.columns().count();
        let all = named + lots.len() + self.stamps.columns().len() + usize::from(self.is_counted());
        let (counts, lots) = match self.stamps {
            Stamps::HubRelease => (
                format!("{named}, {}, {all}", lots.len()),
                format!(", {lots:?}"),
            ),
            Stamps::VworldRelease => (format!("{named}, {all}"), String::new()),
        };
        format!(
            "/// {title}.\npub const {constant}: LakehouseTableContract = {function}_table(\n    \
             TableName::new({name:?}),\n    &{key:?},\n    &{order:?},\n{more}    \
             &{function}_columns::<{counts}>([\n{columns}    ]{lots}),\n);\n\n",
            title = self.title(),
            constant = self.constant_name(),
            name = self.name(),
        )
    }

    /// What orders the versions of a key, the rules, and what parts an object's name from a line's in `source_record_id`.
    fn how_its_rows_pile_up(&self) -> String {
        let newest_first = match &self.definition.versions {
            Some(Versions::Latest(latest)) => latest.newest_first.clone(),
            _ => ["source_snapshot_id", "ingested_at_utc"]
                .map(str::to_owned)
                .into(),
        };
        let lot = ["pnu_not_null".to_owned()];
        let rules: &[String] = if self.definition.rules.is_empty() {
            &lot
        } else {
            &self.definition.rules
        };
        // A change is a line of a day's file, and is named with its place there.
        let after = self.changes.map(|_| "#");
        format!("    &{newest_first:?},\n    &{rules:?},\n    {after:?},\n")
    }

    /// Whether a run loads it: its own, or that of several.
    pub(crate) const fn is_loaded(&self) -> bool {
        self.definition.run.is_some() || self.run_by.is_some()
    }

    /// The name its lane goes by: what it is called, else the table's.
    fn called(&self) -> &str {
        let own = self.definition.run.as_ref().map(|run| &run.called);
        let called = own.or_else(|| self.run_by.map(|(_, said)| &said.called));
        called.and_then(Option::as_deref).unwrap_or(self.name)
    }

    /// The letters of the key its release is parted by.
    fn compared_by(&self) -> u32 {
        let own = self.definition.run.as_ref().map(|run| run.compared_by);
        let said = own.or_else(|| self.run_by.map(|(_, said)| said.compared_by));
        said.flatten().unwrap_or(Run::COMPARED_BY)
    }

    /// [`Self::called`] as a run's settings and its evidence write it.
    fn id(&self) -> String {
        id(self.called())
    }

    fn export(&self) -> String {
        format!("export-{}-silver-handoff", self.id())
    }

    /// The work store's prefix its export hands its rows through: two tables of one V-World source have each its own.
    fn handoff(&self) -> String {
        match self.stamps {
            Stamps::HubRelease => format!("work/{}", self.source),
            Stamps::VworldRelease => {
                format!("work/{}{}", self.stamps.provider(), self.called())
            }
        }
    }

    /// What its changes differ by from its full files, as Rust.
    fn changes_constant(&self) -> String {
        let Some(start) = self.changes_start() else {
            return "None".to_owned();
        };
        format!(
            "Some(crate::FolderChanges {{\n            member_prefix: {start:?},\n            renamed: {:?},\n            \
             ended_when: {:?},\n            named_by: &{:?},\n        }})",
            self.renamed().next(),
            self.gone_when(),
            self.definition.named_by,
        )
    }

    /// The byte that parts the cells of a line.
    fn delimited(&self) -> &str {
        let mut reads = self.definition.reads.values();
        reads
            .find_map(|read| read.delimited.as_deref())
            .unwrap_or(",")
    }

    /// The header of its source's file, each name with the column read from it; none for a file without one.
    fn header(&self) -> Vec<(&str, Option<&str>)> {
        if self.stamps == Stamps::HubRelease {
            return Vec::new();
        }
        let mut columns = self.columns();
        let mut next = || {
            columns.find_map(|(name, column)| match &column.from {
                Some(Place::Named(header) | Place::Renamed([header, _])) => {
                    Some((header.as_str(), Some(name)))
                }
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
        if !self.is_loaded() {
            return String::new();
        }
        let (mut header, mut columns) = (String::new(), String::new());
        for (name, column) in self.header() {
            write!(header, "\n            {name:?},").unwrap_or_default();
            write!(columns, "\n            {column:?},").unwrap_or_default();
        }
        format!(
            "    FolderLane {{\n        id: {id:?},\n        run_by: {run_by:?},\n        table: &{table},\n        \
             export: {export:?},\n        env_prefix: {prefix:?},\n        member: {member:?},\n        header: &[{header}],\n        \
             columns: &[{columns}],\n        delimiter: {delimiter:?},\n        changes: {changes},\n        \
             source_document: {document:?},\n    }},\n",
            id = self.id(),
            run_by = self.run_by.map(|(name, _)| id(name)),
            table = self.constant_name(),
            export = self.export(),
            prefix = format!("FOUNDATION_PLATFORM_{}", self.name.to_ascii_uppercase()),
            member = self.member,
            delimiter = self.delimited(),
            changes = self.changes_constant(),
            document = self.source_document().to_string(),
        )
    }

    /// What its lane reads its source by, when it is one: a code version counts it (`code_versions.py`).
    pub(crate) fn source(&self) -> Option<Value> {
        if !self.is_loaded() {
            return None;
        }
        let header = self.header().into_iter().collect::<BTreeMap<_, _>>();
        let mut source = json!({"document": self.source_document()});
        if !header.is_empty() {
            source["header"] = json!(header);
        }
        if let Some(start) = self.changes_start() {
            source["changes"] = json!({
                "member_prefix": start,
                "renamed": self.renamed().collect::<BTreeMap<_, _>>(),
                "ended_when": self.gone_when(),
                "named_by": self.definition.named_by,
            });
        }
        Some(source)
    }

    /// What the refresh and the export read of a lane (`silver_refresh/lane.rs`, `hub_register_silver_export`).
    fn source_document(&self) -> Value {
        let mut document = json!({
            "schema_version": 1,
            "source": format!("bronze/source={}", self.source),
            "handoff_prefix": self.handoff(),
            "handoff_suffix": ".parquet",
        });
        let mut refresh = json!({
            "lane": self.id(),
            "table": self.name(),
            "export": self.export(),
            // A bucket of the key is compared and committed by itself.
            "compare": {"bucket_prefix_length": self.compared_by()},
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
                if self.joins_broken_lines() {
                    document["joins_broken_lines"] = json!(true);
                }
                refresh["roles"] = json!({"source": self.source});
                let others = self.other_lots().map(|(name, parts)| {
                    let parts = LOT.iter().zip(parts).collect::<BTreeMap<_, _>>();
                    (name.to_owned(), json!(parts))
                });
                let others = others.collect::<Map<_, _>>();
                if !others.is_empty() {
                    document["extra_pnus"] = Value::Object(others);
                }
                if let Some((column, register)) = self.parcel_of() {
                    let (register, its) = register.rsplit_once('.').unwrap_or_default();
                    document["parcel_link"] =
                        json!({"column": column, "register": register, "register_column": its});
                }
                if self.is_by_month() {
                    // A later file may give a month again, and one says nothing of a month it does not hold.
                    refresh["release_unit"] = json!("object");
                    refresh["compare"] =
                        json!({"bucket_prefix_length": "YYYYMM".len(), "bucket_scope": "release"});
                }
            }
            Stamps::VworldRelease => {
                let member = self.member.replace('.', "\\.");
                let member = member.replace("{region}", "(?P<region>[0-9]{2})");
                let member = member.replace("{vintage}", "(?P<vintage>[0-9]{8})");
                refresh["source"] = json!(self.source);
                refresh["member_name"] = json!(format!("^{member}$"));
                refresh["completeness"] = if self.is_one_file() {
                    json!({"load_granularity": "national", "count": 1})
                } else if self.is_by_sido() {
                    json!({"load_granularity": "sido", "regions_from": "silver.legal_dong_code"})
                } else {
                    json!({"load_granularity": "listed", "regions": self.regions})
                };
                let run = self.definition.run.as_ref();
                if let Some(column) = run.and_then(|run| run.compared_within.as_ref()) {
                    refresh["compare"]["release_scope"] = json!(column);
                }
                if let Some(changes) = self.changes {
                    refresh["changes_source"] = json!(changes.bronze);
                }
                if let Some(at_once) = &self.definition.closed_at_once_when {
                    refresh["compare"]["closed_at_once_when"] = json!(at_once);
                }
                if self.delimited() != "," {
                    document["csv_delimiter"] = json!(self.delimited());
                }
            }
        }
        document["silver_refresh"] = refresh;
        document
    }

    /// Its lane's job and its entry among the platform's lanes, when it is one.
    pub(crate) fn lane(&self) -> Option<(String, Value)> {
        self.definition.run.as_ref()?;
        let mut entry = refresh_lane(&self.id());
        if self.stamps == Stamps::VworldRelease {
            entry["editions"] = json!(true);
        }
        Some((self.job(), entry))
    }

    fn job(&self) -> String {
        refresh_job(self.run_by.map_or_else(|| self.called(), |(name, _)| name))
    }

    /// What the definitions and the grants need of its lane and the folder does not say.
    pub(crate) fn runs(&self) -> Value {
        json!({
            "job": self.job(),
            "export": self.export(),
            "sources": [self.source],
            "handoff": self.handoff(),
            "reads": self.stamps.reads(),
        })
    }
}

/// `called` as a run's settings and its evidence write it.
fn id(called: &str) -> String {
    called.replace('_', "-")
}

/// The job of the Silver refresh's lane that is called so.
fn refresh_job(called: &str) -> String {
    format!("silver_refresh_{called}")
}

/// The entry among the platform's lanes of the Silver refresh's lane `id`.
fn refresh_lane(id: &str) -> Value {
    json!({
        "role": format!("silver-{id}"),
        "command": "run-silver-refresh",
        "size": "xlarge",
        "handover": "none",
        "state": "table",
        "secrets": [],
        "environment": {"LANE": id},
        "work_dirs": ["DUCKDB_ROOT"],
    })
}

/// The job and the entry among the platform's lanes of the run that loads the tables of others, of the folder `name`: it
/// loads those alone that its run names.
pub fn lane_of_several(name: &str) -> (String, Value) {
    let mut entry = refresh_lane(&id(name));
    entry["selects_tables"] = json!(true);
    (refresh_job(name), entry)
}

/// Whether `name` is words of small letters joined by `_`, as a table's and a column's.
pub fn is_plain(name: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
    name.starts_with(|first: char| first.is_ascii_lowercase()) && name.bytes().all(allowed)
}

#[cfg(test)]
mod tests;
