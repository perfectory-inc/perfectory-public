//! What a section-pack lane's run decides before it bakes, as `by-pnu-serving-bake.sh` decided
//! it: the served state it starts from, whether and how it bakes, which generation or patch it
//! writes, and whether the shards it baked make one whole publish.

use std::collections::BTreeSet;

use anyhow::{bail, ensure, Context};
use foundation_publisher_core::code_change;
use serde_json::Value;

const STATE_SCHEMA: &str = "foundation-platform.by_pnu_serving_state.v2";

/// The document schemas the served packs hold against the one the export bakes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Schemas {
    Same,
    /// Only optional fields added: the change set decides, not the version.
    Expands,
    Breaks,
}

/// The lane's served section packs and its policy, from `show-<lane>-by-pnu-serving-state`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Served {
    /// The Gold table's head snapshot; `None` while it holds none.
    pub(super) gold: Option<String>,
    /// The highest section generation the packs serve.
    pub(super) base: u64,
    pub(super) base_objects: u64,
    pub(super) reflected: Option<String>,
    pub(super) live_patches: u64,
    pub(super) newest_patch: u64,
    pub(super) cumulative: u64,
    pub(super) highest_listed: u64,
    pub(super) highest_patch_listed: u64,
    pub(super) schema_now: String,
    pub(super) served_schemas: String,
    pub(super) schemas: Schemas,
    /// `<served revisions>-><export revision>` when the revisions differ.
    pub(super) revisions: Option<String>,
    /// The table the served packs were baked from, when they record one.
    pub(super) served_gold_table: Option<String>,
    /// The table the lane bakes now.
    pub(super) lane_gold_table: String,
    /// The packs are of another pack format than the contract's.
    pub(super) format_switch: bool,
    /// Why the lane publishes nothing, while a rollback holds it.
    pub(super) held: Option<String>,
    pub(super) max_patches: u64,
    pub(super) max_ratio: f64,
    pub(super) max_delta_fraction: f64,
}

/// The lane's state: not cut over yet (nothing to do until the operator's first publish), or what
/// it serves.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum LaneState {
    /// `gold`: the Gold table's head, which the lane's store serves nothing of yet.
    NotCutOver {
        gold: Option<String>,
    },
    Serves(Box<Served>),
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() && text != "-" => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// Python's truth of a JSON value, as the host script read the summaries.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

fn count(value: &Value, name: &str) -> anyhow::Result<u64> {
    value[name]
        .as_u64()
        .with_context(|| format!("the lane state's {name} is not a count"))
}

fn highest(value: &Value, name: &str) -> anyhow::Result<u64> {
    let listed = value[name]
        .as_array()
        .with_context(|| format!("{name} is not a list of numbers"))?;
    let mut highest = 0;
    for entry in listed {
        let number = entry
            .as_u64()
            .filter(|number| *number >= 1)
            .with_context(|| format!("{name} is not a list of numbers: {listed:?}"))?;
        highest = highest.max(number);
    }
    Ok(highest)
}

