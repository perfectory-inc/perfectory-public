// one-off: until the last served Gold has moved to its `_versions` table (root ADR-0564 §6): no
// lane is left whose packs were baked from the table its Gold replaces, so no switch is left to
// check; this module and `show-gold-takeover-switch` go.
//! The content check of a takeover's one full bake (root ADR-0564 §6-5, the switch).
//!
//! The lane's packs were baked from the replaced table (`gold.<x>`); the lane now bakes its
//! versions table (`gold.<x>_versions`). The verdict before the switch said the two tables hold
//! the same rows for one build pair: the replaced table's build-tag commit and the versions
//! table's shadow commit of the same input pins. It said nothing of what the lane serves.
//!
//! So the switch is baked from that pair and nothing else: the bake script pins the full bake to
//! the shadow commit and refuses unless the packs reflect the replaced table's build
//! (`show-gold-takeover-switch`). Then every document must say what the served one says: its
//! content (the version stamp and the source set aside, a null read as absent, numbers and instants
//! compared as values, not as either engine writes them, as the expansion probe reads it, root
//! ADR-0320; rules.txt "no Spark byte emulation") equal, and no served PNU left without a document.
//! The served format changes once, at this bake; what it says does not. One difference
//! is the switch changing documents no Gold change explains (a renderer or a current-row rule that
//! reads the new table otherwise than the old) and refuses its dong before anything of it is
//! written, so nothing is published. Changes after the pair come by the next run's patch, through
//! the versions table's own change set.
//!
//! The check is not a switch to turn on: every base bake whose packs were baked from another
//! table than the lane's runs it, and a patch over such packs is refused. It reads each served
//! pack of a dong once (one GET per section and unit) and lists each section's served generation
//! once per shard. A document served as pages is compared by its first page.
//!
//! **Across catalogs** (root ADR-0564 §6-5, 2026-12-10 addendum). When the packs were baked from a
//! table of the frozen Basin catalog and the lane now bakes its table on Lakekeeper, no verdict-equal
//! build pair exists: the new table was built later, from later Silver. Each document that differs
//! is then explained by its Gold row: the served Basin table at the snapshot the packs reflect (the
//! one table, snapshot and metadata file the run's environment names, `collect_lane.basin_environment`)
//! beside the new table's current row. A row whose content moved explains its document, which is
//! taken and counted (the dong, the PNUs, each column that moved); a row that did not move leaves a
//! renderer or a current-row rule as the cause, and the dong is refused naming the PNU. No share
//! of differences passes as a number: a renderer bug on a tenth of the documents would.
//!
//! **Without the served rows** (the same addendum, option (a)): a served Basin table the 12-04 purge
//! took while its lane still served it (`fields::FIELD_COMPARED`) leaves only the documents. They
//! are compared field by field (`fields`): each dong records the two formats and what moved, and
//! the publish refuses a format change no declaration names.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context};
use foundation_publisher_core::by_pnu_gateway_contract::{
    pack_lane_content_column, BASIN_SETTINGS,
};
use foundation_publisher_core::json_values::canonical;
use foundation_shared_kernel::settings;
use lakehouse_domain::LakehouseRowVersions;
use serde_json::{Map as JsonMap, Value as JsonValue};

use super::expansion::{content, load_served_dong, same_content};
use super::read::{self, PackView, Resolved};
use super::sections::PackDocument;
use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::by_pnu_section_pack_manifest::SectionPacksState;
use crate::by_pnu_serving_store::ByPnuServingStore;
use crate::r2_layout::by_pnu_packs;

mod fields;
pub use fields::compare_documents;

/// What reads a served Basin table's rows: the publisher's `DuckDB` (root ADR-0559 §1: no new caller
/// of the hand-written scan), which lives in the executable, since a lane crate depends on the core
/// alone (root ADR-0200 §2).
pub trait BasinReader: Send + Sync {
    /// The rows of `contract`'s table whose metadata file is `metadata_location`, at `snapshot`, of
    /// the PNUs under `prefix` when given, each as the snapshot scan renders it.
    ///
    /// # Errors
    /// Whatever the read refuses.
    fn rows(
        &self,
        contract: &'static lakehouse_domain::LakehouseTableContract,
        metadata_location: &str,
        snapshot: i64,
        prefix: Option<&str>,
    ) -> anyhow::Result<Vec<JsonMap<String, JsonValue>>>;
}

