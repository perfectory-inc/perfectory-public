use super::*;
use crate::parcel_by_pnu_serving_export::parcel_document::{
    PARCEL_DOCUMENT_SCHEMA_EXPANDS, PARCEL_DOCUMENT_SCHEMA_VERSION,
};

pub fn fixture_document() -> anyhow::Result<BuildingByPnuDocument> {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")?;
    let path = std::path::Path::new(&manifest_dir)
        .join("../../../scripts/lakehouse/tests/fixtures/building_panel_gold_row.json");
    let row = serde_json::from_slice(&std::fs::read(path)?)?;
    let provenance = super::super::super::building_document::GoldSnapshotProvenance {
        table: "gold.building_profile".to_owned(),
        iceberg_snapshot_id: "999990000000000001".to_owned(),
        metadata_location: "s3://fixture/metadata.json".to_owned(),
        manifest_list_location: "s3://fixture/manifest.avro".to_owned(),
    };
    super::super::super::building_document::document(&provenance, &row)
}

fn pack_document(document: &BuildingByPnuDocument) -> anyhow::Result<PackDocument> {
    Ok(PackDocument::whole(
        document.pnu.clone(),
        document.pnu.clone(),
        document.to_bytes()?,
    ))
}

#[test]
fn the_contract_names_exactly_the_sections_the_bake_cuts() -> anyhow::Result<()> {
    check_contract_sections(ByPnuLane::Building)?;
    check_contract_sections(ByPnuLane::Parcel)
}

/// A synthetic `gold.parcel_profile` row (repository-reserved 99999 namespace).
pub fn parcel_row() -> JsonMap<String, JsonValue> {
    let serde_json::Value::Object(row) = serde_json::json!({
        "pnu": "9999900000100000000",
        "place_id": "99999999-9999-5999-9999-000000000001",
        "place_unit": "9999900001",
        "area_m2": 512,
        "zonings_json": "[{\"zone_code\":\"UQA320\",\"zone_name\":\"synthetic zone\",\"anchor_code\":\"UQA320\",\"inclusion_code\":\"1\"}]",
        "price_json": "{\"price_per_m2\":123000,\"base_year\":2026,\"base_month\":1,\"announced_date\":\"2026-01-01\"}",
        "characteristics_json": null,
        "forest_ledger_json": null,
        "transfer_history_json": "[]",
        "land_rights_json": "[]",
        "land_right_total": 0,
    }) else {
        unreachable!("a JSON object literal")
    };
    row
}

fn parcel_provenance() -> PackProvenance {
    PackProvenance {
        table: "gold.parcel_profile".to_owned(),
        iceberg_snapshot_id: "999990000000000001".to_owned(),
        metadata_location: "s3://fixture/metadata.json".to_owned(),
        manifest_list_location: "s3://fixture/manifest.avro".to_owned(),
    }
}

fn schema_of(lane: ByPnuLane) -> &'static str {
    crate::by_pnu_serving_manifest_publish::document_schema_version(lane)
}

/// A served generation baked before a schema bump is read under the schema its manifest
/// records, and refused under this release's (2026-10-19: generation 4 was stamped
/// parcel_by_pnu_profile.v1 when #780 made the constant v2, and the gateway's deploy smoke
/// rolled back on it).
#[test]
fn a_served_document_is_held_to_the_schema_its_state_records() -> anyhow::Result<()> {
    let parcel = Renderer::Parcel.render(&parcel_provenance(), &parcel_row())?;
    let mut older: JsonValue = serde_json::from_slice(&parcel.bytes)?;
    let recorded = PARCEL_DOCUMENT_SCHEMA_EXPANDS[0];
    assert_ne!(recorded, PARCEL_DOCUMENT_SCHEMA_VERSION);
    older["schema_version"] = JsonValue::from(recorded);
    let older = serde_json::to_vec(&older)?;
    join(
        ByPnuLane::Parcel,
        recorded,
        &[(DOCUMENTS, older.as_slice())],
    )?;
    assert!(join(
        ByPnuLane::Parcel,
        PARCEL_DOCUMENT_SCHEMA_VERSION,
        &[(DOCUMENTS, older.as_slice())]
    )
    .is_err());

    let building = fixture_document()?;
    let mut stamped = building.clone();
    stamped.schema_version = "foundation-platform.building_by_pnu_profile.v2".to_owned();
    let older = pack_document(&stamped)?;
    join(
        ByPnuLane::Building,
        &stamped.schema_version,
        &[(DOCUMENTS, older.bytes.as_slice())],
    )?;
    assert!(join(
        ByPnuLane::Building,
        schema_of(ByPnuLane::Building),
        &[(DOCUMENTS, older.bytes.as_slice())]
    )
    .is_err());
    // A page an earlier release baked answers beside them until the next whole generation.
    for (page, read) in [
        ("foundation-platform.building_by_pnu_page.v1", true),
        ("foundation-platform.building_by_pnu_page.v2", true),
        ("foundation-platform.building_by_pnu_page.v3", true),
        ("foundation-platform.building_by_pnu_page.v4", true),
        (building_document::BUILDING_PAGE_SCHEMA_VERSION, true),
        ("foundation-platform.building_by_pnu_page.v999", false),
    ] {
        let page = serde_json::to_vec(&serde_json::json!({
            "schema_version": page, "pnu": building.pnu, "source": building.source,
            "page": {"index": 1, "count": 2}, "buildings": building.buildings, "unlinked_units": [],
        }))?;
        let joined = join(
            ByPnuLane::Building,
            schema_of(ByPnuLane::Building),
            &[(DOCUMENTS, page.as_slice())],
        );
        assert_eq!(joined.is_ok(), read);
    }
    // A state whose patch expanded v2 to this release's version answers both.
    let newer = pack_document(&building)?;
    let served = [
        stamped.schema_version.as_str(),
        schema_of(ByPnuLane::Building),
    ];
    for bytes in [&older.bytes, &newer.bytes] {
        join_any(
            ByPnuLane::Building,
            &served,
            &[(DOCUMENTS, bytes.as_slice())],
        )?;
    }
    assert!(join_any(
        ByPnuLane::Building,
        &served[1..],
        &[(DOCUMENTS, older.bytes.as_slice())]
    )
    .is_err());
    assert!(join_any(
        ByPnuLane::Building,
        &[],
        &[(DOCUMENTS, newer.bytes.as_slice())]
    )
    .is_err());
    Ok(())
}