/// The served state of a lane that serves section packs.
///
/// # Errors
/// Refuses a state of another schema, a lane that serves per-PNU objects (it stays on the host),
/// and a state that is not well formed.
pub(super) fn served(state: &Value) -> anyhow::Result<LaneState> {
    ensure!(
        state["schema_version"] == STATE_SCHEMA,
        "unexpected lane state schema {}",
        state["schema_version"]
    );
    if state["cut_over"] == Value::Bool(false) {
        return Ok(LaneState::NotCutOver {
            gold: text(&state["gold_iceberg_snapshot_id"]),
        });
    }
    let packs = &state["section_packs"];
    ensure!(
        packs.is_object(),
        "the lane serves per-PNU objects, not section packs: its bake is the host's"
    );
    let policy = &state["policy"];
    let schema_now = state["document_schema_version"]
        .as_str()
        .context("the lane state names no document schema")?
        .to_owned();
    let served: Vec<String> = match packs["served_document_schema_versions"].as_array() {
        Some(listed) if !listed.is_empty() => listed.iter().filter_map(text).collect(),
        _ => vec![packs["document_schema_version"]
            .as_str()
            .context("the packs name no document schema")?
            .to_owned()],
    };
    let readable: Vec<String> = match state["readable_document_schema_versions"].as_array() {
        Some(listed) if !listed.is_empty() => listed.iter().filter_map(text).collect(),
        _ => vec![schema_now.clone()],
    };
    let served_set: BTreeSet<&String> = served.iter().collect();
    let schemas = if served_set.len() == 1 && served_set.contains(&schema_now) {
        Schemas::Same
    } else if readable.first() == Some(&schema_now)
        && served.iter().all(|schema| readable.contains(schema))
    {
        Schemas::Expands
    } else {
        Schemas::Breaks
    };
    let revisions = revisions(
        state["document_schema_revision"].as_u64(),
        &packs["served_document_schema_revisions"],
    );
    let base = packs["sections"]
        .as_array()
        .context("the packs list no sections")?
        .iter()
        .filter_map(|section| section["generation"].as_u64())
        .max()
        .context("the packs' sections name no generation")?;
    let served_gold_table =
        text(&packs["gold_table"]).or_else(|| text(&state["published"]["gold_table"]));
    Ok(LaneState::Serves(Box::new(Served {
        gold: text(&state["gold_iceberg_snapshot_id"]),
        base,
        base_objects: count(packs, "document_count")?,
        reflected: text(&packs["reflected_gold_iceberg_snapshot_id"]),
        live_patches: count(packs, "max_live_patches")?,
        newest_patch: count(packs, "newest_patch")?,
        cumulative: count(packs, "cumulative_changes")?,
        highest_listed: highest(packs, "generations_with_packs")?,
        highest_patch_listed: highest(packs, "patches_with_packs")?,
        served_schemas: served.join(","),
        schema_now,
        schemas,
        revisions,
        served_gold_table,
        lane_gold_table: state["gold_table"]
            .as_str()
            .context("the lane state names no Gold table")?
            .to_owned(),
        format_switch: packs["format_switch"].as_bool().unwrap_or(false),
        held: text(&state["held"]),
        max_patches: count(policy, "max_patches")?,
        max_ratio: policy["max_cumulative_change_ratio"]
            .as_f64()
            .context("the policy names no max_cumulative_change_ratio")?,
        max_delta_fraction: policy["max_delta_fraction"]
            .as_f64()
            .context("the policy names no max_delta_fraction")?,
    })))
}

fn revisions(export: Option<u64>, served: &Value) -> Option<String> {
    let export = export?;
    let served: Vec<u64> = served
        .as_array()?
        .iter()
        .map(Value::as_u64)
        .collect::<Option<_>>()?;
    let set: BTreeSet<u64> = served.into_iter().collect();
    if set.is_empty() || set == BTreeSet::from([export]) {
        return None;
    }
    let listed: Vec<String> = set.iter().map(u64::to_string).collect();
    Some(format!("{}->{export}", listed.join(",")))
}

impl Served {
    /// Whether the packs are of another table or another pack format than the lane bakes now.
    ///
    /// Another table is a takeover; another format is later work.
    ///
    /// Both are switched by one whole generation, its first 시도 alone first.
    pub(super) fn takeover(&self) -> bool {
        self.format_switch
            || self
                .served_gold_table
                .as_ref()
                .is_some_and(|served| served != &self.lane_gold_table)
    }

    /// What the switch is from, for the run's log: the served table, or the served pack format.
    pub(super) fn switched_from(&self) -> String {
        if self.format_switch {
            return "the served pack format".to_owned();
        }
        self.served_gold_table
            .clone()
            .unwrap_or_else(|| "-".to_owned())
    }

