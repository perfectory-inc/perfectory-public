//! Pure, typed assembly of the Gold building row; all identities are verified at the boundary.

use std::collections::BTreeSet;

use crate::building_link_evidence::{ApprovedBuildingLinks, BuildingLinkEvidence};
use anyhow::{ensure, Context};
use catalog_domain::{
    building_id_for_register_pk, building_unit_id_for_register_pk, parcel_id_for_pnu,
};
use foundation_contracts::building_panel::BuildingPanelBuilding;
use foundation_contracts::catalog::UnitResponse;
use foundation_shared_kernel::pnu::Pnu;
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};
use sha2::{Digest, Sha256};

pub use foundation_contracts::building_panel::{
    BUILDING_DOCUMENT_SCHEMA_EXPANDS, BUILDING_DOCUMENT_SCHEMA_VERSION,
    BUILDING_PAGE_SCHEMA_VERSION,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct BuildingServingArtifact {
    pub(super) pnu: String,
    pub(super) body: Vec<u8>,
    pub(super) checksum_sha256: String,
}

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

/// Where one page sits among its document's pages (root ADR-0325); page 1 answers the PNU's own
/// path, page `n` the path `<pnu>/<n>`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(utoipa::ToSchema))]
pub struct PageOf {
    pub index: u32,
    pub count: u32,
}

/// One page of a building document too large for one request (root ADR-0325). The pages, in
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
    pub buildings: Vec<BuildingPanelBuilding>,
    pub unlinked_units: Vec<UnitResponse>,
    /// Why the document is not served (root ADR-0325 §4): it cannot be cut into pages within the
    /// contract. The page then holds nothing else and is the only one.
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

/// What one PNU's building document is served as (root ADR-0325).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Served {
    /// The document whole: its member fits what one request may copy.
    Whole(Vec<u8>),
    /// Its pages, in order, each member within the contract's page target.
    Pages(Vec<Vec<u8>>),
    /// One page saying why the document is withheld, and the reason.
    Withheld { page: Vec<u8>, reason: String },
}

/// How `document` is served: whole while its gzip member fits `document_max_bytes`, else cut into
/// pages; a document no cut fits is withheld, so one document never stops its lane (2026-10-28:
/// one PNU's 268,404-byte member refused the whole building bake six times).
///
/// # Errors
/// Returns an error when the document does not serialize or the contract cannot be read.
pub(super) fn served(document: &BuildingByPnuDocument) -> anyhow::Result<Served> {
    let whole = document.to_bytes()?;
    let budget = &crate::by_pnu_gateway_contract::section_pack_policy()?
        .read_path
        .request_cpu_budget;
    let bound = usize::try_from(budget.document_max_bytes)?;
    // Deflate adds at most 5 bytes per 16 KiB block and an 18-byte frame: a document this short
    // fits without compressing it twice.
    if whole.len() + whole.len() / 1024 + 64 <= bound {
        return Ok(Served::Whole(whole));
    }
    let member = crate::by_pnu_pack::member_length(&whole)?;
    if member <= bound {
        return Ok(Served::Whole(whole));
    }
    let target = usize::try_from(budget.pages.page_target_bytes)?;
    let max_pages = usize::try_from(budget.pages.max_pages)?;
    match paginate(document, member, target, max_pages) {
        Ok(pages) => Ok(Served::Pages(pages)),
        Err(error) => {
            let reason = format!(
                "document_too_large: its {member}-byte member does not cut into at most \
                 {max_pages} pages of {target} bytes ({error:#})"
            );
            let page = BuildingByPnuPage {
                schema_version: BUILDING_PAGE_SCHEMA_VERSION.to_owned(),
                pnu: document.pnu.clone(),
                source: document.source.clone(),
                page: PageOf { index: 1, count: 1 },
                buildings: Vec::new(),
                unlinked_units: Vec::new(),
                withheld: Some(reason.clone()),
            };
            Ok(Served::Withheld {
                page: page.to_bytes()?,
                reason,
            })
        }
    }
}

/// One piece of a document a page boundary may fall between: a building with its fields and
/// floors, one of its units, or one unlinked unit.
#[derive(Clone, Copy)]
enum Piece {
    Building(usize),
    Unit(usize, usize),
    Unlinked(usize),
}

