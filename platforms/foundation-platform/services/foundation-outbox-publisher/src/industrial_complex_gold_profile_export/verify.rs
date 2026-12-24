//! The launch check of the served industrial-complex documents (`served_matches_gold`): every
//! current Gold complex of one 시도 is in the served index with its row's content and list fields,
//! no served complex of it is gone from Gold, and the live hostname answers a sample of its profiles
//! with the stored bytes. Reads only.

use std::collections::{BTreeMap, HashMap};

use anyhow::Context;
use foundation_publisher_core::pipes::ServedVsGold;
use serde_json::{Map as JsonMap, Value as JsonValue};

use super::complex_index::{self, IndexDocument, IndexEntry};
use super::document_facts::{self, DocumentFacts};
use super::{facts_of, required_row_string, ProfileOutput};

/// Profiles of the 시도 the live hostname is asked for.
const LIVE_SAMPLE: usize = 20;
// acceptance-gates: not a bound, how many differing complexes the report names.
const NAMED_DIFFERING: usize = 20;

/// The 시도's Gold rows held to the served index.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Compared {
    pub(super) compared: u64,
    pub(super) equal: u64,
    /// Complexes served for the 시도 that Gold no longer holds.
    pub(super) gone: u64,
    pub(super) differing: Vec<String>,
}

/// The 시도 `sido`'s current Gold rows (`rows`, read at `gold_snapshot`) held to what `output`
/// serves and to `base_url`'s answers.
pub(super) async fn served_against_gold(
    output: &ProfileOutput,
    rows: &[JsonMap<String, JsonValue>],
    gold_snapshot: &str,
    facts: &HashMap<String, DocumentFacts>,
    sido: &str,
    base_url: &str,
) -> anyhow::Result<ServedVsGold> {
    let index: IndexDocument = serde_json::from_slice(
        &output
            .read_index()
            .await?
            .context("no industrial-complex index is served yet")?,
    )
    .context("the served industrial-complex index is not an index document")?;
    let mut found = compare(&index, rows, facts, sido)?;
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let live: Vec<&IndexEntry> = of_sido(&index, sido)
        .values()
        .take(LIVE_SAMPLE)
        .copied()
        .collect();
    let documents =
        foundation_publisher_core::profile_gateway_contract::complex_documents_policy()?;
    let (mut answered, mut drifted, mut failed) = (0_u64, 0_u64, 0_u64);
    for entry in &live {
        let stored = output.read_bytes(&entry.profile_object_key).await?;
        let url = format!(
            "{}{}",
            base_url.trim_end_matches('/'),
            documents.public_path(&entry.profile_object_key)?
        );
        match http.get(&url).send().await {
            Ok(answer) if answer.status().is_success() => {
                answered += 1;
                if answer.bytes().await?.as_ref() != stored.as_slice() {
                    drifted += 1;
                    found.differing.push(format!("{} (live)", entry.complex_id));
                }
            }
            _ => failed += 1,
        }
    }
    found.differing.truncate(NAMED_DIFFERING);
    let asked = u64::try_from(live.len())?;
    Ok(ServedVsGold {
        prefix: sido.to_owned(),
        gold_snapshot: gold_snapshot.to_owned(),
        held: found.compared > 0
            && found.equal == found.compared
            && found.gone == 0
            && answered == asked
            && drifted == 0,
        compared: found.compared,
        equal: found.equal,
        live_asked: asked,
        live_answered: answered,
        live_drifted: drifted,
        live_failed: failed,
        differing: found.differing,
    })
}

/// Whether a complex of 시도 `sido_code` and 시군구 `sigungu_code` is in `area`, a 시도's two digits or
/// a 시군구's five.
fn in_area(area: &str, sido_code: Option<&str>, sigungu_code: Option<&str>) -> bool {
    (if area.len() == 2 {
        sido_code
    } else {
        sigungu_code
    }) == Some(area)
}

fn of_sido<'a>(index: &'a IndexDocument, sido: &str) -> BTreeMap<&'a str, &'a IndexEntry> {
    index
        .complexes
        .iter()
        .filter(|entry| {
            in_area(
                sido,
                entry.sido_code.as_deref(),
                entry.sigungu_code.as_deref(),
            )
        })
        .map(|entry| (entry.complex_id.as_str(), entry))
        .collect()
}

/// Each current Gold row of `sido` against its served index entry: the same content hash and list
/// fields the export would write for it now.
pub(super) fn compare(
    index: &IndexDocument,
    rows: &[JsonMap<String, JsonValue>],
    facts: &HashMap<String, DocumentFacts>,
    sido: &str,
) -> anyhow::Result<Compared> {
    let mut served = of_sido(index, sido);
    let mut found = Compared::default();
    for row in rows.iter().filter(|row| {
        let text = |name: &str| row.get(name).and_then(JsonValue::as_str);
        in_area(sido, text("sido_code"), text("sigungu_code"))
    }) {
        found.compared += 1;
        let complex_id = required_row_string(row, "complex_id")?;
        let content = complex_index::content_sha256(&document_facts::content_row(
            row,
            facts_of(facts, row).as_ref(),
        ))?;
        let same = match served.remove(complex_id.as_str()) {
            Some(entry) => {
                // Its parts are other rows' own.
                let mut now = complex_index::entry(row, entry.profile_object_key.clone(), content)?;
                now.part_complex_ids.clone_from(&entry.part_complex_ids);
                now == *entry
            }
            None => false,
        };
        if same {
            found.equal += 1;
        } else {
            found.differing.push(complex_id);
        }
    }
    found.gone = u64::try_from(served.len())?;
    found.differing.extend(
        served
            .into_keys()
            .map(|id| format!("{id} (served, not in Gold)")),
    );
    Ok(found)
}