pub use fields::Fields;

/// How many differing PNUs a refusal names.
const MAX_DIFFERING: usize = 20;

/// The switch's check: the served packs of the replaced table.
pub(super) struct Takeover {
    pub(super) served_table: String,
    /// The lane's table the switch bakes.
    table: String,
    /// The snapshot of `served_table` the served packs reflect.
    served_snapshot: String,
    view: PackView,
    schemas: Vec<String>,
    /// Across catalogs: the served Basin table's rows the differences are explained by.
    basin: Option<BasinRows>,
    /// Across catalogs without the served rows: the documents are compared field by field.
    by_fields: bool,
}

/// What the check compared, recorded in the export summary.
#[derive(Clone, Debug, Default, serde::Deserialize, Eq, PartialEq, serde::Serialize)]
pub struct TakeoverCheck {
    /// The table the served packs were baked from.
    pub served_table: String,
    /// Documents of this run held to their served answer.
    pub compared: u64,
    /// Across catalogs: the Basin snapshot the differences were explained by, and what moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basin_snapshot: Option<String>,
    #[serde(default, skip_serializing_if = "Explained::is_empty")]
    pub explained: Explained,
}

/// The documents a takeover across catalogs took because their Gold row moved: how many, the keys
/// the new table added or no longer holds, and for the rest each content column that moved; or,
/// without the served rows, what the documents compared field by field hold and how they differ.
#[derive(Clone, Debug, Default, serde::Deserialize, Eq, PartialEq, serde::Serialize)]
pub struct Explained {
    pub documents: u64,
    pub added: u64,
    pub removed: u64,
    pub columns: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Fields::is_empty")]
    pub fields: Fields,
}

impl Explained {
    fn is_empty(&self) -> bool {
        self.documents == 0 && self.fields.is_empty()
    }
}

impl std::ops::AddAssign<&Self> for Explained {
    fn add_assign(&mut self, other: &Self) {
        self.documents += other.documents;
        self.added += other.added;
        self.removed += other.removed;
        for (column, count) in &other.columns {
            *self.columns.entry(column.clone()).or_default() += count;
        }
        self.fields += &other.fields;
    }
}

/// Refuses to publish a switch compared field by field whose documents changed format at a path
/// its declaration does not name (root ADR-0564 §6-5, 2026-12-10 addendum
/// (a)); what moved is the bake's report ([`takeover_report`]). Every other switch passes: its dongs
/// were held to their served answers as they were baked.
///
/// # Errors
/// Refuses summaries of more than one served table, and an undeclared format change.
pub(super) fn field_verdict<'a>(
    checks: impl IntoIterator<Item = &'a TakeoverCheck>,
) -> anyhow::Result<()> {
    let checks = checks.into_iter().collect::<Vec<_>>();
    let Some(first) = checks.first() else {
        return Ok(());
    };
    ensure!(
        checks
            .iter()
            .all(|check| check.served_table == first.served_table),
        "the summaries' switches are from more than one served table"
    );
    let Some(declared) = fields::declared(&first.served_table) else {
        return Ok(());
    };
    if first.basin_snapshot.is_some() {
        return Ok(());
    }
    total(&checks).fields.verdict(&first.served_table, declared)
}

/// What the switch of `checks` explained, summed over its shards.
fn total(checks: &[&TakeoverCheck]) -> Explained {
    let mut total = Explained::default();
    for check in checks {
        total += &check.explained;
    }
    total
}

