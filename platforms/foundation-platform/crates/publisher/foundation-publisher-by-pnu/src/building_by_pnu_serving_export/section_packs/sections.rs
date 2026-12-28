//! What a lane's pack holds per document (superseding the earlier split).
//!
//! One section, `documents`: each served document whole, the exact bytes the object lane
//! served. The Worker answers a request with that one gzip member as it is (`Content-Encoding: gzip`),
//! without decompressing or parsing anything: the earlier split of the building document into
//! `buildings`, `floors`, `units` and `unit_prices` made the Worker gunzip, parse, join and
//! re-serialise four fragments per request, which cost more CPU than the Workers plan allows.
//!
//! A new panel field therefore re-bakes every pack of the lane, not one section's. The machinery
//! stays generic over the contract's section list (generations, patches and `patch_floor` per
//! section), so a layout of several sections remains expressible; this file cuts only
//! `documents`, and [`check_contract_sections`] refuses a contract naming anything else.
//!
//! The documents are rendered by the lane's object export builder ([`Renderer`]), so a pack holds
//! exactly what an object would have held.

use anyhow::{ensure, Context};
use foundation_shared_kernel::{ids::PlaceId, pnu::is_pnu};
use lakehouse_domain::LakehouseTableContract;
use serde_json::{Map as JsonMap, Value as JsonValue};

use super::super::building_document::{self, BuildingByPnuDocument, BuildingByPnuPage};
use crate::by_pnu_gateway_contract::{ByPnuLane, PackLane, PLACES_SECTION};
use crate::document_pages::Served;
use crate::pack_lane_document;
use crate::parcel_by_pnu_serving_export::parcel_document;
use crate::r2_layout::by_pnu_packs;

pub const DOCUMENTS: &str = "documents";
/// Every document section this file can cut.
pub const KNOWN_SECTIONS: [&str; 1] = [DOCUMENTS];
/// The place a Gold row's document is of, decided by the one resolver.
const PLACE_ID: &str = "place_id";
/// The dong the place was born under, decided with it.
const PLACE_UNIT: &str = "place_unit";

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
    // The alias door is the parcel lane's, baked from the numbers its Gold pins.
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

/// One served document: its bytes, exactly as the object lane served them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PackDocument {
    /// What it is packed under: its place's key ([`by_pnu_packs::place_key`]), or in the `places`
    /// index a number.
    pub key: String,
    /// What the gateway is asked for it by, after the lane's path prefix: the row's PNU, then `/`
    /// and the lane's key suffix where it has one.
    pub path: String,
    /// What the path answers: the document whole, or page 1 of it.
    pub bytes: Vec<u8>,
    /// Pages 2.. of a document served as pages; empty for one served whole.
    pub more_pages: Vec<Vec<u8>>,
    /// Why the document is withheld; `bytes` is then the page that says so.
    pub withheld: Option<String>,
}

impl PackDocument {
    /// A document served whole.
    pub fn whole(key: String, path: String, bytes: Vec<u8>) -> Self {
        Self {
            key,
            path,
            bytes,
            more_pages: Vec::new(),
            withheld: None,
        }
    }

    /// A document as `served` says: whole, its pages, or the page saying why it is withheld.
    fn served(key: String, path: String, served: Served) -> anyhow::Result<Self> {
        Ok(match served {
            Served::Whole(bytes) => Self::whole(key, path, bytes),
            Served::Pages(pages) => {
                let mut pages = pages.into_iter();
                let first = pages.next().context("a paged document has a first page")?;
                Self {
                    more_pages: pages.collect(),
                    ..Self::whole(key, path, first)
                }
            }
            Served::Withheld { page, reason } => Self {
                withheld: Some(reason),
                ..Self::whole(key, path, page)
            },
        })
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

/// The number a Gold row is asked by, and the place its document is packed under.
struct Placed<'row> {
    pnu: &'row str,
    unit: &'row str,
    place_id: &'row str,
}

impl<'row> Placed<'row> {
    /// The place the resolver decided when the Gold was built; the bake only reads it.
    ///
    /// # Errors
    /// Refuses a row without a PNU, and one the resolver has not placed.
    fn of(row: &'row JsonMap<String, JsonValue>) -> anyhow::Result<Self> {
        let text = |column: &str| row.get(column).and_then(JsonValue::as_str);
        let pnu = text("pnu")
            .filter(|pnu| is_pnu(pnu))
            .context("a Gold row has no PNU")?;
        let place_id = text(PLACE_ID)
            .filter(|place| PlaceId::parse(place).is_some())
            .with_context(|| format!("{pnu} has no place id: the resolver placed no row of it"))?;
        // A dong of the contract's length, never a part.
        let unit = text(PLACE_UNIT)
            .filter(|unit| !unit.contains('-'))
            .with_context(|| {
                format!("{pnu} has no place unit: the resolver placed no row of it")
            })?;
        by_pnu_packs::check_unit(unit)?;
        Ok(Self {
            pnu,
            unit,
            place_id,
        })
    }
}

/// Renders a lane's documents from its Gold rows with the lane's object export builder.
pub enum Renderer {
    /// The building document.
    Building,
    /// The parcel document.
    Parcel,
    /// A pack-only lane's document is its Gold row, rendered by rule.
    Pack(&'static PackLane),
}

impl Renderer {
    /// The renderer for `lane`.
    #[must_use]
    pub const fn of(lane: ByPnuLane) -> Self {
        match lane {
            ByPnuLane::Building => Self::Building,
            ByPnuLane::Parcel => Self::Parcel,
            ByPnuLane::Pack(lane) => Self::Pack(lane),
        }
    }