/// The fewest pages, from the member's share of `target` up to `max_pages`, whose every member is
/// within `target`; they join back into exactly `document`.
fn paginate(
    document: &BuildingByPnuDocument,
    member: usize,
    target: usize,
    max_pages: usize,
) -> anyhow::Result<Vec<Vec<u8>>> {
    let mut pieces = Vec::new();
    for (at, building) in document.buildings.iter().enumerate() {
        let mut fields = building.clone();
        fields.units.clear();
        pieces.push((Piece::Building(at), serde_json::to_vec(&fields)?.len()));
        for (unit, value) in building.units.iter().enumerate() {
            pieces.push((Piece::Unit(at, unit), serde_json::to_vec(value)?.len()));
        }
    }
    for (at, value) in document.unlinked_units.iter().enumerate() {
        pieces.push((Piece::Unlinked(at), serde_json::to_vec(value)?.len()));
    }
    // A piece no page can hold ends the search at once: more pages never shrink it. Only a piece
    // longer than the target can compress past it.
    for (piece, size) in &pieces {
        if *size > target {
            let alone = match *piece {
                Piece::Building(at) => {
                    let mut fields = document.buildings[at].clone();
                    fields.units.clear();
                    serde_json::to_vec(&fields)?
                }
                Piece::Unit(at, unit) => serde_json::to_vec(&document.buildings[at].units[unit])?,
                Piece::Unlinked(at) => serde_json::to_vec(&document.unlinked_units[at])?,
            };
            let member = crate::by_pnu_pack::member_length(&alone)?;
            ensure!(
                member <= target,
                "one building or unit alone has a {member}-byte member"
            );
        }
    }
    let whole = document.to_bytes()?;
    let mut count = member.div_ceil(target).max(2);
    let mut largest = member;
    while count <= max_pages {
        let pages = cut(document, &pieces, count);
        let bytes = pages
            .iter()
            .map(BuildingByPnuPage::to_bytes)
            .collect::<anyhow::Result<Vec<_>>>()?;
        largest = bytes
            .iter()
            .map(|page| crate::by_pnu_pack::member_length(page))
            .collect::<anyhow::Result<Vec<_>>>()?
            .into_iter()
            .max()
            .unwrap_or(0);
        if largest <= target && bytes.len() >= 2 {
            ensure!(
                join_pages(&pages)?.to_bytes()? == whole,
                "the pages of {} do not join back into its document",
                document.pnu
            );
            return Ok(bytes);
        }
        // The largest page's overshoot says about how many more pages it takes; at least one.
        count = (count + 1).max((count * largest).div_ceil(target));
    }
    anyhow::bail!("the largest page still has a {largest}-byte member")
}

/// `document` cut into at most `count` pages of about equal serialized size, in order; a page
/// left empty is dropped and the rest are numbered as served.
fn cut(
    document: &BuildingByPnuDocument,
    pieces: &[(Piece, usize)],
    count: usize,
) -> Vec<BuildingByPnuPage> {
    let total = pieces.iter().map(|(_, size)| size).sum::<usize>().max(1);
    let mut pages: Vec<(Vec<BuildingPanelBuilding>, Vec<UnitResponse>)> =
        vec![(Vec::new(), Vec::new()); count];
    let mut before = 0;
    for (piece, size) in pieces {
        // Each piece goes to the page its middle falls in, so pages stay in document order.
        let at = ((before + size / 2) * count / total).min(count - 1);
        before += size;
        let (buildings, unlinked) = &mut pages[at];
        match *piece {
            Piece::Building(building) => {
                let mut fields = document.buildings[building].clone();
                fields.units.clear();
                buildings.push(fields);
            }
            Piece::Unit(building, unit) => {
                let source = &document.buildings[building];
                let value = source.units[unit].clone();
                match buildings.last_mut().filter(|last| last.id == source.id) {
                    Some(last) => last.units.push(value),
                    None => {
                        let mut continued = source.clone();
                        continued.floors.clear();
                        continued.units = vec![value];
                        buildings.push(continued);
                    }
                }
            }
            Piece::Unlinked(unit) => unlinked.push(document.unlinked_units[unit].clone()),
        }
    }
    pages.retain(|(buildings, unlinked)| !buildings.is_empty() || !unlinked.is_empty());
    let served = u32::try_from(pages.len()).unwrap_or(u32::MAX);
    pages
        .into_iter()
        .zip(1..)
        .map(|((buildings, unlinked_units), index)| BuildingByPnuPage {
            schema_version: BUILDING_PAGE_SCHEMA_VERSION.to_owned(),
            pnu: document.pnu.clone(),
            source: document.source.clone(),
            page: PageOf {
                index,
                count: served,
            },
            buildings,
            unlinked_units,
            withheld: None,
        })
        .collect()
}