/// What the switch the shard summaries of one bake hold compared: the served table, the documents
/// held to their served answer and what moved; for a switch compared field by field, each format
/// change and each changed path with its documents and samples (each value written as its kind).
/// `None` for a bake that is no switch.
///
/// The bake lane prints it and puts it in its outcome, which Dagster keeps with the run: a step's
/// own log is in the run's scratch folder, and the publisher logs nothing below an error
/// (2026-12-10: the field comparisons of two switches were nowhere to be read after the run).
///
/// # Errors
/// A summary's switch that does not read as one.
pub fn takeover_report<'a>(
    summaries: impl IntoIterator<Item = &'a JsonValue>,
) -> anyhow::Result<Option<JsonValue>> {
    let checks = summaries
        .into_iter()
        .filter_map(|summary| summary.get("takeover").filter(|value| !value.is_null()))
        .map(|takeover| serde_json::from_value::<TakeoverCheck>(takeover.clone()))
        .collect::<Result<Vec<_>, _>>()
        .context("a shard summary's switch does not read as one")?;
    let Some(first) = checks.first() else {
        return Ok(None);
    };
    let total = total(&checks.iter().collect::<Vec<_>>());
    Ok(Some(serde_json::json!({
        "served_table": first.served_table,
        "compared": checks.iter().map(|check| check.compared).sum::<u64>(),
        "basin_snapshot": first.basin_snapshot,
        "documents": total.documents,
        "added": total.added,
        "removed": total.removed,
        "columns": total.columns,
        "report": total.fields.report(),
    })))
}

/// The served Basin table a takeover across catalogs explains its differences by, as the run's
/// environment names it: the table, the snapshot the packs reflect and that table's metadata file,
/// which the run's read-only pair reaches alone (root ADR-0564 §6-5, 2026-12-10 addendum).
#[derive(Debug, Eq, PartialEq)]
pub(super) struct BasinServed {
    pub(super) table: String,
    pub(super) snapshot: i64,
    pub(super) metadata_location: String,
}

impl BasinServed {
    /// The served Basin table the run's environment names; `None` when it names none.
    ///
    /// # Errors
    /// Refuses some of the three settings without the others, and a snapshot that is no id.
    pub(super) fn from_env(lane: ByPnuLane) -> anyhow::Result<Option<Self>> {
        let names = BASIN_SETTINGS.map(|name| lane.env(name));
        let [table, snapshot, metadata_location] = [
            settings::one(&names[0])?,
            settings::one(&names[1])?,
            settings::one(&names[2])?,
        ];
        match (table, snapshot, metadata_location) {
            (Some(table), Some(snapshot), Some(metadata_location)) => Ok(Some(Self {
                snapshot: crate::by_pnu_serving_pins::parse_snapshot(&snapshot)?,
                table,
                metadata_location,
            })),
            (None, None, None) => Ok(None),
            _ => anyhow::bail!(
                "the run names some of {names:?} and not all: the served Basin table is named whole \
                 or not at all (collect_lane.basin_environment)"
            ),
        }
    }
}

/// The contract the served Basin table `served` is read with, for the switch to the lane's
/// `table`.
///
/// - Its replaced shape: a versions table that took the served table's name (root ADR-0626 rule
///   7) is listed beside it under that name. An industrial complex table is stated by its own.
/// - The lane's table under its pre-switch name, `<replaced>_versions` (root ADR-0564 §1): its
///   lane was taken over on Basin, and its table moved to Lakekeeper under the name the registry
///   gives it with the same columns (#2021), so the packs serve the first name. It is read with the
///   lane's table's contract, as its current rows (2026-12-10: the 에너지 and 철거멸실 switches
///   found no contract for it). A table of another shape fails its scan.
fn basin_contract(
    served: &str,
    table: &str,
) -> Option<&'static lakehouse_domain::LakehouseTableContract> {
    let kinds = lakehouse_domain::by_pnu_kind_tables();
    kinds
        .iter()
        .find(|contract| {
            contract.table_name == served
                && matches!(contract.row_versions, LakehouseRowVersions::Replaced { .. })
        })
        .or_else(|| lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(served))
        .or_else(|| {
            let replaced = lakehouse_domain::replaced_of(table)?;
            (served == lakehouse_domain::versions_table_name(replaced, None))
                .then(|| kinds.iter().find(|contract| contract.table_name == table))
                .flatten()
        })
}

/// The served Basin table's rows of the shard, by the key a document answers for.
struct BasinRows {
    snapshot: i64,
    rows: BTreeMap<String, JsonMap<String, JsonValue>>,
}

