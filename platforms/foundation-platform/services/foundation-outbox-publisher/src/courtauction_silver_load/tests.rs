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
