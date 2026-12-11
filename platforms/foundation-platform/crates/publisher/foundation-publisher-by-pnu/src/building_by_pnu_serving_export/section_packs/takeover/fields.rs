// one-off: goes with its parent module (takeover.rs), when the last served Gold has moved.
//! A switch across catalogs whose served Basin table is gone (root ADR-0564 §6-5, 2026-12-10
//! addendum, coordinator option (a)): the served documents compared with the new ones field by
//! field.
//!
//! The served rows are gone, so no difference can be explained by its Gold row. What the two
//! document sets still say is their format and their values. A field's path (`a.b`, a list's items
//! `a[]`) holds values of kinds (string, number, bool, an empty list or object). Where the served
//! documents and the new documents do not hold a path in the same kinds (renamed, missing, added,
//! another kind) the format changed: every such path is named, with what the addendum says of it,
//! or the switch is refused. Everything else that differs is data, counted per path; its source
//! rows are gone, so the counts claim nothing more. No share of documents decides either: a path
//! is a format change by the kinds the two sets hold, however many documents show it.
//!
//! A list's values are compared as one collection per path, so in a kind that changes with time (an
//! auction's rounds) nearly every path of the list differs once its elements are replaced. What
//! tells a replaced element from a changed one is the pairing (W136's T17 rule, one implementation
//! with the probe's): the list's object elements of both sides are paired by their identity members
//! (a name ending in one of [`IDENTITY_SUFFIXES`], a plain value), and the paths a pair differs in
//! are counted apart. An identity two elements of a document share, or none, pairs nothing. The
//! pairing is evidence alone: the verdict stays the kinds'.

use std::collections::{BTreeMap, BTreeSet};
use std::io::BufRead;

use anyhow::{ensure, Context};
use serde_json::{json, Value as JsonValue};

/// How many change shapes a path keeps as samples.
const SAMPLES: usize = 3;

/// The pseudo-path of documents whose every path holds the same values, in another order.
const ORDER: &str = "(order)";

/// The endings of a list element's members that name it (a round's 공매조건번호 `*_no`, an item's
/// 관리번호, a file's `sha256`): its identity, by which the two sides' elements are paired.
const IDENTITY_SUFFIXES: &[&str] = &["_no", "_nsq", "_id", "_number", "_seq", "sha256"];

/// The served Basin tables the 12-04 purge took while their lanes' packs still reflected them, so
/// their switch compares documents field by field; each with its format changes: the path and what
/// the 2026-12-10 addendum (a) of root ADR-0564 §6-5 says the served Spark Gold did and the
/// `_versions` table does.
pub(super) const FIELD_COMPARED: &[(&str, &[(&str, &str)])] = &[
    ("gold.parcel_sub_parcels", &[]),
    ("gold.parcel_building_permits", &[]),
    ("gold.parcel_factories", &[]),
];

/// The format changes a served table's switch declares, when it is compared field by field.
pub(super) fn declared(served_table: &str) -> Option<&'static [(&'static str, &'static str)]> {
    FIELD_COMPARED
        .iter()
        .find(|(table, _)| *table == served_table)
        .map(|(_, formats)| *formats)
}

/// What the documents compared field by field hold and how they differ.
#[derive(Clone, Debug, Default, serde::Deserialize, Eq, PartialEq, serde::Serialize)]
pub struct Fields {
    /// Every `path:kind` a served document holds.
    pub served: BTreeSet<String>,
    /// Every `path:kind` a new document holds.
    pub new: BTreeSet<String>,
    /// Per path: the documents whose values there differ.
    pub changed: BTreeMap<String, Changed>,
    /// Per list path (`a[]`): its object elements on both sides and their pairs by identity.
    #[serde(default)]
    pub paired: BTreeMap<String, Paired>,
}

/// A list path's object elements, in the documents that differ: how many each side holds, how many
/// pairs one identity makes, and how many of those pairs differ.
#[derive(Clone, Debug, Default, serde::Deserialize, Eq, PartialEq, serde::Serialize)]
pub struct Paired {
    pub served: u64,
    pub new: u64,
    pub pairs: u64,
    pub differ: u64,
}