impl Takeover {
    /// The check a base bake of `table` needs: its packs serve another table's documents.
    ///
    /// # Errors
    /// Refuses a patch over another table's packs: no change set spans two tables.
    pub(super) async fn needed(
        lane: ByPnuLane,
        table: &str,
        served: Option<SectionPacksState>,
        is_patch: bool,
        store: &ByPnuServingStore,
    ) -> anyhow::Result<Option<Self>> {
        let Some(state) = served else {
            return Ok(None);
        };
        if state.is_other_format()? {
            // Packs of the format this release deleted cannot be read: the whole generation is
            // held to nothing served, and the first 시도 baked alone is the check that judges it
            // (root ADR-0646 §6.3 PR 6).
            ensure!(
                !is_patch,
                "the lane's packs are of pack format {}, and a patch cannot go over them: the switch \
                 bakes a whole generation (root ADR-0646 §6.3 PR 6)",
                state.format_version
            );
            return Ok(None);
        }
        if state.gold_table == table {
            return Ok(None);
        }
        ensure!(
            !is_patch,
            "the lane's packs were baked from {}, and a patch of {table} cannot go over them: no \
             change set spans two tables; the switch bakes a whole generation (root ADR-0564 §6)",
            state.gold_table
        );
        let servable = state.servable_document_schema_versions(lane);
        Ok(Some(Self {
            served_table: state.gold_table.clone(),
            table: table.to_owned(),
            served_snapshot: state.reflected_gold_iceberg_snapshot_id.clone(),
            view: PackView::served(store, lane, &state).await?,
            schemas: servable.into_iter().collect(),
            basin: None,
            by_fields: false,
        }))
    }

    /// Across catalogs, reads the served Basin table's rows of the shard (`prefix`), each under the
    /// key its document answers for (`key`), to explain the switch's differences by. A run on the
    /// Lakekeeper catalog (`on_lakekeeper`) whose environment names no Basin table is refused: its
    /// packs serve a table it cannot compare rows of, and every difference would stop the switch.
    ///
    /// # Errors
    /// Refuses a named table or snapshot other than the served packs', a table no contract states,
    /// an unreadable metadata file, and a scan that does not account for every row.
    pub(super) async fn read_basin(
        &mut self,
        basin: Option<BasinServed>,
        on_lakekeeper: bool,
        prefix: Option<&str>,
        key: &(dyn Fn(&JsonMap<String, JsonValue>) -> anyhow::Result<String> + Sync),
        reader: &std::sync::Arc<dyn BasinReader>,
    ) -> anyhow::Result<()> {
        let Some(basin) = basin else {
            if on_lakekeeper && fields::declared(&self.served_table).is_some() {
                tracing::info!(
                    table = %self.served_table,
                    "Basin no longer holds the served table: the switch compares the documents field \
                     by field"
                );
                self.by_fields = true;
                return Ok(());
            }
            ensure!(
                !on_lakekeeper,
                "the packs serve {} at snapshot {}, a table of another catalog, and the run names no \
                 Basin table to explain the switch's differences by: the Lakekeeper stack's resolver \
                 names it in the served-tables parameter (root ADR-0564 §6-5, 2026-12-10 addendum)",
                self.served_table,
                self.served_snapshot
            );
            return Ok(());
        };
        ensure!(
            basin.table == self.served_table && basin.snapshot.to_string() == self.served_snapshot,
            "the run names {} at snapshot {}, and the packs serve {} at snapshot {}: the resolver's \
             parameter is stale; run it again before the switch",
            basin.table,
            basin.snapshot,
            self.served_table,
            self.served_snapshot
        );
        let contract = basin_contract(&basin.table, &self.table)
            .with_context(|| format!("no lakehouse contract states {}", basin.table))?;
        let (location, snapshot, prefix) = (
            basin.metadata_location.clone(),
            basin.snapshot,
            prefix.map(str::to_owned),
        );
        let reader = std::sync::Arc::clone(reader);
        let scanned = tokio::task::spawn_blocking(move || {
            reader.rows(contract, &location, snapshot, prefix.as_deref())
        })
        .await??;
        let mut rows = BTreeMap::new();
        for row in scanned {
            let key = key(&row)?;
            ensure!(
                !rows.contains_key(&key),
                "{} holds two rows for {key}",
                basin.table
            );
            rows.insert(key, row);
        }
        tracing::info!(
            table = %basin.table,
            snapshot = basin.snapshot,
            rows = rows.len(),
            "the switch explains its differences by the served Basin table"
        );
        self.basin = Some(BasinRows {
            snapshot: basin.snapshot,
            rows,
        });
        Ok(())
    }

