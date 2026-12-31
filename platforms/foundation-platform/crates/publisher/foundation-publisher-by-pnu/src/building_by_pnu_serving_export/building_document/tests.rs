use super::*;
use serde_json::json;

const PNU: &str = "9999900000100000000";

/// The place of a test PNU: one synthetic place a PNU, named by its last 12 digits.
pub fn place_of(pnu: &str) -> String {
    format!("99999999-9999-5999-9999-{}", &pnu[7..])
}

fn unit(building_id: Option<uuid::Uuid>) -> JsonValue {
    json!({"register_pk": "UNIT-1",
        "building_register_pk": building_id.map(|_| "BLDG-1"),
        "building_link_evidence": crate::building_link_evidence::source_fixture(),
        "id": building_unit_id_for_register_pk("UNIT-1"),
        "parcel_id": place_of(PNU), "building_id": building_id,
        "building_name": "", "dong_name": "", "ho_name": "101", "floor_label": "1",
        "exclusive_area_m2": null, "usage_name": "", "structure_name": "", "official_price_history": []})
}

fn provenance() -> GoldSnapshotProvenance {
    GoldSnapshotProvenance {
        table: "gold.building_profile".to_owned(),
        iceberg_snapshot_id: "999990000000000001".to_owned(),
        metadata_location: "s3://fixture/metadata.json".to_owned(),
        manifest_list_location: "s3://fixture/manifest.avro".to_owned(),
    }
}

fn build(
    provenance: &GoldSnapshotProvenance,
    row: &JsonMap<String, JsonValue>,
) -> anyhow::Result<Vec<u8>> {
    document(provenance, row)?.to_bytes()
}

fn row() -> JsonMap<String, JsonValue> {
    JsonMap::from_iter([
        ("pnu".to_owned(), json!(PNU)),
        ("place_id".to_owned(), json!(place_of(PNU))),
        ("buildings_json".to_owned(), json!("[]")),
        ("unlinked_units_json".to_owned(), json!("[]")),
    ])
}

fn row_with_building(unit: JsonValue) -> anyhow::Result<JsonMap<String, JsonValue>> {
    let mut row = row();
    row.insert(
        "buildings_json".to_owned(),
        json!(serde_json::to_string(&json!([{
            "register_pk": "BLDG-1", "id": building_id_for_register_pk("BLDG-1"),
            "parcel_id": place_of(PNU),
            "purpose_code": "03000", "structure_code": null, "floor_area_m2": null,
            "stories": null, "below_ground_floors": 0, "has_rooftop": false,
            "rooftop_area_m2": null, "rooftop_usage": "", "built_year": null,
            "floors": [], "units": [unit]
        }]))?),
    );
    Ok(row)
}

#[test]
fn a_unit_may_stand_on_another_parcel_than_its_building_and_no_other_part_may() -> anyhow::Result<()>
{
    let elsewhere = json!(place_of("9999900000200000000"));
    let mut linked = unit(Some(building_id_for_register_pk("BLDG-1")));
    linked["parcel_id"] = elsewhere.clone();
    let mut row = row_with_building(linked)?;
    let document: JsonValue = serde_json::from_slice(&build(&provenance(), &row)?)?;
    assert_eq!(document["pnu"], PNU);
    let building = &document["buildings"][0];
    assert_eq!(building["parcel_id"], json!(place_of(PNU)));
    assert_eq!(building["units"][0]["parcel_id"], elsewhere);

    // The building, and a unit no building holds, are of the place the row stands on.
    row.insert("place_id".to_owned(), elsewhere.clone());
    assert!(build(&provenance(), &row).is_err());
    let mut unlinked = unit(None);
    unlinked["parcel_id"] = elsewhere;
    let mut row = self::row();
    row.insert(
        "unlinked_units_json".to_owned(),
        json!(serde_json::to_string(&vec![unlinked])?),
    );
    assert!(build(&provenance(), &row).is_err());
    Ok(())
}

