//! The lanes a Silver refresh knows, and what each lane's contract says about running it.
//!
//! The list of lanes is the hand lanes' contract files (`HAND_FILES`) and the dataset folders, which also say which of them
//! one run loads together. Everything else a lane runs with (its Silver table, the Bronze sources that make one release, the
//! export command, the columns its compare reads) is the `silver_refresh` block of the lane's source contract, compiled in
//! from the same release. A VWorld land lane's block
//! also holds the rule that reads its region and vintage from a ZIP member name and how many
//! regions make a release (step 3, `land.rs`).
use std::collections::BTreeMap;

use anyhow::{bail, ensure, Context};
use serde::Deserialize;

use super::land::{Completeness, LandRule};

/// The hand lanes' source contracts, by name. A lane is its contract: its id is the contract's
/// `silver_refresh.lane` and its table the contract's `silver_refresh.table`; nothing in code names
/// either. A new hand lane is a line here (its export's environment is code).
const HAND_FILES: &[(&str, &str)] = &[
    (
        "hub-building-register-unit-source-objects.json",
        include_str!("../../../../../../datasets/silver/building-register-units/hub-building-register-unit-source-objects.json"),
    ),
    (
        "hub-building-register-unit-area-source-objects.json",
        include_str!("../../../../../../datasets/silver/building-register-unit-areas/hub-building-register-unit-area-source-objects.json"),
    ),
    (
        "hub-building-register-floor-source-objects.json",
        include_str!("../../../../../../datasets/silver/building-register-floor/hub-building-register-floor-source-objects.json"),
    ),
    (
        "vworld-land-use-zone-area-source-objects.json",
        include_str!("../../../../../../datasets/silver/land-use-zone-area/vworld-land-use-zone-area-source-objects.json"),
    ),
];

/// A lane of the refresh: a hand lane's contract, or a dataset folder's.
#[derive(Clone, Copy, Debug)]
pub(in crate::remote_lakehouse_job) struct Lane {
    id: &'static str,
    table: &'static str,
    /// The `LANE` whose run loads it with others; none where it is one itself.
    run_by: Option<&'static str>,
    file: &'static str,
    text: &'static str,
}

impl PartialEq for Lane {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Lane {}

impl Lane {
    /// Every lane, in the order of `HAND_FILES` and then of the folders' places.
    pub(in crate::remote_lakehouse_job) fn all() -> Vec<Self> {
        lanes().to_vec()
    }

    /// The lane's name in `LANE` (the AWS lane passes it): hyphens, the spelling its contract and
    /// evidence use.
    pub(in crate::remote_lakehouse_job) const fn id(self) -> &'static str {
        self.id
    }

    /// The `LANE` whose run loads it with others, if it is no lane of the platform itself.
    pub(in crate::remote_lakehouse_job) const fn run_by(self) -> Option<&'static str> {
        self.run_by
    }

    pub(in crate::remote_lakehouse_job) fn parse(raw: &str) -> anyhow::Result<Self> {
        if let Some(error) = lane_error() {
            bail!("{error}");
        }
        let all = Self::all();
        all.iter()
            .copied()
            .find(|lane| lane.id() == raw)
            .with_context(|| {
                format!(
                    "unknown Silver refresh lane {raw:?}; the lanes are {}",
                    all.iter()
                        .map(|lane| lane.id())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
    }

    /// The Silver table this lane writes, the one its contract names.
    pub(in crate::remote_lakehouse_job) fn table(self) -> String {
        self.table.to_owned()
    }

    pub(in crate::remote_lakehouse_job) const fn contract_source(
        self,
    ) -> (&'static str, &'static str) {
        (self.file, self.text)
    }

    /// The lane `id` names, for tests that pick one.
    #[cfg(test)]
    #[allow(clippy::expect_used)]
    pub(in crate::remote_lakehouse_job) fn named(id: &str) -> Self {
        Self::parse(id).expect("a known lane")
    }

    pub(in crate::remote_lakehouse_job) fn contract(self) -> anyhow::Result<LaneContract> {
        let (name, text) = self.contract_source();
        LaneContract::parse(self, text)
            .with_context(|| format!("{name} is not a valid lane contract"))
    }
}

/// The lanes, read once from their compiled-in contracts; empty when a contract names no
/// lane (`lane_error` says why, `Lane::parse` reports it and the contract tests refuse it).
fn lanes() -> &'static [Lane] {
    derived_lanes().as_ref().map_or(&[], Vec::as_slice)
}

/// Why the lanes could not be read from their contracts, or `None`.
pub(in crate::remote_lakehouse_job) fn lane_error() -> Option<&'static str> {
    derived_lanes().as_ref().err().map(String::as_str)
}