    /// The dongs of the shard the served packs answer for: every one is checked, also those the
    /// new table holds no row of.
    pub(super) async fn served_dongs(
        &self,
        store: &ByPnuServingStore,
        in_shard: &(dyn Fn(&str) -> bool + Sync),
    ) -> anyhow::Result<BTreeSet<String>> {
        let mut dongs = BTreeSet::new();
        for section in &self.view.sections {
            for key in store
                .list_pack_keys(&section.name, section.generation, None)
                .await?
            {
                if let Some(parsed) = by_pnu_packs::parse_pack_key(self.view.lane, &key) {
                    dongs.insert(by_pnu_packs::dong_of(&parsed.unit).to_owned());
                }
            }
            for (_, units) in &section.patches {
                dongs.extend(
                    units
                        .iter()
                        .map(|unit| by_pnu_packs::dong_of(unit).to_owned()),
                );
            }
        }
        dongs.retain(|dong| in_shard(dong));
        Ok(dongs)
    }

    /// The summary record of the whole run.
    pub(super) fn record(&self, compared: u64, explained: Explained) -> TakeoverCheck {
        TakeoverCheck {
            served_table: self.served_table.clone(),
            compared,
            basin_snapshot: self.basin.as_ref().map(|basin| basin.snapshot.to_string()),
            explained,
        }
    }

    /// Holds one dong's documents (rendered from `rows`, one each) to its served answers; returns
    /// how many were compared and, across catalogs, what the differences' moved rows explain.
    ///
    /// # Errors
    /// Refuses the dong when a document differs from its served one, or a served PNU has no
    /// document now, unless across catalogs its Gold row moved.
    pub(super) async fn check_dong(
        &self,
        store: &ByPnuServingStore,
        dong: &str,
        documents: &[PackDocument],
        rows: &[&JsonMap<String, JsonValue>],
    ) -> anyhow::Result<(u64, Explained)> {
        let packs = load_served_dong(store, &self.view, dong).await?;
        let schemas = self.schemas.iter().map(String::as_str).collect::<Vec<_>>();
        if self.by_fields {
            return self.compare_fields(&packs, &schemas, dong, documents);
        }
        let mut differing = Vec::new();
        let rendered = documents
            .iter()
            .map(|document| document.pnu.as_str())
            .collect::<BTreeSet<_>>();
        for document in documents {
            let same = match read::resolve(&packs, &document.pnu)? {
                Resolved::Document(fragments) => {
                    match read::joined_bytes(self.view.lane, &schemas, &fragments) {
                        Ok(served) => same_content(&served, &document.bytes)?,
                        Err(_) => false,
                    }
                }
                Resolved::Tombstone | Resolved::Absent => false,
            };
            if !same {
                differing.push(document.pnu.clone());
            }
        }
        // A PNU served now that the new table no longer answers.
        for pnu in served_pnus(&packs)
            .iter()
            .filter(|pnu| !rendered.contains(pnu.as_str()))
        {
            if matches!(read::resolve(&packs, pnu)?, Resolved::Document(_)) {
                differing.push(pnu.clone());
            }
        }
        let compared = u64::try_from(documents.len())?;
        if let Some(basin) = &self.basin {
            let new = documents
                .iter()
                .zip(rows)
                .map(|(document, row)| (document.pnu.as_str(), *row))
                .collect::<BTreeMap<_, _>>();
            let explained = explain(&differing, &basin.rows, &new).map_err(|unmoved| {
                anyhow::anyhow!(
                    "legal dong {dong}: {} PNUs answer otherwise than the {} packs serve them though \
                     their Gold row did not move ({} at snapshot {} beside the new current row; \
                     first: {:?}): a renderer or a current-row rule changes them. Nothing of this \
                     dong is written and nothing is published (root ADR-0564 §6-5, 2026-12-10 \
                     addendum)",
                    unmoved.len(),
                    self.served_table,
                    self.served_table,
                    basin.snapshot,
                    unmoved.iter().take(MAX_DIFFERING).collect::<Vec<_>>()
                )
            })?;
            if !explained.is_empty() {
                tracing::info!(
                    dong,
                    documents = explained.documents,
                    added = explained.added,
                    removed = explained.removed,
                    columns = ?explained.columns,
                    "the switch took documents whose Gold row moved"
                );
            }
            return Ok((compared, explained));
        }
        let count = differing.len();
        differing.sort_unstable();
        differing.truncate(MAX_DIFFERING);
        ensure!(
            count == 0,
            "legal dong {dong}: {count} PNUs answer otherwise than the {} packs serve them (first: \
             {differing:?}): the switch changes documents its verdict-equal build pair does not. \
             Nothing of this dong is written and nothing is published (root ADR-0564 §6-5)",
            self.served_table
        );
        Ok((compared, Explained::default()))
    }
}

