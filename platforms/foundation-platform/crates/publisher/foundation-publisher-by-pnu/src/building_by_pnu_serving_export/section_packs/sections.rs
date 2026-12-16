//! What a lane's pack holds per PNU (root ADR-0151, superseding the split of ADR-0147 §1, §3).
//!
//! One section, `documents`: each PNU's served document whole, the exact bytes the object lane
//! served. The Worker answers a PNU with that one gzip member as it is (`Content-Encoding: gzip`),
//! without decompressing or parsing anything: the earlier split of the building document into
//! `buildings`, `floors`, `units` and `unit_prices` made the Worker gunzip, parse, join and
//! re-serialise four fragments per request, which cost more CPU than the Workers plan allows
//! (ADR-0151 Context).
//!
//! A new panel field therefore re-bakes every pack of the lane, not one section's. The machinery
//! stays generic over the contract's section list (generations, patches and `patch_floor` per
//! section), so a layout of several sections remains expressible; this file cuts only
//! `documents`, and [`check_contract_sections`] refuses a contract naming anything else.
//!
//! The documents are rendered by the lane's object export builder ([`Renderer`]), so a pack holds
//! exactly what an object would have held.

use anyhow::{ensure, Context};
use lakehouse_domain::LakehouseTableContract;
use serde_json::{Map as JsonMap, Value as JsonValue};

use super::super::building_document::{self, BuildingByPnuDocument, BuildingByPnuPage, Served};
use crate::building_link_evidence::ApprovedBuildingLinks;
use crate::by_pnu_gateway_contract::{ByPnuLane, PackLane, PLACES_SECTION};
use crate::pack_lane_document;
use crate::parcel_by_pnu_serving_export::parcel_document;
use crate::r2_layout::by_pnu_packs;

pub const DOCUMENTS: &str = "documents";
/// Every document section this file can cut.
pub const KNOWN_SECTIONS: [&str; 1] = [DOCUMENTS];
/// The place a Gold row's document is of, decided by the one resolver (root ADR-0646 §6.3).
const PLACE_ID: &str = "place_id";
/// The place's birth unit, decided with it (`place_id_join::fill_place_units`).
const PLACE_UNIT: &str = "place_unit";
/// The day the row's PNU stopped being its place's newest code; null while it is.
const PLACE_CODE_UNTIL: &str = "place_code_until";

/// Refuses a contract whose section list for `lane` is not exactly what this file cuts, with
/// `documents` as the anchor: a section nobody bakes would 503 every request, and a section the
/// contract forgot would vanish from every document.
///
/// # Errors
/// Returns the mismatch, or that the lane names no section packs.
pub fn check_contract_sections(lane: ByPnuLane) -> anyhow::Result<()> {
    let packs = lane.section_packs()?;
    ensure!(
        packs
            .document_sections()
            .map(String::as_str)
            .eq(KNOWN_SECTIONS),
        "the contract's {} sections {:?} are not the sections the bake cuts {KNOWN_SECTIONS:?}",
        lane.unit(),
        packs.sections
    );
    // The alias door is the parcel lane's, baked from its rows (root ADR-0646 §6.2).
    ensure!(
        packs.index_sections.is_empty()
            || (matches!(lane, ByPnuLane::Parcel) && packs.index_sections == [PLACES_SECTION]),
        "only the parcel lane holds an index section, {PLACES_SECTION}; the contract's {} names {:?}",
        lane.unit(),
        packs.index_sections
    );
    ensure!(
        packs.anchor_section == DOCUMENTS,
        "the {} anchor section must be {DOCUMENTS}, the contract says {}",
        lane.unit(),
        packs.anchor_section
    );
    Ok(())
}

/// The lane's Gold table, as the scan reads it ([`ByPnuLane::gold`]).
pub fn gold_table(lane: ByPnuLane) -> &'static LakehouseTableContract {
    lane.gold()
}

/// One PNU's served document: its bytes, exactly as the object lane served them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PackDocument {
    pub pnu: String,
    /// What the key's own path answers: the document whole, or page 1 of it (root ADR-0325).
    pub bytes: Vec<u8>,
    /// Pages 2.. of a document served as pages; empty for one served whole.
    pub more_pages: Vec<Vec<u8>>,
    /// Why the document is withheld (root ADR-0325 §4); `bytes` is then the page that says so.
    pub withheld: Option<String>,
    /// The day the row's PNU stopped being its place's newest code (`place_code_until`, root ADR-0646 §6.3).
    ///
    /// `None` while it is the newest.
    pub superseded: Option<String>,
}