    /// The revision the change set records for a document whose schema grew or was revised; none
    /// for another, whose export is then given no revision: a setting is set or absent, never blank
    /// (`settings::setting`'s `non_blank`, which refused the blank one from W137b's #2112 on).
    pub(super) fn document_schema_revision(&self) -> Option<String> {
        if self.schemas == Schemas::Expands {
            return Some(format!("{} -> {}", self.served_schemas, self.schema_now));
        }
        self.revisions
            .as_ref()
            .map(|revisions| format!("{} revision {revisions}", self.schema_now))
    }
}

/// How a run bakes the lane.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Mode {
    /// A new generation of every section.
    Full,
    /// A patch of the change set over every section's served generation.
    Patch,
    /// Nothing changed: the manifest records the new snapshot.
    Reflect,
}

impl Mode {
    pub(super) const fn word(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Patch => "patch",
            Self::Reflect => "reflect",
        }
    }
}

/// What the run decides before any change set: a full generation and why, or the change set
/// decides.
pub(super) fn full_before_change_set(
    served: &Served,
    pinned: Option<&str>,
    gold_now: &str,
    forced: Option<&str>,
    rebuild: Option<&str>,
) -> Option<String> {
    if let Some(pinned) = pinned {
        return Some(format!(
            "finishing the full bake pinned to Gold snapshot {pinned} (Gold is now at {gold_now}); the next run patches it forward"
        ));
    }
    if served.format_switch {
        return Some("the served packs are of another pack format than the contract's".to_owned());
    }
    if served.takeover() {
        return Some(format!(
            "the served state was baked from {}, the lane now bakes {} (a takeover)",
            served.served_gold_table.as_deref().unwrap_or("-"),
            served.lane_gold_table
        ));
    }
    if let Some(reason) = forced {
        return Some(format!("forced by the operator: {reason}"));
    }
    if let Some(version) = rebuild.filter(|_| code_change::whole(rebuild)) {
        return Some(format!(
            "the lane's code moved to {version}: a bake records no code version, so it bakes whole again"
        ));
    }
    if served.schemas == Schemas::Breaks {
        return Some(format!(
            "the export bakes {} documents, the base holds {}",
            served.schema_now, served.served_schemas
        ));
    }
    if served.live_patches >= served.max_patches {
        return Some(format!(
            "the base carries {} patches, the contract's max_patches is {}",
            served.live_patches, served.max_patches
        ));
    }
    None
}

/// The change set's counts: upserts, deletes and new keys.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Change {
    pub(super) upserts: u64,
    pub(super) deletes: u64,
    pub(super) new: u64,
}

/// The change set's verdict (`export-gold-versions-change-set`).
pub(super) enum ChangeSet {
    Delta(Change),
    /// Past the break-even, explained by a record the contract accepts: a full bake is cheaper.
    ExplainedFull(String),
}

/// The change set's summary read: its verdict, or why nothing may be published.
///
/// # Errors
/// Refuses a change set whose baseline is gone, one that is no delta, and an unknown verdict.
pub(super) fn change_set(
    summary: &Value,
    served: &Served,
    gold: &str,
) -> anyhow::Result<ChangeSet> {
    let reflected = served.reflected.as_deref().unwrap_or("-");
    match summary["verdict"].as_str().unwrap_or_default() {
        "delta" => {
            let metrics = &summary["quality_metrics"];
            Ok(ChangeSet::Delta(Change {
                upserts: count(metrics, "upsert_count")?,
                deletes: count(metrics, "delete_count")?,
                new: count(metrics, "new_count")?,
            }))
        }
        "explained_full" => Ok(ChangeSet::ExplainedFull(evidence(summary))),
        "comparison_gone" => bail!(
            "no_comparison_snapshot: Gold no longer holds the reflected snapshot {reflected} (expired, rebuilt, or never existed), so the change set is unknown — that is not 'no change'. Nothing was published. An attended run with the full-bake reason tag re-bases the lane"
        ),
        "not_a_delta" => bail!(
            "not_a_delta: the change set from {reflected} to {gold} is more than max_delta_fraction {} of the table and no record explains it ({}) — possible corruption. Nothing was published",
            served.max_delta_fraction,
            evidence(summary)
        ),
        other => bail!("change_set_job_failed: the change set says {other:?}; nothing was published"),
    }
}

