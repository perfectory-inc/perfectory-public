//! Pure, typed assembly of the Gold building row; all identities are verified at the boundary.

use std::collections::BTreeSet;
use std::ops::Range;

use crate::building_link_evidence::BuildingLinkEvidence;
use crate::document_pages::{self, PageOf, Paged, Served};
use anyhow::{ensure, Context};
use catalog_domain::{building_id_for_register_pk, building_unit_id_for_register_pk};
use foundation_contracts::building_panel::{BuildingPanelBuilding, BuildingPanelSite};
use foundation_contracts::catalog::UnitResponse;
use foundation_shared_kernel::{ids::PlaceId, pnu::Pnu};
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};

pub use foundation_contracts::building_panel::{
    BUILDING_DOCUMENT_SCHEMA_EXPANDS, BUILDING_DOCUMENT_SCHEMA_VERSION,
    BUILDING_PAGE_SCHEMA_EXPANDS, BUILDING_PAGE_SCHEMA_VERSION,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(super) struct GoldSnapshotProvenance {
    pub(super) table: String,
    pub(super) iceberg_snapshot_id: String,
    pub(super) metadata_location: String,
    pub(super) manifest_list_location: String,
}

/// The `source` block: the Gold snapshot a document was baked from.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(utoipa::ToSchema))]
pub struct ServingSource {
    pub table: String,
    pub iceberg_snapshot_id: String,
}

/// One PNU's served building document, typed. Its field order is the served JSON's key order.
/// Its fields are recorded per schema version (`contracts/by-pnu-documents`): a field gained, lost
/// or renamed here or in `foundation-contracts` is a new `BUILDING_DOCUMENT_SCHEMA_VERSION`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(utoipa::ToSchema))]
pub struct BuildingByPnuDocument {
    pub schema_version: String,
    pub pnu: String,
    pub source: ServingSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<BuildingPanelSite>,
    pub buildings: Vec<BuildingPanelBuilding>,
    pub unlinked_units: Vec<UnitResponse>,
}

impl BuildingByPnuDocument {
    /// The served bytes: pretty JSON, newline-terminated, exactly what the object lane wrote.
    pub fn to_bytes(&self) -> anyhow::Result<Vec<u8>> {
        let mut body = serde_json::to_vec_pretty(self)
            .context("failed to serialize building serving document")?;
        body.push(b'\n');
        Ok(body)
    }
}

/// One page of a building document too large for one request. The pages, in
/// order, hold the document's buildings and unlinked units; a building cut across pages appears on
/// each with its fields, its floors on its first page only, and the next page's units continue
/// its own. A reader joins consecutive buildings of the same id ([`join_pages`]).
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(utoipa::ToSchema))]
pub struct BuildingByPnuPage {
    pub schema_version: String,
    pub pnu: String,
    pub source: ServingSource,
    pub page: PageOf,
    /// The whole document's, on every page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<BuildingPanelSite>,
    pub buildings: Vec<BuildingPanelBuilding>,
    pub unlinked_units: Vec<UnitResponse>,
    /// Why the document is not served: it cannot be cut into pages within the
    /// contract. The page then holds no building and no unit and is the only one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withheld: Option<String>,
}

impl BuildingByPnuPage {
    /// The served bytes, written the way the whole document's are.
    pub fn to_bytes(&self) -> anyhow::Result<Vec<u8>> {
        let mut body =
            serde_json::to_vec_pretty(self).context("failed to serialize a building page")?;
        body.push(b'\n');
        Ok(body)
    }
}

/// How `document` is served: whole, as pages, or withheld ([`document_pages::served`]).
///
/// # Errors
/// Returns an error when the document does not serialize or the contract cannot be read.
pub(super) fn served(document: &BuildingByPnuDocument) -> anyhow::Result<Served> {
    document_pages::served(&Pager::of(document), document.to_bytes()?, None)
}

