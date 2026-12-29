//! What explains a change of any size: the code that builds the table moved, or another rule wrote the rows of an
//! input it reads. Both drivers ask it here, one of the lanes that build a 시도 at a time and one of the whole tables.

use std::collections::{BTreeMap, BTreeSet};

use foundation_publisher_core::{code_change, lakehouse_catalog::contract_table};
use lakehouse_infrastructure::{
    iceberg_rest_catalog::REBUILD_MARK, IcebergRestCatalog, IcebergSnapshotSummary,
};

use crate::gold_versions_commit::CODE_VERSION_PROPERTY;

/// Where a commit names the rule that wrote its rows: the code version a load read its objects again under, the one a
/// versions build ran, the rebuild the table's past starts at. A load of what is new and a compaction name none.
const RULE_NAMES: [&str; 3] = [
    code_change::COMMIT_SUMMARY,
    CODE_VERSION_PROPERTY,
    REBUILD_MARK,
];

/// The rule that wrote rows of an input after its older pin and none up to it. `before` is the older pin and its
/// ancestors, `now` the newer one's, each newest first; `recorded` is every object the input's loads took.
///
/// `None` also when the older pin is no longer held: nothing says what wrote its rows.
fn another_rule(
    before: &[IcebergSnapshotSummary],
    now: &[IcebergSnapshotSummary],
    recorded: &BTreeSet<String>,
) -> Option<String> {
    let from = before.first()?.snapshot_id;
    let since: Vec<_> = now
        .iter()
        .take_while(|commit| commit.snapshot_id != from)
        .collect();
    let taken_since: BTreeSet<_> = since
        .iter()
        .flat_map(|commit| commit.ingested_objects())
        .collect();
    RULE_NAMES.into_iter().find_map(|name| {
        let rule = since.iter().find_map(|commit| commit.summary.get(name))?;
        let known = before
            .iter()
            .find_map(|commit| commit.summary.get(name))
            .map_or_else(
                || {
                    // A pin outlives the commits before it, and with them the name of its rule; what was read under the
                    // rule stays recorded.
                    // shortcut: a release's load keeps no record past expiry, so its rule explains once more when a
                    // second load names it that late; append it keeping the record if a lane ever does.
                    let under = code_change::recorded_as("", Some(rule));
                    recorded
                        .difference(&taken_since)
                        .any(|object| object.ends_with(&under))
                },
                |named| named == rule,
            );
        (!known).then(|| format!("{name} {rule}"))
    })
}

/// A run's code and pins, and the inputs another rule wrote since the older pins of the builds before it.
pub(super) struct Explanations<'a> {
    code: &'a str,
    pins: &'a BTreeMap<String, i64>,
    /// By the input and the older pin.
    rewritten: BTreeMap<(&'a str, i64), String>,
}

impl<'a> Explanations<'a> {
    /// Reads what wrote the inputs, given the code version and the pins of every build the run may compare with.
    ///
    /// # Errors
    /// The catalog does not answer, or an input is no contract table.
    pub(super) async fn read<'b>(
        catalog: &IcebergRestCatalog,
        (code, pins): (&'a str, &'a BTreeMap<String, i64>),
        before: impl Iterator<Item = (&'b str, &'b BTreeMap<String, i64>)>,
    ) -> anyhow::Result<Self> {
        let mut asked: BTreeMap<_, BTreeSet<i64>> = BTreeMap::new();
        // A build of another code version is explained by that alone.
        for (input, from, to) in before
            .filter(|(built_under, _)| !code_change::moved(Some(built_under), code))
            .flat_map(|(_, from)| moved(from, pins))
        {
            asked.entry((input, to)).or_default().insert(from);
        }
        let mut rewritten = BTreeMap::new();
        for ((input, to), older) in asked {
            let table = contract_table(input)?;
            let past = |snapshot| catalog.load_snapshot_history(table, snapshot);
            let now = past(to).await?.unwrap_or_default();
            let recorded = catalog
                .load_ingested_batch_objects(table)
                .await?
                .unwrap_or_default();
            for from in older {
                let before = past(from).await?.unwrap_or_default();
                if let Some(rule) = another_rule(&before, &now, &recorded) {
                    let why = format!("{input} was written by another rule ({rule})");
                    rewritten.insert((input, from), why);
                }
            }
        }
        Ok(Self {
            code,
            pins,
            rewritten,
        })
    }

    /// Why what a build of `code_version` made from the pins `from` may change by any amount; `None` when nothing says
    /// so. A rule explains one build alone: the next one's pins hold the rows it wrote.
    pub(super) fn since(&self, code_version: &str, from: &BTreeMap<String, i64>) -> Option<String> {
        if code_change::moved(Some(code_version), self.code) {
            return Some(format!("the code version moved to {}", self.code));
        }
        let rewritten: Vec<&str> = moved(from, self.pins)
            .into_iter()
            .filter_map(|(input, from, _)| Some(self.rewritten.get(&(input, from))?.as_str()))
            .collect();
        (!rewritten.is_empty()).then(|| rewritten.join(", "))
    }
}

/// The inputs `pins` holds at another snapshot than `from`, with the two. One `from` does not name came with the
/// lane's code.
fn moved<'a>(
    from: &BTreeMap<String, i64>,
    pins: &'a BTreeMap<String, i64>,
) -> Vec<(&'a str, i64, i64)> {
    pins.iter()
        .filter_map(|(input, to)| {
            let from = from.get(input).filter(|from| *from != to)?;
            Some((input.as_str(), *from, *to))
        })
        .collect()
}