fn evidence(summary: &Value) -> String {
    let counts = summary["counts"]
        .as_object()
        .map(|counts| {
            counts
                .iter()
                .map(|(name, count)| format!("{name} {count}"))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let records = match &summary["explained_by"] {
        Value::Object(pairs) if !pairs.is_empty() => pairs
            .iter()
            .map(|(name, why)| format!("{name}: {}", why.as_str().unwrap_or_default()))
            .collect::<Vec<_>>()
            .join("; "),
        Value::Array(whys) if !whys.is_empty() => whys
            .iter()
            .map(|why| format!("record: {}", why.as_str().unwrap_or_default()))
            .collect::<Vec<_>>()
            .join("; "),
        _ => "none recorded".to_owned(),
    };
    format!("{counts}; {records}")
}

/// The mode a delta asks for and why.
pub(super) fn after_change_set(served: &Served, change: Change, gold: &str) -> (Mode, String) {
    let reflected = served.reflected.as_deref().unwrap_or("-");
    let changes = change.upserts + change.deletes;
    if changes == 0 {
        return (
            Mode::Reflect,
            format!("no row_digest differs between {reflected} and {gold}"),
        );
    }
    #[allow(clippy::cast_precision_loss)] // counts of documents, far below 2^52
    let ratio = (served.cumulative + changes) as f64 / served.base_objects.max(1) as f64;
    if ratio > served.max_ratio {
        return (
            Mode::Full,
            format!(
                "the patches would carry {} changes, over max_cumulative_change_ratio {} of the base's {}",
                served.cumulative + changes,
                served.max_ratio,
                served.base_objects
            ),
        );
    }
    (
        Mode::Patch,
        format!("{} upserts and {} deletes", change.upserts, change.deletes),
    )
}

/// What a run of the lane recorded before it was cut: the snapshot, mode and target it baked.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Progress {
    pub(super) gold_iceberg_snapshot_id: String,
    pub(super) mode: String,
    pub(super) base_generation: u64,
    pub(super) target: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) refused_incomplete: bool,
}

/// The 시도 a takeover bakes alone first (`by_pnu_serving_patches.takeover_first_sido` in the R2
/// contract), when the run meets a takeover whose first 시도 has not held yet and names no PREFIXES of
/// its own (owner 2026-12-16: never the whole country at once, and no person starts it). When
/// `first_sido_held` holds, the same run bakes the rest into the same generation and publishes it
/// whole: a second run would wait for an input to move, which nothing promises. When it does not, the
/// run ends with nothing published and the next one bakes that 시도 again. `None` when the run bakes
/// as it was asked, or resumes a bake whose first 시도 held.
pub(super) fn takeover_first(
    served: &Served,
    earlier: Option<&Progress>,
    prefixes: &[String],
) -> anyhow::Result<Option<Vec<String>>> {
    if !served.takeover() || !prefixes.is_empty() {
        return Ok(None);
    }
    let under_way = earlier.is_some_and(|earlier| {
        earlier.mode == "full"
            && !earlier.refused_incomplete
            && earlier.base_generation == served.base
            && earlier.target > served.base
    });
    if under_way {
        return Ok(None);
    }
    let first = &foundation_publisher_core::by_pnu_gateway_contract::by_pnu_serving_patch_policy()?
        .takeover_first_sido
        .prefix;
    Ok(Some(self::prefixes(Some(first))?))
}

/// Whether a takeover's first 시도 holds (`first_sido_held`): it baked documents and withheld none.
pub(super) fn first_sido_held(documents: u64, withheld: usize) -> bool {
    documents > 0 && withheld == 0
}