fn derived_lanes() -> &'static Result<Vec<Lane>, String> {
    #[derive(Deserialize)]
    struct Named<'a> {
        #[serde(borrow)]
        silver_refresh: NamedBlock<'a>,
    }
    #[derive(Deserialize)]
    struct NamedBlock<'a> {
        lane: &'a str,
        table: &'a str,
    }
    static LANES: std::sync::OnceLock<Result<Vec<Lane>, String>> = std::sync::OnceLock::new();
    LANES.get_or_init(|| {
        let of_folders = lakehouse_domain::FOLDER_LANES.iter().map(|lane| {
            (
                lane.table.table_name.as_str(),
                lane.source_document,
                lane.run_by,
            )
        });
        let of_exports = lakehouse_domain::FOLDER_REFRESHES
            .iter()
            .map(|lane| (lane.table, lane.source_document, None));
        HAND_FILES
            .iter()
            .map(|(file, text)| (*file, *text, None))
            .chain(of_folders)
            .chain(of_exports)
            .map(|(file, text, run_by)| {
                let named: Named<'static> = serde_json::from_str(text).map_err(|error| {
                    format!("{file} names no silver_refresh lane and table: {error}")
                })?;
                Ok(Lane {
                    id: named.silver_refresh.lane,
                    table: named.silver_refresh.table,
                    run_by,
                    file,
                    text,
                })
            })
            .collect()
    })
}

/// How the lane's export hands rows to the load, which decides the load identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) enum ExportKind {
    /// 표제부: one local JSONL file from one staged ZIP.
    Title,
    /// 전유부: local Parquet parts from the unit, title and basis ZIPs of one export day.
    Unit,
    /// 층별개요: local Parquet parts from the floor and title ZIPs of one release (the title's floor
    /// counts judge the floor numbers), compared like the units.
    Floor,
    /// 전유공용면적: Parquet parts under a manifest from one staged ZIP, loaded part by part like the
    /// hub part lanes.
    UnitArea,
    /// A national hub ZIP streamed from R2 into Parquet parts under a manifest in the work store.
    HubParts { env_prefix: &'static str },
    /// A VWorld land CSV ZIP streamed from R2 into one Parquet handoff per Bronze object in the work
    /// store (`land_use_silver_export`); a release is one object per region, and
    /// each release (edition) is exported in its own Dagster partition.
    Land { env_prefix: &'static str },
}

impl ExportKind {
    fn parse(command: &str) -> anyhow::Result<Self> {
        // A file with a header is a land file, and its export is found below.
        let folder = lakehouse_domain::folder_lane_by_export(command);
        if let Some(lane) = folder.filter(|lane| lane.header.is_empty()) {
            return Ok(Self::HubParts {
                env_prefix: lane.env_prefix,
            });
        }
        Ok(match command {
            "export-building-register-title-silver-handoff" => Self::Title,
            "export-building-register-unit-silver-handoff" => Self::Unit,
            "export-building-register-unit-area-silver-handoff" => Self::UnitArea,
            "export-building-register-floor-silver-handoff" => Self::Floor,
            other => match crate::land_use_silver_export::export_command(other) {
                Some(export) => Self::Land {
                    env_prefix: export.env_prefix,
                },
                None => bail!("export {other:?} is not one the Silver refresh can run"),
            },
        })
    }

    /// The source roles the export reads, in the names the contract gives them. A land lane
    /// names one source and no roles: its release is regions, not roles.
    pub(in crate::remote_lakehouse_job) const fn roles(self) -> &'static [&'static str] {
        match self {
            Self::Title => &["title"],
            Self::Unit => &["basis", "title", "unit"],
            Self::UnitArea => &["unit_area"],
            Self::Floor => &["floor", "title"],
            Self::HubParts { .. } => &["source"],
            Self::Land { .. } => &[],
        }
    }

    /// Whether one load is one `source_snapshot_id` (a run) rather than one handoff part.
    pub(in crate::remote_lakehouse_job) const fn loads_as_one_run(self) -> bool {
        matches!(self, Self::Title | Self::Unit | Self::Floor)
    }
}