/// The documents whose values at one path differ, and a few shapes of the change, each value
/// written as its kind alone (`string -> absent`, `number×2 -> number×3`).
#[derive(Clone, Debug, Default, serde::Deserialize, Eq, PartialEq, serde::Serialize)]
pub struct Changed {
    pub documents: u64,
    pub samples: Vec<String>,
    /// The pairs of list elements under one identity whose values here differ.
    #[serde(default)]
    pub paired_differ: u64,
}

impl Fields {
    pub(super) fn is_empty(&self) -> bool {
        self.served.is_empty() && self.new.is_empty()
    }

    /// Adds both documents' paths to the two vocabularies and, where both exist and differ, counts
    /// the document under each path whose values differ. Returns whether they differ.
    pub(super) fn compare(&mut self, served: Option<&JsonValue>, new: Option<&JsonValue>) -> bool {
        let (served_paths, new_paths) = (
            served.map(flatten).unwrap_or_default(),
            new.map(flatten).unwrap_or_default(),
        );
        for (paths, vocabulary) in [
            (&served_paths, &mut self.served),
            (&new_paths, &mut self.new),
        ] {
            for (path, values) in paths {
                vocabulary.extend(values.iter().map(|value| format!("{path}:{}", kind(value))));
            }
        }
        let (Some(served), Some(new)) = (served, new) else {
            return served.is_some() != new.is_some();
        };
        if served == new {
            return false;
        }
        let mut moved = false;
        for path in served_paths
            .keys()
            .chain(new_paths.keys())
            .collect::<BTreeSet<_>>()
        {
            let (before, after) = (
                served_paths.get(path).map_or(&[][..], Vec::as_slice),
                new_paths.get(path).map_or(&[][..], Vec::as_slice),
            );
            if sorted(before) != sorted(after) {
                moved = true;
                self.count(path, format!("{} -> {}", shape(before), shape(after)));
            }
        }
        if !moved {
            self.count(ORDER, "same values -> another order".to_owned());
        }
        self.pair(served, new);
        true
    }

    /// Pairs the two documents' list elements by identity and counts, per path, the pairs that
    /// differ there.
    fn pair(&mut self, served: &JsonValue, new: &JsonValue) {
        let (served_lists, new_lists) = (elements(served), elements(new));
        for list in served_lists
            .keys()
            .chain(new_lists.keys())
            .collect::<BTreeSet<_>>()
        {
            let (before, after) = (served_lists.get(list), new_lists.get(list));
            let paired = self.paired.entry(list.clone()).or_default();
            paired.served += before.map_or(0, |held| held.elements);
            paired.new += after.map_or(0, |held| held.elements);
            let (Some(before), Some(after)) = (before, after) else {
                continue;
            };
            for (identity, served_element) in &before.by_identity {
                let (Some(served_element), Some(Some(new_element))) =
                    (served_element, after.by_identity.get(identity))
                else {
                    continue;
                };
                paired.pairs += 1;
                if served_element == new_element {
                    continue;
                }
                paired.differ += 1;
                let (inner_before, inner_after) = (
                    flatten_at(served_element, list.clone()),
                    flatten_at(new_element, list.clone()),
                );
                for path in inner_before
                    .keys()
                    .chain(inner_after.keys())
                    .collect::<BTreeSet<_>>()
                {
                    let (one, other) = (
                        inner_before.get(path).map_or(&[][..], Vec::as_slice),
                        inner_after.get(path).map_or(&[][..], Vec::as_slice),
                    );
                    if sorted(one) != sorted(other) {
                        self.changed.entry(path.clone()).or_default().paired_differ += 1;
                    }
                }
            }
        }
    }

    fn count(&mut self, path: &str, sample: String) {
        let changed = self.changed.entry(path.to_owned()).or_default();
        changed.documents += 1;
        if changed.samples.len() < SAMPLES && !changed.samples.contains(&sample) {
            changed.samples.push(sample);
        }
    }