/// The document a set of pages holds, as every reader joins them (root ADR-0325): pages 1 to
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
        buildings,
        unlinked_units,
    })
}

#[cfg(test)]
pub(super) fn build(
    provenance: &GoldSnapshotProvenance,
    row: &JsonMap<String, JsonValue>,
) -> anyhow::Result<BuildingServingArtifact> {
    build_with_approvals(provenance, row, &ApprovedBuildingLinks::default())
}

pub(super) fn build_with_approvals(
    provenance: &GoldSnapshotProvenance,
    row: &JsonMap<String, JsonValue>,
    approvals: &ApprovedBuildingLinks,
) -> anyhow::Result<BuildingServingArtifact> {
    let document = document_with_approvals(provenance, row, approvals)?;
    let body = document.to_bytes()?;
    Ok(BuildingServingArtifact {
        pnu: document.pnu,
        checksum_sha256: format!("{:x}", Sha256::digest(&body)),
        body,
    })
}

/// The typed document of one Gold row, after every identity check the served bytes rely on.
pub(super) fn document_with_approvals(
    provenance: &GoldSnapshotProvenance,
    row: &JsonMap<String, JsonValue>,
    approvals: &ApprovedBuildingLinks,
) -> anyhow::Result<BuildingByPnuDocument> {
    let pnu = row
        .get("pnu")
        .and_then(JsonValue::as_str)
        .context("gold.building_panel row is missing pnu")?;
    let parsed_pnu = Pnu::parse(pnu.to_owned()).context("invalid Gold building PNU")?;
    let parcel_id = parcel_id_for_pnu(&parsed_pnu).as_uuid();
    let raw_buildings = section(row, "buildings_json")?;
    let raw_unlinked = section(row, "unlinked_units_json")?;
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
            building.parcel_id == parcel_id,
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
                parcel_id,
                Some(building.id),
                Some(building.register_pk.as_str()),
                approvals,
                &mut units_seen,
            )?;
        }
        buildings.push(building);
    }
    let mut unlinked_units = Vec::new();
    for raw in raw_unlinked {
        let unit: UnitResponse = serde_json::from_value(raw.clone())
            .context("unlinked_units_json does not parse as UnitResponse")?;
        validate_unit(
            &unit,
            &raw,
            parcel_id,
            None,
            None,
            approvals,
            &mut units_seen,
        )?;
        unlinked_units.push(unit);
    }
    Ok(BuildingByPnuDocument {
        schema_version: BUILDING_DOCUMENT_SCHEMA_VERSION.to_owned(),
        pnu: pnu.to_owned(),
        source: ServingSource {
            table: provenance.table.clone(),
            iceberg_snapshot_id: provenance.iceberg_snapshot_id.clone(),
        },
        buildings,
        unlinked_units,
    })
}

fn section(row: &JsonMap<String, JsonValue>, key: &str) -> anyhow::Result<Vec<JsonValue>> {
    let raw = row
        .get(key)
        .and_then(JsonValue::as_str)
        .with_context(|| format!("gold.building_panel is missing {key}"))?;
    serde_json::from_str(raw)
        .with_context(|| format!("gold.building_panel {key} must be a JSON array"))
}

fn validate_unit(
    unit: &UnitResponse,
    raw: &JsonValue,
    parcel_id: uuid::Uuid,
    building_id: Option<uuid::Uuid>,
    building_register_pk: Option<&str>,
    approvals: &ApprovedBuildingLinks,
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
    let source_pnu = raw
        .get("unit_pnu")
        .and_then(JsonValue::as_str)
        .context("Gold unit is missing its source unit_pnu")?;
    let source_pnu = Pnu::parse(source_pnu.to_owned()).context("invalid source unit PNU")?;
    let source_parcel_id = parcel_id_for_pnu(&source_pnu).as_uuid();
    ensure!(
        unit.parcel_id == source_parcel_id && unit.building_id == building_id,
        "unit identity disagrees with its source parcel or parent"
    );
    ensure!(
        building_id.is_some() || source_parcel_id == parcel_id,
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
    approvals.validate(&evidence, pk, raw_parent.as_str())?;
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