    /// The key a row's document is packed under: the dong its place was born under, the place, then
    /// the lane's key suffix. The bake selects, groups and refuses duplicates by it.
    ///
    /// # Errors
    /// Refuses a row the resolver has not placed, and one without the lane's key suffix.
    pub(crate) fn key(&self, row: &JsonMap<String, JsonValue>) -> anyhow::Result<String> {
        let placed = Placed::of(row)?;
        Ok(by_pnu_packs::place_key(
            placed.unit,
            placed.place_id,
            self.suffix(row)?,
        ))
    }

    fn suffix<'row>(&self, row: &'row JsonMap<String, JsonValue>) -> anyhow::Result<&'row str> {
        match self {
            Self::Pack(lane) => pack_lane_document::suffix(lane, row),
            Self::Building | Self::Parcel => Ok(""),
        }
    }

    /// One row's served document, held to its lane's registered schema (2026-12-15
    /// addendum): every document the bake writes passes here.
    ///
    /// # Errors
    /// Refuses a row [`Self::key`] refuses or the lane's object export would refuse, and one whose
    /// document its schema refuses.
    pub fn render(
        &self,
        provenance: &PackProvenance,
        row: &JsonMap<String, JsonValue>,
    ) -> anyhow::Result<PackDocument> {
        let key = self.key(row)?;
        let (pnu, suffix) = (Placed::of(row)?.pnu, self.suffix(row)?);
        let path = if suffix.is_empty() {
            pnu.to_owned()
        } else {
            format!("{pnu}/{suffix}")
        };
        let served = match self {
            Self::Building => {
                let provenance = building_document::GoldSnapshotProvenance {
                    table: provenance.table.clone(),
                    iceberg_snapshot_id: provenance.iceberg_snapshot_id.clone(),
                    metadata_location: provenance.metadata_location.clone(),
                    manifest_list_location: provenance.manifest_list_location.clone(),
                };
                building_document::served(&building_document::document(&provenance, row)?)?
            }
            Self::Parcel => {
                let provenance = parcel_document::GoldSnapshotProvenance {
                    table: provenance.table.clone(),
                    iceberg_snapshot_id: provenance.iceberg_snapshot_id.clone(),
                    metadata_location: provenance.metadata_location.clone(),
                    manifest_list_location: provenance.manifest_list_location.clone(),
                };
                let whole = parcel_document::build(&provenance, row)?.body;
                crate::schema_registry::hold_lane_document(
                    ByPnuLane::Parcel.name(),
                    &path,
                    &whole,
                )?;
                Served::Whole(whole)
            }
            Self::Pack(lane) => {
                let whole = pack_lane_document::render(
                    lane,
                    &provenance.table,
                    &provenance.iceberg_snapshot_id,
                    row,
                )?;
                crate::schema_registry::hold_lane_document(
                    ByPnuLane::Pack(lane).name(),
                    &path,
                    &whole,
                )?;
                pack_lane_document::served(lane, whole)?
            }
        };
        PackDocument::served(key, path, served)
    }
}

/// A number's entry of the `places` index section: keyed by itself, answering its place and the
/// dong the place was born under. A Worker that is asked for a PNU reads it first, then the
/// place's document under that dong.
///
/// # Errors
/// Refuses a row without a PNU, and one the resolver has not placed.
pub fn places_entry(row: &JsonMap<String, JsonValue>) -> anyhow::Result<PackDocument> {
    let Placed {
        pnu,
        unit,
        place_id,
    } = Placed::of(row)?;
    let bytes = serde_json::to_vec(&serde_json::json!({PLACE_ID: place_id, PLACE_UNIT: unit}))?;
    Ok(PackDocument::whole(pnu.to_owned(), pnu.to_owned(), bytes))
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
            // A document past one request answers with its page 1, beside whole
            // documents of the schema the state records.
            let schema_of = serde_json::from_slice::<JsonValue>(bytes)
                .ok()
                .and_then(|value| value.get("schema_version").cloned());
            let schema_of = schema_of.as_ref().and_then(JsonValue::as_str);
            if schema_of.is_some_and(|named| {
                named == building_document::BUILDING_PAGE_SCHEMA_VERSION
                    || building_document::BUILDING_PAGE_SCHEMA_EXPANDS.contains(&named)
            }) {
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
/// baked under and of every version a patch over it expanded that to.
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
pub(super) mod tests;