    /// Each path whose kinds the served and the new documents do not share: (served, new) kinds.
    pub(super) fn formats(&self) -> BTreeMap<&str, (BTreeSet<&str>, BTreeSet<&str>)> {
        let mut kinds: BTreeMap<&str, (BTreeSet<&str>, BTreeSet<&str>)> = BTreeMap::new();
        for (vocabulary, served) in [(&self.served, true), (&self.new, false)] {
            for entry in vocabulary {
                if let Some((path, kind)) = entry.rsplit_once(':') {
                    let (before, after) = kinds.entry(path).or_default();
                    if served { before } else { after }.insert(kind);
                }
            }
        }
        kinds.retain(|_, (before, after)| before != after);
        kinds
    }

    /// The report: each format change, then each path whose data changed, with its documents and
    /// samples.
    pub(super) fn report(&self) -> Vec<String> {
        let formats = self.formats();
        let changed = |path: &str| {
            self.changed.get(path).map_or_else(String::new, |changed| {
                let paired = if changed.paired_differ == 0 {
                    String::new()
                } else {
                    format!(" ({} paired elements differ here)", changed.paired_differ)
                };
                let samples = if changed.samples.is_empty() {
                    String::new()
                } else {
                    format!(": {}", changed.samples.join(", "))
                };
                format!("; {} documents{paired}{samples}", changed.documents)
            })
        };
        let kinds = |kinds: &BTreeSet<&str>| {
            if kinds.is_empty() {
                "absent".to_owned()
            } else {
                kinds.iter().copied().collect::<Vec<_>>().join("|")
            }
        };
        let mut lines = formats
            .iter()
            .map(|(path, (before, after))| {
                format!(
                    "format {path}: {} -> {}{}",
                    kinds(before),
                    kinds(after),
                    changed(path)
                )
            })
            .collect::<Vec<_>>();
        lines.extend(
            self.changed
                .keys()
                .filter(|path| !formats.contains_key(path.as_str()))
                .map(|path| format!("data {path}{}", changed(path))),
        );
        lines.extend(self.paired.iter().map(|(list, paired)| {
            format!(
                "elements {list}: {} served, {} new, {} pairs by identity, {} of them differ",
                paired.served, paired.new, paired.pairs, paired.differ
            )
        }));
        lines
    }

    /// Refuses a format change no declaration names: the switch publishes only what the addendum
    /// explains.
    pub(super) fn verdict(
        &self,
        served_table: &str,
        declared: &[(&str, &str)],
    ) -> anyhow::Result<()> {
        let undeclared = self
            .formats()
            .into_keys()
            .filter(|path| !declared.iter().any(|(named, _)| named == path))
            .collect::<Vec<_>>();
        ensure!(
            undeclared.is_empty(),
            "the switch from {served_table}, compared field by field, changes the documents' format \
             at {undeclared:?}, which no declaration names: each format change is named and explained \
             (root ADR-0564 §6-5, 2026-12-10 addendum (a)). Nothing is published.\n{}",
            self.report().join("\n")
        );
        Ok(())
    }
}

/// One pair the comparison command reads: the served document and the new one of a key, either
/// absent (or `null`) when that side has none.
#[derive(serde::Deserialize)]
struct Pair {
    #[serde(default)]
    served: Option<JsonValue>,
    #[serde(default)]
    new: Option<JsonValue>,
}

/// Compares the document pairs of `lines` (one JSON object a line, `{"served": .., "new": ..}`) field
/// by field, as the switch does: the comparison the probe's takeover step asks of the publisher
/// (`compare-takeover-documents`), so a takeover's documents are compared by one implementation.
/// Returns the pairs read, those that differ, each format change (path: the served and the new
/// kinds), each path whose data changed (documents, samples) and the report's lines.
///
/// # Errors
/// Refuses a line that is no such pair.
pub fn compare_documents(lines: impl BufRead) -> anyhow::Result<JsonValue> {
    let mut fields = Fields::default();
    let (mut pairs, mut differ) = (0_u64, 0_u64);
    for (number, line) in lines.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        // An object only: serde would also read a list `[served, new]` as the struct.
        let pair = serde_json::from_str::<JsonValue>(&line)
            .ok()
            .filter(JsonValue::is_object)
            .and_then(|object| serde_json::from_value::<Pair>(object).ok())
            .with_context(|| {
                format!(
                    "line {} is no {{\"served\": .., \"new\": ..}} pair",
                    number + 1
                )
            })?;
        let (served, new) = (
            pair.served.filter(|value| !value.is_null()),
            pair.new.filter(|value| !value.is_null()),
        );
        pairs += 1;
        differ += u64::from(fields.compare(served.as_ref(), new.as_ref()));
    }
    let formats = fields
        .formats()
        .into_iter()
        .map(|(path, (served, new))| (path.to_owned(), json!({"served": served, "new": new})))
        .collect::<serde_json::Map<_, _>>();
    Ok(json!({
        "pairs": pairs,
        "differ": differ,
        "formats": formats,
        "changed": fields.changed,
        "paired": fields.paired,
        "report": fields.report(),
    }))
}