#[test]
fn nested_unit_requires_explicit_parent_and_complete_relationship_evidence() -> anyhow::Result<()> {
    let source = unit(Some(building_id_for_register_pk("BLDG-1")));
    for key in ["building_register_pk", "building_link_evidence"] {
        let mut bad = source.clone();
        bad.as_object_mut().expect("unit").remove(key);
        assert!(
            build(&provenance(), &row_with_building(bad)?).is_err(),
            "{key}"
        );
    }
    for parent in [json!(null), json!("BLDG-2"), json!(false)] {
        let mut bad = source.clone();
        bad["building_register_pk"] = parent;
        assert!(build(&provenance(), &row_with_building(bad)?).is_err());
    }
    for (key, value) in [
        ("building_link_method", json!("canonical_dong")),
        ("building_link_input_sha256", json!("invalid")),
        ("building_link_reason", json!("basis_parent_conflict")),
    ] {
        let mut bad = source.clone();
        bad["building_link_evidence"][key] = value;
        assert!(
            build(&provenance(), &row_with_building(bad)?).is_err(),
            "{key}"
        );
    }
    Ok(())
}

#[test]
fn proven_parent_without_a_visible_title_remains_an_unlinked_unit() -> anyhow::Result<()> {
    let mut raw = unit(None);
    raw["building_register_pk"] = json!("MISSING-TITLE");
    let mut gold = row();
    gold.insert(
        "unlinked_units_json".to_owned(),
        json!(serde_json::to_string(&vec![raw.clone()])?),
    );
    let artifact = build(&provenance(), &gold)?;
    let document: JsonValue = serde_json::from_slice(&artifact)?;
    assert_eq!(
        document["unlinked_units"][0]["building_id"],
        JsonValue::Null
    );
    assert_eq!(document["unlinked_units"][0]["id"], raw["id"]);
    for bad_parent in [json!("UNIT-1"), json!(false)] {
        let mut bad = raw.clone();
        bad["building_register_pk"] = bad_parent;
        gold.insert(
            "unlinked_units_json".to_owned(),
            json!(serde_json::to_string(&vec![bad])?),
        );
        assert!(build(&provenance(), &gold).is_err());
    }
    raw["building_link_evidence"]["building_link_input_sha256"] = json!("invalid");
    gold.insert(
        "unlinked_units_json".to_owned(),
        json!(serde_json::to_string(&vec![raw])?),
    );
    assert!(build(&provenance(), &gold).is_err());
    Ok(())
}