/// One piece of a document a page boundary may fall between: a building with its fields and
/// floors, one of its units, or one unlinked unit.
#[derive(Clone, Copy)]
enum Piece {
    Building(usize),
    Unit(usize, usize),
    Unlinked(usize),
}

/// A building document and its pieces, in document order.
struct Pager<'a> {
    document: &'a BuildingByPnuDocument,
    pieces: Vec<Piece>,
}

impl<'a> Pager<'a> {
    fn of(document: &'a BuildingByPnuDocument) -> Self {
        let mut pieces = Vec::new();
        for (at, building) in document.buildings.iter().enumerate() {
            pieces.push(Piece::Building(at));
            pieces.extend((0..building.units.len()).map(|unit| Piece::Unit(at, unit)));
        }
        pieces.extend((0..document.unlinked_units.len()).map(Piece::Unlinked));
        Self { document, pieces }
    }

    /// Building `at` with its fields and floors, its units left out.
    fn fields(&self, at: usize) -> BuildingPanelBuilding {
        let mut fields = self.document.buildings[at].clone();
        fields.units.clear();
        fields
    }

    fn empty_page(&self, page: PageOf) -> BuildingByPnuPage {
        BuildingByPnuPage {
            schema_version: BUILDING_PAGE_SCHEMA_VERSION.to_owned(),
            pnu: self.document.pnu.clone(),
            source: self.document.source.clone(),
            page,
            site: self.document.site.clone(),
            buildings: Vec::new(),
            unlinked_units: Vec::new(),
            withheld: None,
        }
    }
}

impl Paged for Pager<'_> {
    fn pieces(&self) -> anyhow::Result<Vec<Vec<u8>>> {
        self.pieces
            .iter()
            .map(|piece| {
                Ok(match *piece {
                    Piece::Building(at) => serde_json::to_vec(&self.fields(at))?,
                    Piece::Unit(at, unit) => {
                        serde_json::to_vec(&self.document.buildings[at].units[unit])?
                    }
                    Piece::Unlinked(at) => serde_json::to_vec(&self.document.unlinked_units[at])?,
                })
            })
            .collect()
    }

    fn page(&self, of: PageOf, pieces: Range<usize>) -> anyhow::Result<Vec<u8>> {
        let mut page = self.empty_page(of);
        for piece in &self.pieces[pieces] {
            match *piece {
                Piece::Building(at) => page.buildings.push(self.fields(at)),
                Piece::Unit(at, unit) => {
                    let source = &self.document.buildings[at];
                    let value = source.units[unit].clone();
                    match page
                        .buildings
                        .last_mut()
                        .filter(|last| last.id == source.id)
                    {
                        Some(last) => last.units.push(value),
                        None => {
                            let mut continued = self.fields(at);
                            continued.floors.clear();
                            continued.units.push(value);
                            page.buildings.push(continued);
                        }
                    }
                }
                Piece::Unlinked(at) => page
                    .unlinked_units
                    .push(self.document.unlinked_units[at].clone()),
            }
        }
        page.to_bytes()
    }

    fn joins(&self, pages: &[Vec<u8>]) -> anyhow::Result<bool> {
        let pages = pages
            .iter()
            .map(|page| Ok(serde_json::from_slice(page)?))
            .collect::<anyhow::Result<Vec<BuildingByPnuPage>>>()?;
        Ok(join_pages(&pages)?.to_bytes()? == self.document.to_bytes()?)
    }

    fn withheld(&self, reason: &str) -> anyhow::Result<Vec<u8>> {
        let mut page = self.empty_page(PageOf { index: 1, count: 1 });
        page.withheld = Some(reason.to_owned());
        page.to_bytes()
    }
}