/// The snapshot an earlier full bake was pinned to, when its run was cut before it published and
/// the base it bakes over is still the served one; its shards' schemas are `baked`.
pub(super) fn pinned(
    earlier: Option<&Progress>,
    gold: &str,
    base: u64,
    schema_now: &str,
    baked: &BTreeSet<String>,
) -> Option<String> {
    let earlier = earlier?;
    let resumable = earlier.mode == "full"
        && !earlier.refused_incomplete
        && earlier.gold_iceberg_snapshot_id != gold
        && earlier.base_generation == base
        && earlier.target > base
        && baked.iter().all(|schema| schema == schema_now);
    resumable.then(|| earlier.gold_iceberg_snapshot_id.clone())
}

/// The generation (full) or patch the run writes, and whether it is a new one (`fresh`) or the one
/// an earlier run of the same snapshot half wrote.
pub(super) fn target(
    earlier: Option<&Progress>,
    gold: &str,
    mode: Mode,
    served: &Served,
) -> (u64, bool) {
    let full = mode == Mode::Full;
    let floor = if full {
        served.base
    } else {
        served.newest_patch
    };
    if let Some(earlier) = earlier {
        if earlier.gold_iceberg_snapshot_id == gold
            && earlier.mode == mode.word()
            && earlier.base_generation == served.base
            && earlier.target > floor
        {
            return (earlier.target, false);
        }
    }
    let (above, listed) = if full {
        (served.base, served.highest_listed)
    } else {
        (served.newest_patch, served.highest_patch_listed)
    };
    let same_kind = earlier
        .filter(|earlier| earlier.mode == mode.word() && earlier.base_generation == served.base)
        .map_or(0, |earlier| earlier.target);
    (above.max(listed).max(same_kind) + 1, true)
}

/// The shards a full bake starts with (`by-pnu-bake-shards.sh`).
pub(super) const FIRST_SHARDS: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// A shard the plan may hold: `all`, or a PNU prefix of one to ten digits.
pub(super) fn shard_valid(prefix: &str) -> bool {
    prefix == "all"
        || (!prefix.is_empty() && prefix.len() <= 10 && prefix.bytes().all(|b| b.is_ascii_digit()))
}

/// The shards a shard over the row cap splits into; `None` at full PNU length.
pub(super) fn shard_children(prefix: &str) -> Option<Vec<String>> {
    if prefix == "all" {
        return Some(
            FIRST_SHARDS
                .iter()
                .map(|shard| (*shard).to_owned())
                .collect(),
        );
    }
    (prefix.len() < 10).then(|| (0..10).map(|digit| format!("{prefix}{digit}")).collect())
}

/// An attended run's PNU prefixes (`PREFIXES`, comma-separated): each a shard, none inside another.
///
/// # Errors
/// Refuses a prefix that is no shard, `all`, and prefixes that overlap.
pub(super) fn prefixes(setting: Option<&str>) -> anyhow::Result<Vec<String>> {
    let Some(setting) = setting else {
        return Ok(Vec::new());
    };
    let prefixes: Vec<String> = setting
        .split(',')
        .map(str::trim)
        .filter(|prefix| !prefix.is_empty())
        .map(str::to_owned)
        .collect();
    for prefix in &prefixes {
        ensure!(
            prefix != "all" && shard_valid(prefix),
            "PREFIXES holds {prefix:?}: a prefix is one to ten digits of a PNU"
        );
        ensure!(
            !prefixes
                .iter()
                .any(|other| other != prefix && prefix.starts_with(other.as_str())),
            "PREFIXES holds {prefix:?} inside another of {prefixes:?}"
        );
    }
    Ok(prefixes)
}