impl PackDocument {
    /// A document served whole.
    pub fn whole(pnu: String, bytes: Vec<u8>) -> Self {
        Self {
            pnu,
            bytes,
            more_pages: Vec::new(),
            withheld: None,
            superseded: None,
        }
    }
}

/// The Gold snapshot a run renders its documents from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PackProvenance {
    pub table: String,
    pub iceberg_snapshot_id: String,
    pub metadata_location: String,
    pub manifest_list_location: String,
}

/// Renders a lane's documents with the lane's object export builder, and whatever that builder
/// reads beside the Gold row.
pub enum Renderer {
    /// The building document reads the approved building links from the runtime database.
    Building(ApprovedBuildingLinks),
    /// The parcel document is the Gold row alone.
    Parcel,
    /// A pack-only lane's document is its Gold row, rendered by rule (root ADR-0190).
    Pack(&'static PackLane),
}

impl Renderer {
    /// The renderer for `lane`, with what it reads loaded.
    ///
    /// # Errors
    /// Returns an error when the lane's inputs cannot be read, or the lane bakes no packs.
    pub async fn load(lane: ByPnuLane) -> anyhow::Result<Self> {
        match lane {
            ByPnuLane::Building => Ok(Self::Building(
                ApprovedBuildingLinks::load_current_or_none().await?,
            )),
            ByPnuLane::Parcel => Ok(Self::Parcel),
            ByPnuLane::Pack(lane) => Ok(Self::Pack(lane)),
        }
    }

    /// The key a row answers for: its PNU, or for a lane keyed narrower than a PNU its PNU and
    /// key suffix (root ADR-0204). The bake selects and refuses duplicates by it.
    ///
    /// # Errors
    /// Refuses a row without a PNU, or without the lane's key suffix.
    pub(crate) fn key(&self, row: &JsonMap<String, JsonValue>) -> anyhow::Result<String> {
        match self {
            Self::Pack(lane) => pack_lane_document::key(lane, row),
            Self::Building(_) | Self::Parcel => row
                .get("pnu")
                .and_then(JsonValue::as_str)
                .map(str::to_owned)
                .context("a Gold row is missing pnu"),
        }
    }

    /// Where a row's document is packed (root ADR-0646 §6.3, PR 6).
    ///
    /// Its place's birth unit and its place key ([`by_pnu_packs::place_key`]). The resolver decided
    /// both at the Gold build; the bake only reads them, and refuses a row the resolver has not
    /// placed.
    ///
    /// # Errors
    /// Refuses a row without a place id of a UUID's length or a birth unit of the contract's
    /// grammar, and what [`Self::key`] refuses.
    pub(crate) fn address(
        &self,
        row: &JsonMap<String, JsonValue>,
    ) -> anyhow::Result<(String, String)> {
        let key = self.key(row)?;
        let place = row
            .get(PLACE_ID)
            .and_then(JsonValue::as_str)
            .filter(|place| place.len() == by_pnu_packs::PLACE_ID_CHARS)
            .with_context(|| {
                format!("{key} has no place id: the resolver placed no row of it (root ADR-0646)")
            })?;
        let unit = place_unit(row, &key)?;
        let packed = by_pnu_packs::place_key(&unit, place, &key);
        Ok((unit, packed))
    }

    /// A row's document as it is packed.
    ///
    /// [`Self::render`] under its place key, marked superseded when its PNU is no longer its
    /// place's newest code, with the birth unit it goes under.
    ///
    /// # Errors
    /// What [`Self::address`] and [`Self::render`] refuse, a document of another key than its
    /// row's, and an end day that is not a day.
    pub(crate) fn placed(
        &self,
        provenance: &PackProvenance,
        row: &JsonMap<String, JsonValue>,
    ) -> anyhow::Result<(String, PackDocument)> {
        let (unit, key) = self.address(row)?;
        let mut document = self.render(provenance, row)?;
        ensure!(
            by_pnu_packs::pnu_of(&key) == by_pnu_packs::pnu_of(&document.pnu)
                && key.ends_with(document.pnu.as_str()),
            "the document of {key} is rendered under {}",
            document.pnu
        );
        document.pnu = key;
        document.superseded = match row.get(PLACE_CODE_UNTIL) {
            None | Some(JsonValue::Null) => None,
            Some(JsonValue::String(day)) => Some(day.get(..10).unwrap_or(day).to_owned()),
            Some(other) => anyhow::bail!("{} names place_code_until {other}", document.pnu),
        };
        Ok((unit, document))
    }