/// The document a set of pages holds, as every reader joins them: pages 1 to
/// `count` of one PNU and one Gold snapshot, in order; consecutive buildings of one id are one
/// building, its floors and units continued.
///
/// # Errors
/// Refuses pages out of order, of another PNU, snapshot or count, and a withheld page.
pub fn join_pages(pages: &[BuildingByPnuPage]) -> anyhow::Result<BuildingByPnuDocument> {
    let first = pages.first().context("a document has at least one page")?;
    let count = u32::try_from(pages.len())?;
    let mut buildings: Vec<BuildingPanelBuilding> = Vec::new();
    let mut unlinked_units = Vec::new();
    for (page, index) in pages.iter().zip(1..) {
        ensure!(
            page.schema_version == BUILDING_PAGE_SCHEMA_VERSION
                && page.pnu == first.pnu
                && page.source == first.source
                && page.site == first.site
                && page.page == PageOf { index, count }
                && page.withheld.is_none(),
            "page {index} of {} is not page {index} of {count} of the same document",
            first.pnu
        );
        for building in &page.buildings {
            match buildings.last_mut().filter(|last| last.id == building.id) {
                Some(last) => {
                    last.floors.extend(building.floors.iter().cloned());
                    last.units.extend(building.units.iter().cloned());
                }
                None => buildings.push(building.clone()),
            }
        }
        unlinked_units.extend(page.unlinked_units.iter().cloned());
    }
    Ok(BuildingByPnuDocument {
        schema_version: BUILDING_DOCUMENT_SCHEMA_VERSION.to_owned(),
        pnu: first.pnu.clone(),
        source: first.source.clone(),
        site: first.site.clone(),
        buildings,
        unlinked_units,
    })
}

/// The typed document of one Gold row, after every identity check the served bytes rely on.
pub(super) fn document(
    provenance: &GoldSnapshotProvenance,
    row: &JsonMap<String, JsonValue>,
) -> anyhow::Result<BuildingByPnuDocument> {
    let pnu = row
        .get("pnu")
        .and_then(JsonValue::as_str)
        .context("gold.building_profile row is missing pnu")?;
    Pnu::parse(pnu.to_owned()).context("invalid Gold building PNU")?;
    let place = row
        .get("place_id")
        .and_then(JsonValue::as_str)
        .and_then(PlaceId::parse)
        .context("gold.building_profile row stands on no place")?
        .as_uuid();
    let raw_buildings = section(row, "buildings_json")?;
    let raw_unlinked = section(row, "unlinked_units_json")?;
    let site: Option<BuildingPanelSite> = row
        .get("site_json")
        .and_then(JsonValue::as_str)
        .map(serde_json::from_str)
        .transpose()
        .context("site_json does not parse as the public site contract")?;
    let mut buildings_seen = BTreeSet::new();
    let mut units_seen = BTreeSet::new();
    let mut buildings = Vec::new();
    for raw in raw_buildings {
        let building: BuildingPanelBuilding = serde_json::from_value(raw.clone())
            .context("buildings_json does not parse as the public building contract")?;
        ensure!(
            !building.register_pk.trim().is_empty(),
            "building register_pk is absent"
        );
        ensure!(
            building.id == building_id_for_register_pk(&building.register_pk),
            "building id disagrees with catalog-domain"
        );
        ensure!(
            building.parcel_id == place,
            "building belongs to a different parcel"
        );
        ensure!(
            buildings_seen.insert(building.id),
            "duplicate building in Gold row"
        );
        ensure!(
            building.stories.is_none_or(|n| n >= 0) && building.below_ground_floors >= 0,
            "negative building floor count"
        );
        ensure!(
            building
                .floor_area_m2
                .is_none_or(|n| n.is_finite() && n > 0.0),
            "building floor area must be positive or absent"
        );
        ensure!(
            building
                .rooftop_area_m2
                .is_none_or(|n| n.is_finite() && n >= 0.0),
            "rooftop area must be non-negative or absent"
        );
        let mut floors = BTreeSet::new();
        for floor in &building.floors {
            ensure!(
                !floor.floor_row_id.is_empty() && floors.insert(&floor.floor_row_id),
                "duplicate or absent floor identity"
            );
        }
        let raw_units = raw
            .get("units")
            .and_then(JsonValue::as_array)
            .context("building units must be an array")?;
        for (unit, raw_unit) in building.units.iter().zip(raw_units) {
            validate_unit(
                unit,
                raw_unit,
                place,
                Some(building.id),
                Some(building.register_pk.as_str()),
                &mut units_seen,
            )?;
        }
        buildings.push(building);
    }
    let mut unlinked_units = Vec::new();
    for raw in raw_unlinked {
        let unit: UnitResponse = serde_json::from_value(raw.clone())
            .context("unlinked_units_json does not parse as UnitResponse")?;
        validate_unit(&unit, &raw, place, None, None, &mut units_seen)?;
        unlinked_units.push(unit);
    }
    Ok(BuildingByPnuDocument {
        schema_version: BUILDING_DOCUMENT_SCHEMA_VERSION.to_owned(),
        pnu: pnu.to_owned(),
        source: ServingSource {
            table: provenance.table.clone(),
            iceberg_snapshot_id: provenance.iceberg_snapshot_id.clone(),
        },
        site: site.filter(|site| *site != BuildingPanelSite::default()),
        buildings,
        unlinked_units,
    })
}