impl Takeover {
    /// Without the served rows: every document of the dong and every PNU served in it compared field
    /// by field, all taken; the publish judges the formats (`field_verdict`).
    fn compare_fields(
        &self,
        packs: &read::UnitPacks,
        schemas: &[&str],
        dong: &str,
        documents: &[PackDocument],
    ) -> anyhow::Result<(u64, Explained)> {
        let served_of = |pnu: &str| -> anyhow::Result<Option<JsonValue>> {
            Ok(match read::resolve(packs, pnu)? {
                Resolved::Document(fragments) => {
                    match read::joined_bytes(self.view.lane, schemas, &fragments) {
                        Ok(bytes) => Some(content(&bytes)?),
                        Err(_) => None,
                    }
                }
                Resolved::Tombstone | Resolved::Absent => None,
            })
        };
        let mut explained = Explained::default();
        let rendered = documents
            .iter()
            .map(|document| document.pnu.as_str())
            .collect::<BTreeSet<_>>();
        for document in documents {
            let served = served_of(&document.pnu)?;
            let new = content(&document.bytes)?;
            if explained.fields.compare(served.as_ref(), Some(&new)) {
                if served.is_some() {
                    explained.documents += 1;
                } else {
                    explained.added += 1;
                }
            }
        }
        for pnu in served_pnus(packs) {
            if !rendered.contains(pnu.as_str()) {
                if let Some(served) = served_of(&pnu)? {
                    explained.fields.compare(Some(&served), None);
                    explained.removed += 1;
                }
            }
        }
        if explained.documents + explained.added + explained.removed > 0 {
            tracing::info!(
                dong,
                documents = explained.documents,
                added = explained.added,
                removed = explained.removed,
                changed = ?explained
                    .fields
                    .changed
                    .iter()
                    .map(|(path, changed)| (path.as_str(), changed.documents))
                    .collect::<BTreeMap<_, _>>(),
                "the switch compared the dong's documents field by field"
            );
        }
        Ok((u64::try_from(documents.len())?, explained))
    }
}

/// Every PNU a served dong's packs hold an entry for.
fn served_pnus(packs: &read::UnitPacks) -> BTreeSet<String> {
    let mut served = BTreeSet::new();
    for section in &packs.sections {
        for pack in section
            .bases
            .iter()
            .chain(section.patches.iter().map(|(_, pack)| pack))
        {
            served.extend(pack.entries.iter().map(|entry| entry.pnu.clone()));
        }
    }
    served
}

/// What the Gold rows of the `differing` keys say: each served row (`basin`) beside its new current
/// row (`new`). A key one side lacks was added or removed; a key on both whose content columns
/// moved counts each such column. `Err` names the keys whose row did not move.
fn explain(
    differing: &[String],
    basin: &BTreeMap<String, JsonMap<String, JsonValue>>,
    new: &BTreeMap<&str, &JsonMap<String, JsonValue>>,
) -> Result<Explained, Vec<String>> {
    let mut explained = Explained::default();
    let mut unmoved = Vec::new();
    for key in differing {
        match (basin.get(key), new.get(key.as_str())) {
            (None, Some(_)) => explained.added += 1,
            (Some(_), None) => explained.removed += 1,
            (Some(served), Some(row)) => {
                let moved = moved_columns(served, row);
                if moved.is_empty() {
                    unmoved.push(key.clone());
                    continue;
                }
                for column in moved {
                    *explained.columns.entry(column.to_owned()).or_default() += 1;
                }
            }
            (None, None) => {
                unmoved.push(key.clone());
                continue;
            }
        }
        explained.documents += 1;
    }
    if unmoved.is_empty() {
        Ok(explained)
    } else {
        unmoved.sort_unstable();
        Err(unmoved)
    }
}