#[derive(Deserialize)]
struct Document {
    schema_version: u32,
    #[serde(default)]
    handoff_prefix: Option<String>,
    #[serde(default)]
    handoff_suffix: Option<String>,
    /// The hand-measured release a lane contract no longer carries: present,
    /// it would read as the release while the ledger decides.
    #[serde(default)]
    selected_vintage: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    objects: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    granularity_counts: Option<serde::de::IgnoredAny>,
    silver_refresh: Block,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Block {
    #[serde(rename = "$comment", default)]
    _comment: Option<String>,
    /// The lane's id (`lanes` reads it).
    #[serde(default)]
    lane: Option<String>,
    table: String,
    /// Hub lanes: role name to Bronze source slug.
    #[serde(default)]
    roles: Option<BTreeMap<String, String>>,
    /// Land lanes: the one Bronze source slug.
    #[serde(default)]
    source: Option<String>,
    /// Land lanes: the ZIP member the export reads, with its region and vintage as named groups.
    #[serde(default)]
    member_name: Option<String>,
    /// Land lanes: the Bronze source of the daily changes read after the newest vintage; the lane's own when the
    /// provider puts both up together.
    #[serde(default)]
    changes_source: Option<String>,
    /// Land lanes: what makes a vintage a release.
    #[serde(default)]
    completeness: Option<CompletenessBlock>,
    export: String,
    #[serde(default)]
    export_chunk_rows: Option<u32>,
    /// How the release is compared: every lane compares its release with the table's current rows and
    /// appends only the changed keys and the vanished keys' removal markers. What a row's content is,
    /// the table's contract says (`LakehouseTableContract::content_columns`).
    compare: CompareBlock,
    /// `object`: every Bronze object is a release of its own (월별 에너지: one usage month each,
    /// a later ledger month may publish an earlier usage month again). Absent:
    /// the newest complete provider month is the release.
    #[serde(default)]
    release_unit: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareBlock {
    /// How many leading characters of the key's first column name a compare bucket: each
    /// bucket is compared and committed alone, so a run that runs out of time resumes at the
    /// next one. 0 compares the release in one piece.
    bucket_prefix_length: u32,
    /// `release`: only the buckets the release holds are compared, so a release that states one
    /// usage month marks nothing of another month removed. Absent: every bucket
    /// either side holds.
    #[serde(default)]
    bucket_scope: Option<String>,
    /// The key column a release holds one value of and speaks for alone (a price file's year): the
    /// rows of `main` under another value are not compared, so none reads as removed, and an
    /// earlier edition that arrives late is ordered only among the editions of its value.
    #[serde(default)]
    release_scope: Option<String>,
    /// A key whose only differing content is `checksum_column` is unchanged when its two
    /// geometries are the same shape with every vertex within `metres` (JTS `equalsExact` with a
    /// tolerance): a provider's re-projection moved every zone 5-7 cm between two vintages.
    #[serde(default)]
    geometry_tolerance: Option<GeometryToleranceBlock>,
    /// A key has left the source when two releases in a row do not hold it, or one where this predicate over its last
    /// row holds. Absent: when one does not.
    #[serde(default)]
    closed_at_once_when: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GeometryToleranceBlock {
    geometry_column: String,
    checksum_column: String,
    metres: f64,
    /// The measurement the tolerance rests on: a tolerance nobody measured hides real changes.
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompletenessBlock {
    load_granularity: String,
    /// A national lane's one object. A 시도 lane states none: its 시도 are the code list's.
    #[serde(default)]
    count: Option<usize>,
    /// A 시도 lane: the table its 시도 come from, which must be the code list.
    #[serde(default)]
    regions_from: Option<String>,
    /// A listed lane: the regions a release is.
    #[serde(default)]
    regions: Option<Vec<String>>,
}

/// A lane's contract after the checks that keep a wrong value from reaching a run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct LaneContract {
    pub lane: Lane,
    pub table: lakehouse_domain::TableName,
    /// Role name to Bronze source slug; every role must have an object for a release to count.
    /// Empty for a land lane, whose release is `land`'s.
    pub roles: BTreeMap<String, String>,
    pub export: String,
    pub kind: ExportKind,
    pub export_chunk_rows: Option<u32>,
    /// The R2 prefix of the hub handoff parts (the layout's `handoff_prefix`), for part lanes.
    pub handoff_prefix: Option<String>,
    /// How a land lane finds its release in the ledger and names its handoffs.
    pub land: Option<LandRule>,
    /// The compare's bucket width (`CompareBlock::bucket_prefix_length`); 0 compares in one piece.
    pub compare_bucket_prefix_length: u32,
    /// The compare reads only the buckets the release holds (`CompareBlock::bucket_scope`).
    pub compare_release_buckets_only: bool,
    /// The key column a release speaks for one value of (`CompareBlock::release_scope`).
    pub compare_release_scope: Option<String>,
    /// The compare's `--geometry-tolerance` value, `GEOMETRY,CHECKSUM,METRES`
    /// (`CompareBlock::geometry_tolerance`).
    pub compare_geometry_tolerance: Option<String>,
    /// What closes a key by one release, of a table two do (`CompareBlock::closed_at_once_when`).
    pub compare_closed_at_once_when: Option<String>,
    /// Every Bronze object is its own release, loaded oldest first (`Block::release_unit`).
    pub releases_each_object: bool,
}

fn checked_prefix(prefix: Option<String>) -> anyhow::Result<String> {
    let prefix = prefix.context("the lane's contract states handoff_prefix")?;
    ensure!(
        prefix.starts_with("work/") && !prefix.ends_with('/') && !prefix.contains([',', '@']),
        "handoff_prefix must be a work/ key prefix"
    );
    Ok(prefix)
}

fn checked_slug(slug: &str, provider: &str) -> anyhow::Result<()> {
    let rest = slug.strip_prefix(provider).unwrap_or_default();
    ensure!(
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
        "{slug:?} is not a {provider} Bronze source slug"
    );
    Ok(())
}

/// What stands between a lane's `handoff_prefix` and the code version that wrote the handoffs under it.
pub(super) const CODE_VERSION_SEGMENT: &str = "/code_version=";

impl LaneContract {
    /// The contract with its handoffs under the code version that runs. A handoff lives a week in the work store, so
    /// one another version's export left there must be another key: neither found already present nor loaded.
    pub(in crate::remote_lakehouse_job) fn under(mut self, code_version: &str) -> Self {
        let land = self.land.as_mut().map(|rule| &mut rule.handoff_prefix);
        for prefix in self.handoff_prefix.iter_mut().chain(land) {
            prefix.push_str(CODE_VERSION_SEGMENT);
            prefix.push_str(code_version);
        }
        self
    }

    pub(in crate::remote_lakehouse_job) fn parse(lane: Lane, text: &str) -> anyhow::Result<Self> {
        let document: Document = serde_json::from_str(text)?;
        ensure!(document.schema_version == 1, "unsupported schema_version");
        ensure!(
            document.selected_vintage.is_none()
                && document.objects.is_none()
                && document.granularity_counts.is_none(),
            "a lane contract names no release (selected_vintage, objects, granularity_counts): the Bronze ledger does"
        );
        let block = document.silver_refresh;
        let kind = ExportKind::parse(&block.export)?;
        ensure!(
            block.lane.as_deref().is_none_or(|named| named == lane.id()),
            "silver_refresh.lane is {:?} but this is lane {}",
            block.lane,
            lane.id()
        );
        ensure!(
            block.table == lane.table(),
            "silver_refresh.table is {} but lane {} writes {}",
            block.table,
            lane.id(),
            lane.table()
        );
        let table = lakehouse_domain::TableName::known(&block.table).with_context(|| {
            format!(
                "silver_refresh.table {} names no contract table",
                block.table
            )
        })?;
        if let ExportKind::Land { .. } = kind {
            let export = crate::land_use_silver_export::export_command(&block.export)
                .context("a land lane runs a land export")?;
            ensure!(
                export.table == block.table,
                "{} writes {}, not {}",
                block.export,
                export.table,
                block.table
            );
            ensure!(
                block.roles.is_none() && block.export_chunk_rows.is_none(),
                "a land lane names one source and no roles or chunk size"
            );
            let source = block.source.context("a land lane states its source")?;
            // VWorld's land files, and the juso base (one zip per 시도, read the same way).
            checked_slug(&source, "vworldkr__").or_else(|_| checked_slug(&source, "jusogokr__"))?;
            if let Some(changes) = &block.changes_source {
                if *changes == source {
                    ensure!(
                        export.reads_changes(),
                        "{} reads no daily changes",
                        block.export
                    );
                } else {
                    checked_slug(changes, "jusogokr__")?;
                }
            }
            let completeness = block
                .completeness
                .context("a land lane states its completeness")?;
            // The 시도 are the code list's on the vintage's day, never a number written here: a
            // hand-written 17 refused every release after the 2026-07-01 merger.
            let code_list = lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.table_name;
            let listed_regions = completeness.regions.clone().unwrap_or_default();
            let completeness = match (
                completeness.load_granularity.as_str(),
                completeness.count,
                completeness.regions_from.as_deref(),
                completeness.regions.as_ref().map(Vec::len),
            ) {
                ("sido", None, Some(from), None) if from == code_list => Completeness::Sido,
                ("national", Some(1), None, None) if !export.reads_every_member => {
                    Completeness::National
                }
                // One object that holds every 시도: the export says which it read.
                ("national", Some(1), Some(from), None)
                    if from == code_list && export.reads_every_member =>
                {
                    Completeness::National
                }
                // A region listed twice or blank would make a release wait for nothing.
                ("listed", None, None, Some(count))
                    if count > 0
                        && listed_regions
                            .iter()
                            .all(|region| !region.trim().is_empty())
                        && listed_regions
                            .iter()
                            .collect::<std::collections::BTreeSet<_>>()
                            .len()
                            == count =>
                {
                    Completeness::Listed
                }
                (granularity, count, from, listed) => bail!(
                    "completeness {granularity} count={count:?} regions_from={from:?} \
                     regions={listed:?} is neither sido from {code_list} (no count), national 1 (from \
                     {code_list} when its export reads a member a 시도), nor listed with distinct regions"
                ),
            };
            // The label the hand loads wrote (`vworldkr-land-use-plan:<vintage>`), so a release
            // they loaded is the same release here.
            let label = source.replace("__", "-").replace('_', "-");
            let handoff_suffix = document
                .handoff_suffix
                .context("a land lane's contract states handoff_suffix")?;
            ensure!(
                handoff_suffix == export.handoff_suffix,
                "{} writes its handoff as {}, not {handoff_suffix}",
                block.export,
                export.handoff_suffix
            );
            let rule = LandRule {
                source,
                changes_source: block.changes_source,
                member_name: block
                    .member_name
                    .context("a land lane states its member_name rule")?,
                completeness,
                reads_every_member: export.reads_every_member,
                listed_regions,
                snapshot_label: label,
                handoff_prefix: checked_prefix(document.handoff_prefix)?,
                handoff_suffix,
            };
            rule.member_regex()?;
            ensure!(
                block.release_unit.is_none(),
                "a land lane's release is its vintage's regions, not one object"
            );
            let compare_closed_at_once_when = block.compare.closed_at_once_when.clone();
            let (
                compare_bucket_prefix_length,
                compare_release_buckets_only,
                compare_release_scope,
                compare_geometry_tolerance,
            ) = checked_compare_block(&block.table, block.compare)?;
            return Ok(Self {
                lane,
                table,
                roles: BTreeMap::new(),
                export: block.export,
                kind,
                export_chunk_rows: None,
                handoff_prefix: Some(rule.handoff_prefix.clone()),
                land: Some(rule),
                compare_bucket_prefix_length,
                compare_release_buckets_only,
                compare_release_scope,
                compare_geometry_tolerance,
                compare_closed_at_once_when,
                releases_each_object: false,
            });
        }
        ensure!(
            block.source.is_none()
                && block.member_name.is_none()
                && block.changes_source.is_none()
                && block.completeness.is_none(),
            "a hub lane reads roles from the ledger month, not land member names"
        );
        ensure!(
            block.compare.closed_at_once_when.is_none(),
            "{}: two releases in a row close a key of a V-World table alone",
            block.table
        );
        let (
            compare_bucket_prefix_length,
            compare_release_buckets_only,
            compare_release_scope,
            compare_geometry_tolerance,
        ) = checked_compare_block(&block.table, block.compare)?;
        let releases_each_object = match block.release_unit.as_deref() {
            None => false,
            Some("object") => true,
            Some(other) => bail!("{}: release_unit {other:?} is not `object`", block.table),
        };
        // An object states one bucket's keys: compared against every bucket, the months it does not
        // hold would all read as removed.
        ensure!(
            !releases_each_object
                || (compare_release_buckets_only && compare_bucket_prefix_length > 0),
            "{}: a lane whose objects are releases compares only the buckets each release holds",
            block.table
        );
        let block_roles = block
            .roles
            .context("a hub lane names the roles of its release")?;
        let roles: Vec<&str> = block_roles.keys().map(String::as_str).collect();
        ensure!(
            roles == kind.roles(),
            "{} reads the roles {:?}, the contract names {roles:?}",
            block.export,
            kind.roles()
        );
        for slug in block_roles.values() {
            checked_slug(slug, "hubgokr__")?;
        }
        let handoff_prefix = if kind.loads_as_one_run() {
            ensure!(
                block.export_chunk_rows.is_some() == (kind != ExportKind::Title),
                "export_chunk_rows is for the Parquet exports and only them"
            );
            None
        } else {
            // The unit-area export cuts its own parts (`export_chunk_rows` rows each); a hub part
            // lane's engine reads its part size from the layout.
            ensure!(
                block.export_chunk_rows.is_some() == (kind == ExportKind::UnitArea),
                "only the unit-area export names its part size (export_chunk_rows)"
            );
            Some(checked_prefix(document.handoff_prefix)?)
        };
        Ok(Self {
            lane,
            table,
            roles: block_roles,
            export: block.export,
            kind,
            export_chunk_rows: block.export_chunk_rows,
            handoff_prefix,
            land: None,
            compare_bucket_prefix_length,
            compare_release_buckets_only,
            compare_release_scope,
            compare_geometry_tolerance,
            compare_closed_at_once_when: None,
            releases_each_object,
        })
    }
}

type CheckedCompare = (u32, bool, Option<String>, Option<String>);

fn checked_compare_block(table: &str, compare: CompareBlock) -> anyhow::Result<CheckedCompare> {
    let release_buckets_only = match compare.bucket_scope.as_deref() {
        None => false,
        Some("release") => true,
        Some(other) => bail!("{table}: compare.bucket_scope {other:?} is not `release`"),
    };
    // A PNU's 시도 is 2 characters; a bucket narrower than a register id's whole length still splits.
    ensure!(
        compare.bucket_prefix_length <= 19,
        "{table}: compare.bucket_prefix_length {} is wider than any key it buckets",
        compare.bucket_prefix_length
    );
    let contract = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(table)
        .with_context(|| format!("{table} has no lakehouse contract"))?;
    if let Some(scope) = compare.release_scope.as_deref() {
        ensure!(
            !release_buckets_only
                && contract
                    .current_row_latest()
                    .is_some_and(|latest| latest.key.contains(&scope) && latest.newest_first.len() == 2),
            "{table}: compare.release_scope {scope:?} is a key column of a table ordered by an edition, without bucket_scope"
        );
    }
    let tolerance = compare
        .geometry_tolerance
        .map(|tolerance| checked_tolerance(contract, &tolerance))
        .transpose()?;
    Ok((
        compare.bucket_prefix_length,
        release_buckets_only,
        compare.release_scope,
        tolerance,
    ))
}

/// A tolerance above 0 and at most 1 m, with a measured reason, over a geometry column of the
/// table outside the content whose checksum is a content column; as `GEOMETRY,CHECKSUM,METRES`.
fn checked_tolerance(
    contract: &lakehouse_domain::LakehouseTableContract,
    tolerance: &GeometryToleranceBlock,
) -> anyhow::Result<String> {
    let table = contract.table_name;
    let content = contract.content_columns();
    let GeometryToleranceBlock {
        geometry_column: geometry,
        checksum_column: checksum,
        metres,
        reason,
    } = tolerance;
    ensure!(
        *metres > 0.0 && *metres <= 1.0,
        "{table}: compare.geometry_tolerance.metres {metres} is not above 0 and at most 1"
    );
    ensure!(
        !reason.trim().is_empty(),
        "{table}: compare.geometry_tolerance states the measurement it rests on (reason)"
    );
    ensure!(
        content.contains(&checksum.as_str())
            && !content.contains(&geometry.as_str())
            && contract.columns.iter().any(|c| c.name == geometry.as_str()),
        "{table}: compare.geometry_tolerance compares {geometry}, a column outside the content,          when {checksum}, a content column, is the only difference"
    );
    Ok(format!("{geometry},{checksum},{metres}"))
}
