//! `inspect-<lane>-by-pnu-section-packs`: what the packs say about one key.
//!
//! A document's key (`by_pnu_packs::place_key`), as the bake's summary names it and the parcel
//! lane's `places` entry gives its parts; or, for the lane that holds that index, a PNU.
//! Prints, as one JSON document on stdout: for every section, which pack answered (base or patch),
//! the entry's state and the section's fragment; then the gateway's answer for the key and, when
//! it is a document, the joined document. Reads the live manifest's `section_packs`, or with
//! `PACK_GENERATION` an unpublished generation. Read-only.

use anyhow::Context;
use serde_json::{json, Value as JsonValue};

use super::read::{self, Found, PackView, Resolved};
use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::by_pnu_serving_manifest::ServedManifest;
use crate::by_pnu_serving_store::{local_root, ByPnuServingStore};
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;
use crate::r2_layout::{by_pnu, by_pnu_packs};
use foundation_shared_kernel::{pnu::is_pnu, settings};

/// Runs the inspection.
///
/// # Errors
/// Returns an error when the key is malformed or a pack cannot be read.
pub async fn run(lane: ByPnuLane) -> anyhow::Result<()> {
    let env =
        |name: &str| -> anyhow::Result<Option<String>> { Ok(settings::one(&lane.env(name))?) };
    let key =
        env("INSPECT_KEY")?.with_context(|| format!("{} is required", lane.env("INSPECT_KEY")))?;
    let output = ProfileStoreConfig::parse(
        env("OUTPUT_STORAGE_DRIVER")?
            .unwrap_or_else(|| "local".to_owned())
            .as_str(),
        local_root(env("OUTPUT_ROOT")?),
    )?;
    let generation = env("PACK_GENERATION")?
        .map(|raw| raw.parse::<u64>())
        .transpose()
        .context("the pack generation must be a number")?;
    let store = ByPnuServingStore::open(lane, &output)?;
    let report = inspect(&store, &key, generation).await?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

/// The report of one key.
///
/// # Errors
/// Returns an error when the key is malformed or a pack cannot be read.
pub async fn inspect(
    store: &ByPnuServingStore,
    key: &str,
    generation: Option<u64>,
) -> anyhow::Result<JsonValue> {
    let lane = store.lane();
    if lane.section_packs()?.index_sections.is_empty() || !is_pnu(key) {
        by_pnu::check_key(lane, key)?;
    }
    let (view, from, schemas) = match generation {
        // An unpublished generation is this release's bake: its schema.
        Some(generation) => (
            PackView::unpublished(store, lane, generation).await?,
            format!("generation {generation}"),
            unpublished_schemas(lane),
        ),
        None => {
            let (bytes, _) = store.read_manifest().await?;
            let served = ServedManifest::parse(lane, &bytes)?;
            let state = served
                .section_packs
                .context("the live manifest names no section packs; name PACK_GENERATION")?;
            (
                PackView::served(store, lane, &state).await?,
                "manifest".to_owned(),
                servable_schemas(lane, &state),
            )
        }
    };
    inspect_view(store, key, &view, from, &schemas).await
}

/// The document schema an unpublished generation answers with: this release's bake's.
pub(super) fn unpublished_schemas(lane: ByPnuLane) -> Vec<String> {
    vec![crate::by_pnu_serving_manifest_publish::document_schema_version(lane).to_owned()]
}

/// The document schemas `state` may answer with: what it records and what the contract lets the
/// lane serve (`SectionPacksState::servable_document_schema_versions`).
fn servable_schemas(
    lane: ByPnuLane,
    state: &crate::by_pnu_section_pack_manifest::SectionPacksState,
) -> Vec<String> {
    state
        .servable_document_schema_versions(lane)
        .into_iter()
        .collect()
}

async fn inspect_view(
    store: &ByPnuServingStore,
    key: &str,
    view: &PackView,
    from: String,
    schemas: &[String],
) -> anyhow::Result<JsonValue> {
    let schemas = schemas.iter().map(String::as_str).collect::<Vec<_>>();
    let lane = store.lane();
    let dong = by_pnu_packs::unit_of(key)?.to_owned();
    // The one base pack per section that can hold the key, asked for by name: listing a parted
    // generation would read hundreds of thousands of names for one key.
    let mut bases = Vec::new();
    for section in &view.sections {
        let unit = section.parts.unit_of(key)?;
        let pack = by_pnu_packs::pack_key(lane, &section.name, section.generation, None, &unit)?;
        if store.exists(&pack).await? {
            bases.push((section.name.clone(), unit));
        }
    }
    let packs = read::load_unit(store, view, &dong, &|section, unit| {
        bases
            .iter()
            .any(|(name, known)| name == section && known == unit)
    })
    .await?;
    let mut sections = Vec::new();
    for (section, of_unit) in view.sections.iter().zip(&packs.sections) {
        let (state, origin, fragment) = match read::find(of_unit, key)? {
            Found::Document { patch, bytes } => (
                "document",
                origin(section.generation, patch),
                serde_json::from_slice::<JsonValue>(&bytes)?,
            ),
            Found::Tombstone { patch } => (
                "tombstone",
                origin(section.generation, Some(patch)),
                JsonValue::Null,
            ),
            Found::Absent => ("absent", JsonValue::Null, JsonValue::Null),
        };
        sections.push(json!({
            "section": section.name,
            "state": state,
            "pack": origin,
            "fragment": fragment,
        }));
    }
    let (answer, document) = match read::resolve(&packs, key) {
        Ok(Resolved::Document(fragments)) => (
            "document".to_owned(),
            serde_json::from_slice::<JsonValue>(&read::joined_bytes(lane, &schemas, &fragments)?)?,
        ),
        Ok(Resolved::Tombstone) => ("tombstone".to_owned(), JsonValue::Null),
        Ok(Resolved::Absent) => ("absent".to_owned(), JsonValue::Null),
        Err(error) => (format!("inconsistent: {error:#}"), JsonValue::Null),
    };
    Ok(json!({
        "key": key,
        "dong": dong,
        "units": bases.iter().map(|(section, unit)| json!({"section": section, "unit": unit})).collect::<Vec<_>>(),
        "view": from,
        "sections": sections,
        "answer": answer,
        "document": document,
    }))
}

fn origin(generation: u64, patch: Option<u64>) -> JsonValue {
    match patch {
        Some(patch) => json!(format!("g{generation}/p{patch}")),
        None => json!(format!("g{generation}")),
    }
}