    /// One row's served document, held to its lane's registered schema (root ADR-0336, 2026-12-15
    /// addendum): every document the bake writes passes here.
    ///
    /// # Errors
    /// Refuses a row the lane's object export would refuse, or whose document its schema refuses.
    pub fn render(
        &self,
        provenance: &PackProvenance,
        row: &JsonMap<String, JsonValue>,
    ) -> anyhow::Result<PackDocument> {
        match self {
            Self::Building(approvals) => {
                let provenance = building_document::GoldSnapshotProvenance {
                    table: provenance.table.clone(),
                    iceberg_snapshot_id: provenance.iceberg_snapshot_id.clone(),
                    metadata_location: provenance.metadata_location.clone(),
                    manifest_list_location: provenance.manifest_list_location.clone(),
                };
                let document =
                    building_document::document_with_approvals(&provenance, row, approvals)?;
                // A document past one request is served as pages, or withheld (root ADR-0325).
                Ok(match building_document::served(&document)? {
                    Served::Whole(bytes) => PackDocument::whole(document.pnu, bytes),
                    Served::Pages(pages) => {
                        let mut pages = pages.into_iter();
                        PackDocument {
                            bytes: pages.next().context("a paged document has a first page")?,
                            more_pages: pages.collect(),
                            pnu: document.pnu,
                            withheld: None,
                            superseded: None,
                        }
                    }
                    Served::Withheld { page, reason } => PackDocument {
                        pnu: document.pnu,
                        bytes: page,
                        more_pages: Vec::new(),
                        withheld: Some(reason),
                        superseded: None,
                    },
                })
            }
            Self::Parcel => {
                let provenance = parcel_document::GoldSnapshotProvenance {
                    table: provenance.table.clone(),
                    iceberg_snapshot_id: provenance.iceberg_snapshot_id.clone(),
                    metadata_location: provenance.metadata_location.clone(),
                    manifest_list_location: provenance.manifest_list_location.clone(),
                };
                let artifact = parcel_document::build(&provenance, row)?;
                crate::schema_registry::hold_lane_document(
                    ByPnuLane::Parcel.name(),
                    &artifact.pnu,
                    &artifact.body,
                )?;
                Ok(PackDocument::whole(artifact.pnu, artifact.body))
            }
            Self::Pack(lane) => {
                let (pnu, bytes) = pack_lane_document::render(
                    lane,
                    &provenance.table,
                    &provenance.iceberg_snapshot_id,
                    row,
                )?;
                crate::schema_registry::hold_lane_document(
                    ByPnuLane::Pack(lane).name(),
                    &pnu,
                    &bytes,
                )?;
                Ok(PackDocument::whole(pnu, bytes))
            }
        }
    }
}

/// A row's birth unit: a dong code of the contract's length, never a part.
fn place_unit(row: &JsonMap<String, JsonValue>, key: &str) -> anyhow::Result<String> {
    let unit = row
        .get(PLACE_UNIT)
        .and_then(JsonValue::as_str)
        .filter(|unit| !unit.contains('-'))
        .with_context(|| format!("{key} has no place unit: the resolver placed no row of it"))?;
    by_pnu_packs::check_unit(unit)?;
    Ok(unit.to_owned())
}

/// A parcel row's entry of the `places` index section (root ADR-0646 §6.2), with the dong it is packed under.
///
/// The row's PNU, keyed by itself, answering its place id and birth unit. A Worker that is asked
/// for a PNU reads it first, then the place's documents under that unit.
///
/// # Errors
/// Refuses a row without a PNU, a place id or a birth unit.
pub fn places_entry(row: &JsonMap<String, JsonValue>) -> anyhow::Result<(String, PackDocument)> {
    let pnu = row
        .get("pnu")
        .and_then(JsonValue::as_str)
        .filter(|pnu| foundation_shared_kernel::pnu::is_pnu(pnu))
        .context("a parcel row has no PNU")?;
    let place = row
        .get(PLACE_ID)
        .and_then(JsonValue::as_str)
        .filter(|place| place.len() == by_pnu_packs::PLACE_ID_CHARS)
        .with_context(|| format!("{pnu} has no place id: the resolver placed no row of it"))?;
    let unit = place_unit(row, pnu)?;
    let bytes = serde_json::to_vec(&serde_json::json!({PLACE_ID: place, PLACE_UNIT: unit}))?;
    Ok((
        by_pnu_packs::unit_of(pnu)?.to_owned(),
        PackDocument::whole(pnu.to_owned(), bytes),
    ))
}

/// The bytes one section holds for `document`.
///
/// The served bytes themselves, of a document section or of the `places` index.
///
/// # Errors
/// Refuses a section this file does not cut.
pub fn fragment(document: &PackDocument, section: &str) -> anyhow::Result<Vec<u8>> {
    ensure!(
        section == DOCUMENTS || section == PLACES_SECTION,
        "a served document has no section {section:?}"
    );
    Ok(document.bytes.clone())
}

/// Checks that the fragments of one PNU, given in [`KNOWN_SECTIONS`] order, hold a document of
/// `lane` stamped `schema`: the schema the documents were baked under, which for a served state is
/// what its manifest records (`SectionPacksState::document_schema_version`), not this release's
/// constant. A release that bumps a document's schema still reads the generation baked before it
/// until the bake's schema rule replaces that generation (2026-10-19: #780's v2 refused the v1
/// generation 4 and rolled the parcel gateway's deploy back).
///
/// # Errors
/// Refuses a missing or extra fragment, and one that is not a `schema` document of the lane.
pub fn join(lane: ByPnuLane, schema: &str, fragments: &[(&str, &[u8])]) -> anyhow::Result<()> {
    let names = fragments.iter().map(|(name, _)| *name).collect::<Vec<_>>();
    ensure!(
        names == KNOWN_SECTIONS,
        "a served document is read from exactly {KNOWN_SECTIONS:?}, got {names:?}"
    );
    let (_, bytes) = fragments[0];
    match lane {
        ByPnuLane::Building => {
            // A document past one request answers with its page 1 (root ADR-0325), beside whole
            // documents of the schema the state records.
            let schema_of = serde_json::from_slice::<JsonValue>(bytes)
                .ok()
                .and_then(|value| value.get("schema_version").cloned());
            if schema_of
                == Some(JsonValue::from(
                    building_document::BUILDING_PAGE_SCHEMA_VERSION,
                ))
            {
                serde_json::from_slice::<BuildingByPnuPage>(bytes)
                    .context("the documents fragment is not a building page")?;
                return Ok(());
            }
            let document = serde_json::from_slice::<BuildingByPnuDocument>(bytes)
                .context("the documents fragment is not a building document")?;
            ensure!(
                document.schema_version == schema,
                "the documents fragment is a {} document, not {schema}",
                document.schema_version
            );
            Ok(())
        }
        ByPnuLane::Parcel => {
            // The parcel document is Serialize-only (it borrows its row), so its member is held
            // to the shape the object lane wrote: an object of the parcel schema naming a PNU.
            let document: JsonValue =
                serde_json::from_slice(bytes).context("the documents fragment is not JSON")?;
            ensure!(
                document.get("schema_version").and_then(JsonValue::as_str) == Some(schema)
                    && document
                        .get("pnu")
                        .and_then(JsonValue::as_str)
                        .is_some_and(foundation_shared_kernel::pnu::is_pnu),
                "the documents fragment is not a {schema} document"
            );
            Ok(())
        }
        ByPnuLane::Pack(lane) => pack_lane_document::check(lane, schema, bytes),
    }
}

/// [`join`] under any of `schemas`: a served state holds documents of the version its base was
/// baked under and of every version a patch over it expanded that to (root ADR-0320).
///
/// # Errors
/// Refuses what [`join`] refuses under every one of `schemas`, naming the first refusal.
pub fn join_any(
    lane: ByPnuLane,
    schemas: &[&str],
    fragments: &[(&str, &[u8])],
) -> anyhow::Result<()> {
    let mut refused = None;
    for schema in schemas {
        match join(lane, schema, fragments) {
            Ok(()) => return Ok(()),
            Err(error) => {
                refused.get_or_insert(error);
            }
        }
    }
    Err(refused.unwrap_or_else(|| anyhow::anyhow!("no document schema to hold the fragments to")))
}

#[cfg(test)]
mod tests;