/// The shards a full bake starts with when its first are `first`: those, then the shards that cover
/// every other PNU (the first shards, split where one of `first` lies inside), so no PNU is baked
/// twice or left out. Without `first`, [`FIRST_SHARDS`].
pub(super) fn cover(first: &[String]) -> Vec<String> {
    fn fill(prefix: String, first: &[String], rest: &mut Vec<String>) {
        if first.iter().any(|own| prefix.starts_with(own.as_str())) {
            return;
        }
        if first.iter().any(|own| own.starts_with(prefix.as_str())) {
            for digit in 0..10 {
                fill(format!("{prefix}{digit}"), first, rest);
            }
        } else {
            rest.push(prefix);
        }
    }
    let mut shards = first.to_vec();
    for shard in FIRST_SHARDS {
        fill(shard.to_owned(), first, &mut shards);
    }
    shards
}

/// Refuses a plan that does not hold each of `prefixes` as a shard of its own or inside one it
/// split: the plan of a generation half baked without them.
///
/// # Errors
/// A prefix the plan holds only inside a wider shard, or not at all.
pub(super) fn holds(plan: &[String], prefixes: &[String]) -> anyhow::Result<()> {
    for prefix in prefixes {
        ensure!(
            plan.iter().any(|shard| shard.starts_with(prefix.as_str())),
            "the shard plan of the generation being baked holds no shard {prefix} of its own ({}); the run bakes it whole without PREFIXES",
            plan.join(",")
        );
    }
    Ok(())
}

/// Whether the shard `prefix` is one a run limited to `prefixes` bakes: every shard when none is
/// named, else one inside a named prefix (a named one, or a part it was split into).
pub(super) fn within(prefix: &str, prefixes: &[String]) -> bool {
    prefixes.is_empty() || prefixes.iter().any(|own| prefix.starts_with(own.as_str()))
}

/// What baking one shard came to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Shard {
    Baked,
    /// More rows than one run may keep: its children are baked in its place.
    Split(Vec<String>),
}

/// Bakes the shards of `queue` inside `limit`, then asks `judge` (what is baked, what is left) once when any lie
/// outside it: held and `continues`, the same run bakes those too. Returns every shard when the whole is
/// baked and may be published; `None` when nothing may be. `keep` writes the plan a cut run resumes.
///
/// # Errors
/// What `keep`, `bake` or `judge` refuses, or a shard name that is none.
pub(super) fn bake_shards(
    mut queue: Vec<String>,
    limit: &[String],
    continues: bool,
    mut keep: impl FnMut(&[String]) -> anyhow::Result<()>,
    mut bake: impl FnMut(&str) -> anyhow::Result<Shard>,
    mut judge: impl FnMut(&[String], &[String]) -> anyhow::Result<bool>,
) -> anyhow::Result<Option<Vec<String>>> {
    let (mut done, mut deferred, mut limit) = (Vec::new(), Vec::new(), limit);
    loop {
        if queue.is_empty() {
            if deferred.is_empty() {
                return Ok(Some(done));
            }
            if !judge(&done, &deferred)? || !continues {
                return Ok(None);
            }
            queue = std::mem::take(&mut deferred);
            limit = &[];
        }
        let prefix = queue.remove(0);
        ensure!(
            shard_valid(&prefix),
            "refused: the shard plan holds '{prefix}'"
        );
        if !within(&prefix, limit) {
            deferred.push(prefix);
            continue;
        }
        match bake(&prefix)? {
            Shard::Baked => done.push(prefix),
            Shard::Split(children) => queue.extend(children),
        }
        keep(&[done.as_slice(), &deferred, &queue].concat())?;
    }
}

/// What the run is publishing.
#[derive(Clone, Copy, Debug)]
pub(super) struct Bake<'a> {
    pub(super) gold: &'a str,
    pub(super) mode: Mode,
    pub(super) generation: u64,
    pub(super) target: u64,
    pub(super) change: Option<Change>,
}

