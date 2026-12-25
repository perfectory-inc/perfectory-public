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