fn section(row: &JsonMap<String, JsonValue>, key: &str) -> anyhow::Result<Vec<JsonValue>> {
    let raw = row
        .get(key)
        .and_then(JsonValue::as_str)
        .with_context(|| format!("gold.building_profile is missing {key}"))?;
    serde_json::from_str(raw)
        .with_context(|| format!("gold.building_profile {key} must be a JSON array"))
}

fn validate_unit(
    unit: &UnitResponse,
    raw: &JsonValue,
    place: uuid::Uuid,
    building_id: Option<uuid::Uuid>,
    building_register_pk: Option<&str>,
    seen: &mut BTreeSet<uuid::Uuid>,
) -> anyhow::Result<()> {
    let pk = raw
        .get("register_pk")
        .and_then(JsonValue::as_str)
        .filter(|pk| !pk.is_empty() && pk.trim() == *pk)
        .context("Gold unit has no register_pk")?;
    ensure!(
        unit.id == building_unit_id_for_register_pk(pk),
        "unit id disagrees with catalog-domain"
    );
    ensure!(
        unit.building_id == building_id,
        "unit identity disagrees with its parent"
    );
    // A linked unit may stand on another parcel than its building.
    ensure!(
        building_id.is_some() || unit.parcel_id == place,
        "unlinked unit belongs to a different parcel"
    );
    let raw_parent = raw
        .get("building_register_pk")
        .context("Gold unit must carry an explicit nullable building_register_pk")?;
    ensure!(
        raw_parent.is_null() || raw_parent.is_string(),
        "invalid unit parent key type"
    );
    ensure!(
        building_register_pk.is_none() || raw_parent.as_str() == building_register_pk,
        "unit source parent differs from its Gold nesting"
    );
    let evidence: BuildingLinkEvidence = serde_json::from_value(
        raw.get("building_link_evidence")
            .context("Gold unit lacks building_link_evidence")?
            .clone(),
    )?;
    // A verified source parent can be absent from the visible title projection.
    // Keep that claim for evidence validation while the public unit remains unlinked.
    evidence.validate(pk, raw_parent.as_str())?;
    ensure!(
        seen.insert(unit.id),
        "unit appears more than once in Gold row"
    );
    ensure!(
        unit.exclusive_area_m2
            .is_none_or(|a| a.is_finite() && a >= 0.0),
        "unit area is invalid"
    );
    let mut dates = BTreeSet::new();
    for price in &unit.official_price_history {
        ensure!(
            catalog_domain::unit_official_price::valid_base_date(&price.base_date)
                && price.price_won >= 0
                && dates.insert(&price.base_date),
            "unit reference-date price is invalid or duplicated"
        );
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests;