impl std::ops::AddAssign<&Fields> for Fields {
    fn add_assign(&mut self, other: &Fields) {
        self.served.extend(other.served.iter().cloned());
        self.new.extend(other.new.iter().cloned());
        for (list, paired) in &other.paired {
            let total = self.paired.entry(list.clone()).or_default();
            total.served += paired.served;
            total.new += paired.new;
            total.pairs += paired.pairs;
            total.differ += paired.differ;
        }
        for (path, changed) in &other.changed {
            let total = self.changed.entry(path.clone()).or_default();
            total.documents += changed.documents;
            total.paired_differ += changed.paired_differ;
            for sample in &changed.samples {
                if total.samples.len() < SAMPLES && !total.samples.contains(sample) {
                    total.samples.push(sample.clone());
                }
            }
        }
    }
}

/// Each leaf path of a document and its values: an object's keys joined by `.`, a list's items
/// under `[]`; an empty list or object is a value of its own kind.
fn flatten(document: &JsonValue) -> BTreeMap<String, Vec<JsonValue>> {
    flatten_at(document, String::new())
}

/// [`flatten`] of a value found at `at` (a list element under its list's path).
fn flatten_at(value: &JsonValue, at: String) -> BTreeMap<String, Vec<JsonValue>> {
    fn walk(value: &JsonValue, path: String, paths: &mut BTreeMap<String, Vec<JsonValue>>) {
        match value {
            JsonValue::Object(fields) if !fields.is_empty() => {
                for (key, inner) in fields {
                    walk(inner, member(&path, key), paths);
                }
            }
            JsonValue::Array(items) if !items.is_empty() => {
                for item in items {
                    walk(item, format!("{path}[]"), paths);
                }
            }
            leaf => paths.entry(path).or_default().push(leaf.clone()),
        }
    }
    let mut paths = BTreeMap::new();
    walk(value, at, &mut paths);
    paths
}

/// The path of `key` in the object at `path`.
fn member(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

/// A list path's object elements in one document, and those of them an identity names alone.
#[derive(Default)]
struct Held<'a> {
    elements: u64,
    /// Per identity (its members, written in name order): the element, or `None` when two share it.
    by_identity: BTreeMap<String, Option<&'a JsonValue>>,
}

/// Each list path's object elements of a document, by identity (see [`IDENTITY_SUFFIXES`]); the
/// lists of every element of one list are gathered under one path, as [`flatten`] gathers values.
fn elements(document: &JsonValue) -> BTreeMap<String, Held<'_>> {
    fn walk<'a>(value: &'a JsonValue, path: &str, lists: &mut BTreeMap<String, Held<'a>>) {
        match value {
            JsonValue::Object(fields) => {
                for (key, inner) in fields {
                    walk(inner, &member(path, key), lists);
                }
            }
            JsonValue::Array(items) => {
                let path = format!("{path}[]");
                for item in items {
                    if let JsonValue::Object(members) = item {
                        let identity = members
                            .iter()
                            .filter(|(name, value)| {
                                IDENTITY_SUFFIXES
                                    .iter()
                                    .any(|suffix| name.ends_with(suffix))
                                    && !value.is_object()
                                    && !value.is_array()
                            })
                            .map(|(name, value)| (name.as_str(), value.to_string()))
                            .collect::<BTreeMap<_, _>>();
                        let held = lists.entry(path.clone()).or_default();
                        held.elements += 1;
                        if !identity.is_empty() {
                            let named = identity
                                .iter()
                                .map(|(name, value)| format!("{name}={value}"))
                                .collect::<Vec<_>>()
                                .join(",");
                            held.by_identity
                                .entry(named)
                                .and_modify(|shared| *shared = None)
                                .or_insert(Some(item));
                        }
                    }
                    walk(item, &path, lists);
                }
            }
            _ => {}
        }
    }
    let mut lists = BTreeMap::new();
    walk(document, "", &mut lists);
    lists
}