#[test]
fn spark_fixture_matches_catalog_identity_and_public_dtos() -> anyhow::Result<()> {
    let manifest_dir =
        std::env::var("CARGO_MANIFEST_DIR").context("Cargo test manifest directory")?;
    let path = std::path::Path::new(&manifest_dir)
        .join("../../../scripts/lakehouse/tests/fixtures/building_panel_gold_row.json");
    let row: JsonMap<String, JsonValue> = serde_json::from_slice(&std::fs::read(path)?)?;
    let artifact = build(&provenance(), &row)?;
    let document: JsonValue = serde_json::from_slice(&artifact)?;
    let mut building = document["buildings"][0].clone();
    let object = building
        .as_object_mut()
        .context("fixture building is not an object")?;
    object.remove("floors");
    object.remove("units");
    // The fixture's register states no names (Gold null): the document leaves them out, so the
    // golden packs built from it keep their bytes. Named buildings: the focused test below.
    assert!(object.get("purpose_name").is_none() && object.get("structure_name").is_none());
    object.insert("updated_at".to_owned(), json!("2026-01-01T00:00:00Z"));
    let canonical: foundation_contracts::catalog::BuildingResponse =
        serde_json::from_value(building.clone())?;
    assert_eq!(
        serde_json::to_value(canonical)?,
        building,
        "building panel fields drifted from the Catalog DTO"
    );
    assert_eq!(
        document["buildings"][0]["units"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(document["unlinked_units"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        document["buildings"][0]["units"][0]["official_price_history"],
        json!([
            {"base_date": "20100601", "price_won": 35_000_000},
            {"base_date": "20100101", "price_won": 36_000_000}
        ])
    );
    assert!(document["buildings"][0]["units"][0]
        .get("register_pk")
        .is_none());
    Ok(())
}

#[test]
fn a_building_shows_the_registers_names_beside_its_codes() -> anyhow::Result<()> {
    let plain = row_with_building(unit(Some(building_id_for_register_pk("BLDG-1"))))?;
    let mut named = plain.clone();
    let mut buildings: JsonValue = serde_json::from_str(
        named
            .get("buildings_json")
            .and_then(JsonValue::as_str)
            .context("buildings_json is a string")?,
    )?;
    buildings[0]["register_division_name"] = json!("synthetic-division");
    buildings[0]["dong_name"] = json!("synthetic-dong");
    buildings[0]["is_annex"] = json!(true);
    buildings[0]["approval_date"] = json!("1999-06-30");
    buildings[0]["height_m"] = json!(9.5);
    buildings[0]["passenger_elevator_count"] = json!(2);
    buildings[0]["emergency_elevator_count"] = json!(1);
    let sewage = json!([{"method_name": null, "capacity_persons": 50.0, "capacity_m3": 1.5}]);
    buildings[0]["sewage_facilities"] = sewage.clone();
    buildings[0]["purpose_name"] = json!("synthetic-purpose");
    buildings[0]["structure_code"] = json!("21");
    buildings[0]["structure_name"] = json!("synthetic-structure");
    named.insert(
        "buildings_json".to_owned(),
        json!(serde_json::to_string(&buildings)?),
    );

    let document: JsonValue = serde_json::from_slice(&build(&provenance(), &named)?)?;
    let building = &document["buildings"][0];
    assert_eq!(building["register_division_name"], "synthetic-division");
    assert_eq!(building["dong_name"], "synthetic-dong");
    assert_eq!(building["is_annex"], true);
    assert_eq!(building["approval_date"], "1999-06-30");
    assert_eq!(building["height_m"], 9.5);
    assert_eq!(building["passenger_elevator_count"], 2);
    assert_eq!(building["emergency_elevator_count"], 1);
    assert_eq!(building["sewage_facilities"], sewage);
    assert_eq!(
        (&building["purpose_code"], &building["purpose_name"]),
        (&json!("03000"), &json!("synthetic-purpose"))
    );
    assert_eq!(
        (&building["structure_code"], &building["structure_name"]),
        (&json!("21"), &json!("synthetic-structure"))
    );

    // A Gold row without names (every one baked before them) keeps its document bytes.
    let document: JsonValue = serde_json::from_slice(&build(&provenance(), &plain)?)?;
    for absent in [
        "register_division_name",
        "is_annex",
        "dong_name",
        "approval_date",
        "height_m",
        "passenger_elevator_count",
        "emergency_elevator_count",
        "sewage_facilities",
        "purpose_name",
        "structure_name",
    ] {
        assert!(document["buildings"][0].get(absent).is_none(), "{absent}");
    }
    Ok(())
}

#[test]
fn a_document_says_of_the_whole_site_what_the_registers_wrote_and_nothing_of_a_silent_one(
) -> anyhow::Result<()> {
    let said = |site: JsonValue| -> anyhow::Result<JsonValue> {
        let mut row = row();
        row.insert("site_json".to_owned(), site);
        Ok(serde_json::from_slice(&build(&provenance(), &row)?)?)
    };
    let site = |area: JsonValue| {
        json!({"floor_area_m2": area, "parking_count": null,
            "building_coverage_ratio": null, "floor_area_ratio": null})
        .to_string()
    };
    let told = said(json!(site(json!(1250.5))))?;
    assert_eq!(told["site"], json!({"floor_area_m2": 1250.5}));
    for silent in [json!(null), json!(site(json!(null)))] {
        assert!(said(silent)?.get("site").is_none());
    }
    Ok(())
}

/// Text gzip cannot shrink much: hex digits of a xorshift stream.
pub fn noise(seed: usize, length: usize) -> String {
    let mut state = u64::try_from(seed)
        .unwrap_or(0)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        | 1;
    (0..length)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            char::from(b"0123456789abcdef"[usize::try_from(state % 16).unwrap_or(0)])
        })
        .collect()
}

/// A synthetic Gold row of a reserved (99999) PNU: `buildings` buildings of `units` units
/// each, and `unlinked` unlinked units, every unit carrying `noise` bytes of name gzip cannot
/// shrink.
pub fn large_row(
    pnu: &str,
    buildings: usize,
    units: usize,
    unlinked: usize,
    noise_bytes: usize,
) -> anyhow::Result<JsonMap<String, JsonValue>> {
    let place = place_of(pnu);
    let unit_of = |pk: String, parent: Option<&str>, seed: usize| {
        let mut value = unit(parent.map(building_id_for_register_pk));
        value["parcel_id"] = json!(place);
        value["building_register_pk"] = json!(parent);
        value["id"] = json!(building_unit_id_for_register_pk(&pk));
        value["register_pk"] = json!(pk);
        value["building_name"] = json!(noise(seed, noise_bytes));
        value
    };
    let mut built = Vec::new();
    for b in 0..buildings {
        let pk = format!("BLDG-{b}");
        let units = (0..units)
            .map(|u| unit_of(format!("UNIT-{b}-{u}"), Some(&pk), b * units + u))
            .collect::<Vec<_>>();
        built.push(json!({
            "register_pk": pk, "id": building_id_for_register_pk(&pk), "parcel_id": place,
            "purpose_code": "03000", "structure_code": null, "floor_area_m2": null,
            "stories": null, "below_ground_floors": 0, "has_rooftop": false,
            "rooftop_area_m2": null, "rooftop_usage": "", "built_year": null,
            "floors": [{"floor_row_id": format!("FLOOR-{b}"), "floor_kind": "above_ground",
                "floor_number": 1, "floor_index": 1, "floor_display_ko": "1"}],
            "units": units
        }));
    }
    let loose = (0..unlinked)
        .map(|u| unit_of(format!("LOOSE-{u}"), None, 1_000_000 + u))
        .collect::<Vec<_>>();
    let mut gold = row();
    gold.insert("pnu".to_owned(), json!(pnu));
    gold.insert("place_id".to_owned(), json!(place));
    gold.insert(
        "buildings_json".to_owned(),
        json!(serde_json::to_string(&built)?),
    );
    gold.insert(
        "unlinked_units_json".to_owned(),
        json!(serde_json::to_string(&loose)?),
    );
    Ok(gold)
}

fn pages_of(bytes: &[Vec<u8>]) -> anyhow::Result<Vec<BuildingByPnuPage>> {
    bytes
        .iter()
        .map(|page| Ok(serde_json::from_slice(page)?))
        .collect()
}

/// A cut at any page target keeps document order, keeps every page within the
/// target, and joins back into the same bytes, also across a building cut between pages.
#[test]
fn pages_join_back_into_the_document_they_cut() -> anyhow::Result<()> {
    let mut row = large_row(PNU, 3, 40, 7, 64)?;
    row.insert("site_json".to_owned(), json!(r#"{"parking_count": 31}"#));
    let document = document(&provenance(), &row)?;
    let whole = document.to_bytes()?;
    let member = crate::by_pnu_pack::member_length(&whole)?;
    for target in [member / 2 + 1, member / 3, member / 7] {
        let bytes =
            document_pages::paginate(&Pager::of(&document), member.div_ceil(target), target, 64)?;
        let pages = pages_of(&bytes)?;
        assert!(pages.len() >= 2, "{target}: {} pages", pages.len());
        for (page, served) in pages.iter().zip(&bytes) {
            assert!(crate::by_pnu_pack::member_length(served)? <= target);
            assert_eq!(page.schema_version, BUILDING_PAGE_SCHEMA_VERSION);
            assert_eq!(page.page.count, u32::try_from(pages.len())?);
            assert_eq!(page.site, document.site);
        }
        assert_eq!(join_pages(&pages)?.to_bytes()?, whole);
        // A building's floors are on its first page only.
        let floors = pages
            .iter()
            .flat_map(|page| &page.buildings)
            .map(|building| building.floors.len())
            .sum::<usize>();
        assert_eq!(floors, 3);
    }
    Ok(())
}

/// Pages that are not one document's 1..n in order are refused, never joined.
#[test]
fn pages_of_another_document_or_order_are_refused() -> anyhow::Result<()> {
    let document = document(&provenance(), &large_row(PNU, 2, 30, 3, 64)?)?;
    let member = crate::by_pnu_pack::member_length(&document.to_bytes()?)?;
    let pages = pages_of(&document_pages::paginate(
        &Pager::of(&document),
        3,
        member / 3,
        64,
    )?)?;
    let mut reversed = pages.clone();
    reversed.reverse();
    assert!(join_pages(&reversed).is_err());
    assert!(join_pages(&pages[1..]).is_err(), "a missing first page");
    let mut other = pages.clone();
    other[1].source.iceberg_snapshot_id = "999990000000000002".to_owned();
    assert!(join_pages(&other).is_err(), "a page of another snapshot");
    let mut other = pages.clone();
    other[1].site = Some(BuildingPanelSite::default());
    assert!(join_pages(&other).is_err(), "a page of another site");
    Ok(())
}

/// The 2026-10-28 stop: a document whose member passes what one request may
/// copy is served as pages, each within the target; one that fits stays whole, byte for byte;
/// one with a single unit too large for any page is withheld instead of failing the bake.
#[test]
fn a_document_past_one_request_is_paged_and_one_no_cut_fits_is_withheld() -> anyhow::Result<()> {
    let budget = &crate::by_pnu_gateway_contract::section_pack_policy()?
        .read_path
        .request_cpu_budget;
    let small = document(&provenance(), &large_row(PNU, 1, 3, 1, 16)?)?;
    assert_eq!(served(&small)?, Served::Whole(small.to_bytes()?));

    let large = document(&provenance(), &large_row(PNU, 4, 150, 10, 1_000)?)?;
    let member = crate::by_pnu_pack::member_length(&large.to_bytes()?)?;
    assert!(
        u64::try_from(member)? > budget.document_max_bytes,
        "{member}"
    );
    let Served::Pages(bytes) = served(&large)? else {
        anyhow::bail!("a document past one request was not paged");
    };
    for page in &bytes {
        assert!(
            u64::try_from(crate::by_pnu_pack::member_length(page)?)?
                <= budget.pages.page_target_bytes
        );
    }
    assert_eq!(
        join_pages(&pages_of(&bytes)?)?.to_bytes()?,
        large.to_bytes()?
    );

    let one_huge_unit = document(&provenance(), &large_row(PNU, 1, 1, 0, 600_000)?)?;
    let Served::Withheld { page, reason } = served(&one_huge_unit)? else {
        anyhow::bail!("a document no cut fits was not withheld");
    };
    assert!(reason.starts_with("document_too_large"), "{reason}");
    let page: BuildingByPnuPage = serde_json::from_slice(&page)?;
    assert_eq!(page.withheld.as_deref(), Some(reason.as_str()));
    assert!(page.buildings.is_empty() && page.unlinked_units.is_empty());
    assert!(
        join_pages(&[page]).is_err(),
        "a withheld page joins into nothing"
    );
    Ok(())
}

#[test]
fn same_snapshot_and_content_have_identical_bytes_without_runtime_fields() -> anyhow::Result<()> {
    let first = build(&provenance(), &row())?;
    let mut other = row();
    other.insert("published_at_utc".to_owned(), json!("2099-01-01T00:00:00Z"));
    let mut source = provenance();
    source.metadata_location = "s3://fixture/moved-metadata.json".to_owned();
    assert_eq!(first, build(&source, &other)?);
    let body: JsonValue = serde_json::from_slice(&first)?;
    assert_eq!(body["buildings"], json!([]));
    assert!(body["source"].get("metadata_location").is_none());
    Ok(())
}

#[test]
fn refuses_missing_sections_bad_pnu_and_foreign_identity() -> anyhow::Result<()> {
    let mut missing = row();
    missing.remove("buildings_json");
    assert!(build(&provenance(), &missing).is_err());
    let mut bad = row();
    bad.insert("pnu".to_owned(), json!("../outside"));
    assert!(build(&provenance(), &bad).is_err());
    let mut placeless = row();
    placeless.remove("place_id");
    assert!(build(&provenance(), &placeless).is_err());
    let mut foreign = unit(None);
    foreign["id"] = json!(uuid::Uuid::nil());
    let mut bad = row();
    bad.insert(
        "unlinked_units_json".to_owned(),
        json!(serde_json::to_string(&vec![foreign])?),
    );
    assert!(build(&provenance(), &bad).is_err());
    Ok(())
}

#[test]
fn refuses_annual_malformed_negative_and_duplicate_reference_dates() -> anyhow::Result<()> {
    for history in [
        json!([{"base_year": 2010, "price_won": 36_000_000}]),
        json!([{"base_date": "2010-01-01", "price_won": 36_000_000}]),
        json!([{"base_date": "20100101", "price_won": -1}]),
        json!([{"base_date": "20100101", "price_won": 36_000_000},
               {"base_date": "20100101", "price_won": 35_000_000}]),
    ] {
        let mut priced = unit(None);
        priced["official_price_history"] = history;
        let mut bad = row();
        bad.insert(
            "unlinked_units_json".to_owned(),
            json!(serde_json::to_string(&vec![priced])?),
        );
        assert!(build(&provenance(), &bad).is_err());
    }
    Ok(())
}