/// Whether the shards' summaries make the whole publish: `(documents, tombstones)`.
///
/// # Errors
/// Refuses overlapping shards, a shard of another snapshot, generation, patch or prefix, two
/// document schemas, two Gold row counts, and a bake that wrote fewer rows than it owes.
pub(super) fn complete(bake: Bake<'_>, shards: &[(String, Value)]) -> anyhow::Result<(u64, u64)> {
    ensure!(!shards.is_empty(), "no shard baked");
    let named: Vec<&str> = shards
        .iter()
        .map(|(prefix, _)| prefix.as_str())
        .filter(|prefix| *prefix != "all")
        .collect();
    let nested = named
        .iter()
        .any(|a| named.iter().any(|b| a != b && a.starts_with(b)));
    let distinct: BTreeSet<&str> = shards.iter().map(|(prefix, _)| prefix.as_str()).collect();
    ensure!(
        !nested
            && distinct.len() == shards.len()
            && !(distinct.contains("all") && shards.len() > 1),
        "shards overlap; their rows would count twice"
    );
    let full = bake.mode == Mode::Full;
    let (mut schemas, mut rows) = (BTreeSet::new(), BTreeSet::new());
    let (mut exported, mut tombstones) = (0, 0);
    for (prefix, summary) in shards {
        let baked = text(&summary["gold_iceberg_snapshot_id"]).unwrap_or_default();
        ensure!(
            baked == bake.gold,
            "shard {prefix} baked Gold snapshot {baked}, not {}; a bake of two snapshots is never published",
            bake.gold
        );
        schemas.insert(summary["document_schema_version"].to_string());
        let said = (
            if full && !truthy(&summary["section_generations"]) {
                summary["generation"].as_u64()
            } else {
                None
            },
            summary["patch"].as_u64(),
            summary["pnu_prefix"].as_str(),
        );
        let wanted = (
            full.then_some(bake.generation),
            (!full).then_some(bake.target),
            (prefix != "all").then_some(prefix.as_str()),
        );
        ensure!(
            said == wanted,
            "shard {prefix}'s summary is for generation {:?} patch {:?} prefix {:?}",
            said.0,
            said.1,
            said.2
        );
        rows.insert(summary["gold_record_count"].to_string());
        exported += count(summary, "exported_row_count")?;
        tombstones += summary["tombstone_count"].as_u64().unwrap_or(0);
    }
    ensure!(
        schemas.len() == 1,
        "shards baked different document schemas {schemas:?}; a bake of two schemas is never published"
    );
    ensure!(
        rows.len() == 1,
        "shards scanned different Gold row counts {rows:?}"
    );
    if full {
        let total: u64 = shards[0].1["gold_record_count"]
            .as_u64()
            .context("the shards name no Gold row count")?;
        ensure!(
            exported == total && tombstones == 0,
            "incomplete bake: shards exported {exported} of the Gold snapshot's {total} rows; the manifest stays where it is"
        );
        return Ok((total, 0));
    }
    let change = bake.change.context("a patch has a change set")?;
    ensure!(
        exported == change.upserts && tombstones == change.deletes,
        "incomplete patch: shards wrote {exported} of {} upserts and {tombstones} of {} tombstones; the manifest stays where it is",
        change.upserts,
        change.deletes
    );
    Ok((exported, tombstones))
}

/// The edition barrier (`edition_lockstep_gate.py`) for a lane of the served
/// universe, as far as this lane can read it: with one promotion in the parcel source contract every
/// Gold and the tiles are on the served edition, so it is open. Past one, the barrier's Golds are
/// read across both catalogs and the tile bake's state on the host, which a lane on AWS cannot: it
/// stays shut (the run fails, nothing is published) until those move.
///
/// # Errors
/// The barrier cannot be read from here.
pub(super) fn edition_barrier(contract: &Value) -> anyhow::Result<()> {
    let promotions = contract["promotions"]
        .as_array()
        .context("the parcel source contract lists no promotions")?;
    ensure!(
        promotions.len() <= 1,
        "the served parcel edition was promoted {} times: whether every Gold of the served universe and the tiles are on it is read from the Basin catalog and the host's tile bake, which this lane cannot read; it publishes once they move",
        promotions.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests;