/// The content columns (a document's: `pack_lane_content_column`) whose values differ between two
/// rows of one key, read as the switch's content check reads documents: a `*_json` cell as the
/// values it says, a null as absent (`json_values::canonical`).
fn moved_columns<'a>(
    served: &'a JsonMap<String, JsonValue>,
    row: &'a JsonMap<String, JsonValue>,
) -> Vec<&'a str> {
    let columns = served
        .keys()
        .chain(row.keys())
        .map(String::as_str)
        .filter(|column| pack_lane_content_column(column))
        .collect::<BTreeSet<_>>();
    columns
        .into_iter()
        .filter(|column| value(column, served.get(*column)) != value(column, row.get(*column)))
        .collect()
}

fn value(column: &str, cell: Option<&JsonValue>) -> JsonValue {
    let mut value = match cell {
        Some(JsonValue::String(text)) if column.ends_with("_json") => {
            serde_json::from_str(text).unwrap_or_else(|_| JsonValue::String(text.clone()))
        }
        Some(value) => value.clone(),
        None => JsonValue::Null,
    };
    canonical(&mut value);
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOVED: &str = "9999900000100000001";
    const RESTAMPED: &str = "9999900000100000002";
    const REMOVED: &str = "9999900000100000003";
    const ADDED: &str = "9999900000100000004";
    const NOWHERE: &str = "9999900000100000005";

    fn row(pnu: &str, things: &str, stamp: &str) -> JsonMap<String, JsonValue> {
        serde_json::json!({
            "pnu": pnu, "things_json": things, "attached_via": "self",
            "row_digest": stamp, "source_snapshot_id": stamp, "published_at_utc": stamp,
        })
        .as_object()
        .cloned()
        .unwrap_or_default()
    }

    /// Root ADR-0564 §6-5, 2026-12-10 addendum: a document that differs across catalogs is taken
    /// only where its Gold row moved; one whose row moved only in its stamps, or in how an engine
    /// wrote the same JSON, names a renderer or a current-row rule and is refused.
    #[test]
    fn a_difference_across_catalogs_is_taken_only_where_its_gold_row_moved() {
        let basin = BTreeMap::from([
            (MOVED.to_owned(), row(MOVED, r#"{"n":1}"#, "basin")),
            (
                RESTAMPED.to_owned(),
                row(RESTAMPED, r#"{"n":1,"note":null}"#, "basin"),
            ),
            (REMOVED.to_owned(), row(REMOVED, r#"{"n":1}"#, "basin")),
        ]);
        let mut restamped = row(RESTAMPED, r#"{ "n": 1.0 }"#, "lakekeeper");
        restamped.insert("version_seq".to_owned(), 7.into());
        restamped.insert("row_state".to_owned(), JsonValue::Null);
        let (moved, added) = (
            row(MOVED, r#"{"n":2}"#, "lakekeeper"),
            row(ADDED, r#"{"n":1}"#, "lakekeeper"),
        );
        let new = BTreeMap::from([(MOVED, &moved), (RESTAMPED, &restamped), (ADDED, &added)]);
        let keys = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();

        let explained = explain(&keys(&[MOVED, REMOVED, ADDED]), &basin, &new);
        assert_eq!(
            explained,
            Ok(Explained {
                documents: 3,
                added: 1,
                removed: 1,
                columns: BTreeMap::from([("things_json".to_owned(), 1)]),
                fields: Fields::default(),
            })
        );
        assert_eq!(
            explain(&keys(&[NOWHERE, MOVED, RESTAMPED]), &basin, &new),
            Err(keys(&[RESTAMPED, NOWHERE]))
        );
        assert_eq!(explain(&[], &basin, &new), Ok(Explained::default()));
    }

    /// Option (a): the publish of a switch from a purged served table refuses an undeclared format
    /// change over all its summaries; a switch explained by Basin rows, or from another table,
    /// passes on.
    #[test]
    fn a_field_compared_switch_publishes_only_declared_formats() {
        let mut fields = Fields::default();
        fields.compare(
            Some(&serde_json::json!({"pnu": "p", "ledger": {"name": "x"}})),
            Some(&serde_json::json!({"pnu": "p", "ledger": {"title": "x"}})),
        );
        let check = |table: &str, basin_snapshot: Option<&str>| TakeoverCheck {
            served_table: table.to_owned(),
            compared: 1,
            basin_snapshot: basin_snapshot.map(str::to_owned),
            explained: Explained {
                documents: 1,
                fields: fields.clone(),
                ..Explained::default()
            },
        };
        let purged = fields::FIELD_COMPARED[0].0;
        let refused = field_verdict([&check(purged, None), &check(purged, None)])
            .expect_err("an undeclared format change was published");
        assert!(
            format!("{refused:#}").contains("ledger.title"),
            "{refused:#}"
        );
        field_verdict([&check(purged, Some("7"))]).expect("explained by Basin rows");
        field_verdict([&check("gold.building_panel", None)]).expect("not a purged served table");
        assert!(field_verdict([&check(purged, None), &check("gold.other", None)]).is_err());
    }

    /// 2026-12-10: two switches published and what they compared was nowhere to be read. The bake's
    /// report sums the shards' switches into what the run keeps: the counts and each changed path.
    #[test]
    fn a_bake_reports_what_its_switch_compared_over_all_shards() -> anyhow::Result<()> {
        let mut fields = Fields::default();
        fields.compare(
            Some(&serde_json::json!({"pnu": "p", "ledger": {"name": "x"}, "n": 1})),
            Some(&serde_json::json!({"pnu": "p", "ledger": {"title": "x"}, "n": 2})),
        );
        let shard = serde_json::json!({"takeover": TakeoverCheck {
            served_table: "gold.things".to_owned(),
            compared: 3,
            basin_snapshot: None,
            explained: Explained { documents: 1, fields, ..Explained::default() },
        }});
        let summaries = [
            shard.clone(),
            shard,
            serde_json::json!({"takeover": null}),
            serde_json::json!({}),
        ];
        let report = takeover_report(&summaries)?.expect("a switch was baked");
        assert_eq!(
            (
                &report["served_table"],
                &report["compared"],
                &report["documents"]
            ),
            (
                &serde_json::json!("gold.things"),
                &serde_json::json!(6),
                &serde_json::json!(2)
            )
        );
        let lines = report["report"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(JsonValue::as_str)
            .collect::<Vec<_>>();
        assert!(
            lines.contains(&"format ledger.name: string -> absent; 2 documents: string -> absent"),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"data n; 2 documents: number -> number"),
            "{lines:?}"
        );
        assert_eq!(
            takeover_report(&summaries[2..])?,
            None,
            "no switch, no report"
        );
        Ok(())
    }

    /// 2026-12-10: the 에너지 and 철거멸실 packs serve their versions tables under the Basin name
    /// `<replaced>_versions`; the lane's table is the same table under its registry name.
    #[test]
    fn a_served_versions_table_under_its_first_name_is_read_as_the_lane_s_table() {
        let read = basin_contract("gold.parcel_energy_versions", "gold.parcel_energy_use")
            .expect("the energy table under its Basin name");
        assert_eq!(read.table_name, "gold.parcel_energy_use");
        assert!(
            read.current_row_latest().is_some(),
            "read as its current rows"
        );
        assert!(
            basin_contract("gold.parcel_energy_versions", "gold.parcel_demolition").is_none(),
            "another lane's table"
        );
        let replaced = basin_contract("gold.parcel_sub_parcels", "gold.parcel_sub_parcel")
            .expect("a replaced table is stated by its own shape");
        assert!(matches!(
            replaced.row_versions,
            LakehouseRowVersions::Replaced { .. }
        ));
    }

    #[test]
    fn what_moved_adds_up_over_dongs() {
        let mut total = Explained::default();
        for _ in 0..2 {
            total += &Explained {
                documents: 2,
                added: 1,
                removed: 0,
                columns: BTreeMap::from([("things_json".to_owned(), 1)]),
                fields: Fields::default(),
            };
        }
        assert_eq!(
            (total.documents, total.added, total.columns["things_json"]),
            (4, 2, 2)
        );
    }
}
