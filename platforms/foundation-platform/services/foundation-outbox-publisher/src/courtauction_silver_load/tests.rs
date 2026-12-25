//! What the lane plans.

/// The lane plans every role's objects, and each plan's table is one its roles write (else
/// `planned_objects` refuses the plan at run time).
#[test]
fn the_lane_plans_every_role_into_a_table_it_writes() {
    use foundation_publisher_silver::courtauction_silver_stage::ROLES;

    for role in ROLES {
        assert!(
            super::PLANS.iter().any(|(_, roles)| roles.contains(&role)),
            "{} has no plan",
            role.name()
        );
    }
    for (table, roles) in super::PLANS {
        for role in roles {
            assert!(
                role.tables().iter().any(|(name, _)| *name == table),
                "{} does not write {table}",
                role.name()
            );
        }
    }
}

/// Every table of a role but the read records has the one folder that is to take its place, over the role's own source,
/// or the case's: the folder reads a case from its 사건상세 alone.
#[test]
fn every_table_is_counted_beside_its_folder() -> anyhow::Result<()> {
    use foundation_publisher_silver::{
        courtauction_silver_stage::{CourtAuctionSource, Keep, ROLES},
        dataset_folders::object,
    };

    let source = CourtAuctionSource::compiled()?;
    let mut counted = Vec::new();
    for path in super::FOLDERS {
        let folder = object(path)?;
        let table = folder.contract().table_name.as_str();
        let mut roles = Vec::new();
        for role in ROLES {
            if source.source_slug(role)? == folder.source() {
                roles.push(role);
            }
        }
        assert_eq!(roles.len(), 1, "{path}");
        assert!(
            roles[0].tables().iter().any(|(name, _)| *name == table),
            "{path}"
        );
        counted.push(table);
    }
    for role in ROLES {
        for (table, keep) in role.tables() {
            // Nothing asks for the 감정평가서 PDF any more, so its table has no new rows and no folder.
            let kept = *keep == Keep::Every || *table == "silver.court_auction_appraisal_report";
            assert_eq!(counted.contains(table), !kept, "{table}");
        }
    }
    Ok(())
}

/// A run of one object a role, and the run after a code change: what the load runs over the stage for each table, but for
/// its reads of the catalog.
#[test]
fn every_table_goes_through_the_load_beside_its_folder() -> anyhow::Result<()> {
    use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};

    use anyhow::Context;
    use foundation_publisher_silver::{
        courtauction_silver_stage::{
            finish_search, offer_search, read_object, search_complete, CourtAuctionSource,
            PlannedObject, Role, ROLES,
        },
        duckdb_parquet_stage::DuckDbParquetStage,
        silver_load_pass::PassRows,
    };

    use super::{beside_the_folders, cases_by_document, contract, rows_to_add};
    use crate::stage_beside_folder::synthetic;

    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let source = CourtAuctionSource::compiled()?;
    stage
        .connection()
        .execute_batch(&CourtAuctionSource::values_sql())?;
    synthetic::reference(&stage)?;
    let ingested_at = chrono::Utc::now();
    let mut passes = BTreeMap::new();
    let mut counted = BTreeSet::new();
    let mut differences = Vec::new();
    for rederives in [false, true] {
        for role in ROLES {
            let search = matches!(role, Role::ItemSearch | Role::SaleResultSearch);
            // The two searches answer in one shape.
            let fixture = if search { "item_search" } else { role.name() };
            let object = PlannedObject {
                object_key: format!("bronze/source=synthetic/{}.gz", role.name()),
                role,
                source_snapshot_id: "20990102T030405Z".to_owned(),
                path: synthetic::landed(
                    directory.path(),
                    &format!("courtauction_silver_stage/fixtures/{fixture}.jsonl"),
                )?,
            };
            let staged = read_object(&stage, &source, &object, ingested_at)?;
            let mut complete = false;
            if search {
                complete = search_complete(&stage, &source, role)?;
                let table = contract(role.tables()[0].0)?;
                offer_search(&stage, role, table)?;
                synthetic::served(&stage)?;
                finish_search(&stage, table)?;
            }
            let folders =
                beside_the_folders(&stage, &source, &object, &staged, ingested_at, || {
                    synthetic::served(&stage)
                })?;
            for (table, found) in folders.as_object().context("the folders by their tables")? {
                counted.insert(table.clone());
                differences.extend(synthetic::difference(table, found));
            }
            for table in &staged {
                let pass = match passes.entry(table.table) {
                    Entry::Occupied(open) => open.into_mut(),
                    Entry::Vacant(absent) => {
                        absent.insert(PassRows::open(&stage, contract(table.table)?, None)?)
                    }
                };
                let (rows, ..) = rows_to_add(
                    &stage,
                    table,
                    &object,
                    (pass.current(), rederives),
                    complete,
                    ingested_at,
                )?;
                pass.add(&stage, &rows)?;
            }
        }
    }
    assert_eq!(differences, Vec::<String>::new());
    assert_eq!(counted.len(), super::FOLDERS.len());
    let rows = |table: &str| passes.get(table).map(PassRows::current);
    let cases = cases_by_document(
        &stage,
        rows("silver.court_auction_case"),
        rows("silver.court_auction_case_document_fetch_attempt"),
    )?;
    assert!(cases["cases"].as_i64() > Some(0), "{cases}");
    Ok(())
}