/// The parcel pack holds the object lane's bytes exactly: the renderer is the object
/// export's own builder, and the validator takes what it wrote.
#[test]
fn a_parcel_pack_holds_the_object_bytes() -> anyhow::Result<()> {
    let row = parcel_row();
    let document = Renderer::Parcel.render(&parcel_provenance(), &row)?;
    let object = parcel_document::build(
        &parcel_document::GoldSnapshotProvenance {
            table: "gold.parcel_profile".to_owned(),
            iceberg_snapshot_id: "999990000000000001".to_owned(),
            metadata_location: "s3://fixture/metadata.json".to_owned(),
            manifest_list_location: "s3://fixture/manifest.avro".to_owned(),
        },
        &row,
    )?;
    assert_eq!(document.path, object.pnu);
    // Packed under the dong its place was born under, whatever dong its PNU names now.
    assert_eq!(
        document.key,
        "999990000199999999-9999-5999-9999-000000000001"
    );
    assert_eq!(document.bytes, object.body);
    let bytes = fragment(&document, DOCUMENTS)?;
    join(
        ByPnuLane::Parcel,
        schema_of(ByPnuLane::Parcel),
        &[(DOCUMENTS, bytes.as_slice())],
    )?;
    Ok(())
}

#[test]
fn a_row_the_resolver_has_not_placed_is_refused() {
    for column in ["pnu", "place_id", "place_unit"] {
        let mut row = parcel_row();
        row.insert(column.to_owned(), JsonValue::Null);
        assert!(Renderer::Parcel.key(&row).is_err(), "{column}");
        assert!(places_entry(&row).is_err(), "{column}");
    }
}

/// A building document is not a parcel document, and neither is a parcel one without its PNU.
#[test]
fn a_parcel_pack_refuses_another_lanes_member() -> anyhow::Result<()> {
    let building = pack_document(&fixture_document()?)?;
    assert!(join(
        ByPnuLane::Parcel,
        schema_of(ByPnuLane::Parcel),
        &[(DOCUMENTS, building.bytes.as_slice())]
    )
    .is_err());
    let parcel = Renderer::Parcel.render(&parcel_provenance(), &parcel_row())?;
    assert!(join(
        ByPnuLane::Building,
        schema_of(ByPnuLane::Building),
        &[(DOCUMENTS, parcel.bytes.as_slice())]
    )
    .is_err());
    let mut nameless: JsonValue = serde_json::from_slice(&parcel.bytes)?;
    nameless["pnu"] = JsonValue::Null;
    let nameless = serde_json::to_vec(&nameless)?;
    assert!(join(
        ByPnuLane::Parcel,
        schema_of(ByPnuLane::Parcel),
        &[(DOCUMENTS, nameless.as_slice())]
    )
    .is_err());
    Ok(())
}

/// The pack holds the served bytes exactly, and reading them back gives the same bytes: the
/// pack lane serves what the object lane served.
#[test]
fn the_documents_section_holds_the_served_bytes() -> anyhow::Result<()> {
    let document = fixture_document()?;
    assert!(!document.buildings[0].floors.is_empty());
    assert!(!document.buildings[0].units[0]
        .official_price_history
        .is_empty());
    let bytes = fragment(&pack_document(&document)?, DOCUMENTS)?;
    assert_eq!(bytes, document.to_bytes()?);
    join(
        ByPnuLane::Building,
        schema_of(ByPnuLane::Building),
        &[(DOCUMENTS, bytes.as_slice())],
    )?;
    Ok(())
}

#[test]
fn other_sections_and_other_bytes_are_refused() -> anyhow::Result<()> {
    let document = pack_document(&fixture_document()?)?;
    assert!(fragment(&document, "floors").is_err());
    let bytes = fragment(&document, DOCUMENTS)?;
    assert!(join(
        ByPnuLane::Building,
        schema_of(ByPnuLane::Building),
        &[("floors", bytes.as_slice())]
    )
    .is_err());
    assert!(join(ByPnuLane::Building, schema_of(ByPnuLane::Building), &[]).is_err());
    assert!(join(
        ByPnuLane::Building,
        schema_of(ByPnuLane::Building),
        &[(DOCUMENTS, b"[]".as_slice())]
    )
    .is_err());
    Ok(())
}