fn kind(value: &JsonValue) -> &'static str {
    match value {
        JsonValue::Null => "null",
        JsonValue::Bool(_) => "bool",
        JsonValue::Number(_) => "number",
        JsonValue::String(_) => "string",
        JsonValue::Array(_) => "array",
        JsonValue::Object(_) => "object",
    }
}

fn sorted(values: &[JsonValue]) -> Vec<String> {
    let mut written = values.iter().map(JsonValue::to_string).collect::<Vec<_>>();
    written.sort_unstable();
    written
}

/// The values of a path as their kinds alone: `absent`, `string`, `number×3`.
fn shape(values: &[JsonValue]) -> String {
    if values.is_empty() {
        return "absent".to_owned();
    }
    let mut counts = BTreeMap::<&str, usize>::new();
    for value in values {
        *counts.entry(kind(value)).or_default() += 1;
    }
    counts
        .into_iter()
        .map(|(kind, count)| {
            if count == 1 {
                kind.to_owned()
            } else {
                format!("{kind}×{count}")
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A renamed key and a list of another kind are format changes the two vocabularies show in
    /// any document; a value that moved within one kind is data, counted per path, its sample
    /// written as kinds alone.
    #[test]
    fn a_format_change_is_a_path_the_two_sets_hold_in_other_kinds() {
        let mut fields = Fields::default();
        let pairs = [
            (
                json!({"pnu": "a", "ledger": {"name": "x", "count": 1}, "items": [{"no": "1"}]}),
                json!({"pnu": "a", "ledger": {"title": "x", "count": 1}, "items": [{"no": 1}]}),
            ),
            (
                json!({"pnu": "b", "ledger": {"name": "y", "count": 1}, "items": [{"no": "2"}]}),
                json!({"pnu": "b", "ledger": {"title": "y", "count": 2}, "items": [{"no": 2}]}),
            ),
        ];
        for (served, new) in &pairs {
            assert!(fields.compare(Some(served), Some(new)));
        }
        let same = json!({"pnu": "c"});
        assert!(!fields.compare(Some(&same), Some(&same)));
        let formats = fields.formats();
        assert_eq!(
            formats.keys().copied().collect::<Vec<_>>(),
            ["items[].no", "ledger.name", "ledger.title"]
        );
        assert_eq!(fields.changed["ledger.count"].documents, 1);
        assert_eq!(fields.changed["ledger.count"].samples, ["number -> number"]);
        assert_eq!(fields.changed["ledger.name"].samples, ["string -> absent"]);
        let undeclared = fields
            .verdict("gold.example", &[("ledger.name", "renamed")])
            .expect_err("an undeclared format change passed");
        let message = format!("{undeclared:#}");
        assert!(
            message.contains("\"items[].no\"") && message.contains("\"ledger.title\""),
            "{message}"
        );
        assert!(
            message.contains("data ledger.count; 1 documents"),
            "{message}"
        );
        fields
            .verdict(
                "gold.example",
                &[
                    ("ledger.name", "renamed"),
                    ("ledger.title", "renamed"),
                    ("items[].no", "a number"),
                ],
            )
            .expect("every format change is declared");
    }

    /// A document one side lacks adds its paths to that side alone; the same values in another
    /// order differ under the order pseudo-path; counts and samples add up over dongs.
    #[test]
    fn documents_on_one_side_and_reordered_lists_are_counted_and_add_up() {
        let mut dong = Fields::default();
        let served = json!({"pnu": "p", "items": [{"no": 1}, {"no": 2}]});
        let reordered = json!({"pnu": "p", "items": [{"no": 2}, {"no": 1}]});
        assert!(dong.compare(Some(&served), None));
        assert!(dong.compare(Some(&served), Some(&reordered)));
        assert_eq!(dong.changed[ORDER].documents, 1);
        assert!(dong.formats().is_empty());
        let mut total = Fields::default();
        total += &dong;
        total += &dong;
        assert_eq!(total.changed[ORDER].documents, 2);
        assert_eq!(total.changed[ORDER].samples.len(), 1);
        assert_eq!(total.served, dong.served);
    }

    /// A list whose elements were replaced differs at every path, its pairs at none; a pair that
    /// changed counts the paths it changed in; an identity two elements share pairs nothing.
    #[test]
    fn list_elements_pair_by_identity_and_count_what_a_pair_changed() {
        let mut fields = Fields::default();
        let served = json!({"rounds": [
            {"round_no": 1, "price": 10, "result": "fail"},
            {"round_no": 2, "price": 9, "result": "open"},
            {"dup_id": "x", "v": 1}, {"dup_id": "x", "v": 2},
            {"note": "no identity"},
        ]});
        let new = json!({"rounds": [
            {"round_no": 2, "price": 9, "result": "fail"},
            {"round_no": 3, "price": 8, "result": "open"},
            {"dup_id": "x", "v": 1}, {"dup_id": "x", "v": 3},
            {"note": "no identity"},
        ]});
        assert!(fields.compare(Some(&served), Some(&new)));
        assert_eq!(
            fields.paired["rounds[]"],
            Paired {
                served: 5,
                new: 5,
                pairs: 1,
                differ: 1
            }
        );
        // The served and the new results are the same two values: compared as one collection the
        // path holds no change; paired, round 2 changed its result.
        assert_eq!(fields.changed["rounds[].result"].documents, 0);
        assert_eq!(fields.changed["rounds[].result"].paired_differ, 1);
        assert_eq!(fields.changed["rounds[].price"].paired_differ, 0);
        assert_eq!(fields.changed["rounds[].round_no"].documents, 1);
        assert!(fields.formats().is_empty());
        let report = fields.report().join("\n");
        assert!(
            report.contains("data rounds[].result; 0 documents (1 paired elements differ here)")
                && report.contains(
                    "elements rounds[]: 5 served, 5 new, 1 pairs by identity, 1 of them differ"
                ),
            "{report}"
        );
        let mut total = Fields::default();
        total += &fields;
        total += &fields;
        assert_eq!(total.paired["rounds[]"].pairs, 2);
        assert_eq!(total.changed["rounds[].result"].paired_differ, 2);
    }

    /// The command's comparison reads pairs a line each, a missing or null side as no document,
    /// and writes what the switch's comparison holds.
    #[test]
    fn the_command_compares_pairs_read_a_line_each() -> anyhow::Result<()> {
        let lines = [
            json!({"served": {"pnu": "a", "n": "1"}, "new": {"pnu": "a", "n": 1}}),
            json!({"served": {"pnu": "b", "n": "2"}, "new": {"pnu": "b", "n": 2}}),
            json!({"served": {"pnu": "c"}, "new": {"pnu": "c"}}),
            json!({"served": null, "new": {"pnu": "d"}}),
            json!({"served": {"pnu": "e"}}),
        ]
        .iter()
        .map(JsonValue::to_string)
        .collect::<Vec<_>>()
        .join("\n");
        let compared = compare_documents(format!("{lines}\n\n").as_bytes())?;
        assert_eq!(compared["pairs"], 5);
        assert_eq!(compared["differ"], 4);
        assert_eq!(
            compared["formats"],
            json!({"n": {"served": ["string"], "new": ["number"]}})
        );
        assert_eq!(compared["changed"]["n"]["documents"], 2);
        assert_eq!(
            compared["changed"]["n"]["samples"],
            json!(["string -> number"])
        );
        assert_eq!(compared["changed"]["n"]["paired_differ"], 0);
        let refused = compare_documents("[1]\n".as_bytes()).expect_err("a list was read as a pair");
        assert!(format!("{refused:#}").contains("line 1"), "{refused:#}");
        Ok(())
    }
}
