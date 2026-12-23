//! Who reaches the members' rows, asked of the rights the rollout really gives each role.

use foundation_disposable_database::{run_in_production_database, TestResult};

/// Every role but the schema's owner, the test's administrator and `PostgreSQL`'s own.
const OTHERS: &str = "r.oid <> c.relowner AND NOT r.rolsuper AND r.rolname NOT LIKE 'pg\\_%'";
/// The member service, the erasure run and the old members' import.
const THEIRS: &str = "('foundation_member', 'foundation_member_erase', 'foundation_member_import')";

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_members_rows_are_read_by_their_own_service_and_rewritten_by_none() -> TestResult {
    run_in_production_database("member_rights", |admin| async move {
        // The broker roster is public; of the rest a lane, the listing service and staff read no name, contact or paper.
        let read_by_others: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT DISTINCT format('%s.%s', c.relname, a.attname) COLLATE \"C\" AS held FROM pg_roles r, pg_class c
             JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
             WHERE c.relnamespace = 'member'::regnamespace AND c.relkind IN ('r', 'p', 'v', 'm') AND {OTHERS}
               AND r.rolname NOT IN {THEIRS} AND c.relname NOT LIKE 'real_estate_broker_%'
               AND has_column_privilege(r.oid, c.oid, a.attnum, 'SELECT')
             ORDER BY held",
        ))
        .fetch_all(&admin)
        .await?;
        assert_eq!(
            read_by_others,
            [
                "acting_brokerage.brokerage_id",
                "acting_member.member_id",
                "business_claim.address",
                "business_claim.claim_id",
                "business_claim.recorded_at",
                "business_claim_place.claim_id",
                "business_claim_place.place_id",
                "business_claim_place.place_unresolved_reason",
                "business_claim_place.placed_at",
                "business_claim_place.pnu",
                "title_deed_place.document_id",
                "title_deed_place.place_id",
                "title_deed_place.place_unresolved_reason",
                "title_deed_place.placed_at",
                "title_deed_place.pnu",
                "title_deed_reading.address",
                "title_deed_reading.document_id",
                "title_deed_reading.recorded_at",
            ]
        );
        let doors: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT DISTINCT c.proname::text FROM pg_roles r, (SELECT *, proowner AS relowner FROM pg_proc) c
             WHERE c.pronamespace = 'member'::regnamespace AND c.prosecdef AND {OTHERS}
               AND r.rolname NOT IN {THEIRS} AND has_function_privilege(r.oid, c.oid, 'EXECUTE')
             ORDER BY 1",
        ))
        .fetch_all(&admin)
        .await?;
        assert_eq!(doors, ["business_claim_head", "canary_contact", "canary_id"]);

        // Rows are added; only the erasure run deletes, and only the roster is loaded again.
        let rewritten: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT format('%s %s %s', r.rolname, p.kind, c.relname)
             FROM pg_roles r, pg_class c, unnest(ARRAY['UPDATE', 'DELETE', 'TRUNCATE']) AS p (kind)
             WHERE c.relnamespace = 'member'::regnamespace AND c.relkind IN ('r', 'p', 'v') AND {OTHERS}
               AND CASE p.kind WHEN 'UPDATE' THEN has_any_column_privilege(r.oid, c.oid, 'UPDATE')
                               ELSE has_table_privilege(r.oid, c.oid, p.kind) END
               AND NOT (r.rolname = 'foundation_member_erase' AND p.kind = 'DELETE')
               AND NOT (c.relname LIKE 'real_estate_broker_%' AND p.kind = 'UPDATE')
             ORDER BY 1",
        ))
        .fetch_all(&admin)
        .await?;
        assert_eq!(rewritten, [""; 0]);

        // Nor does a role of theirs reach another service's rows.
        let elsewhere: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT format('%s %s', r.rolname, c.oid::regclass) FROM pg_roles r, pg_class c
             WHERE r.rolname IN {THEIRS} AND c.relkind IN ('r', 'p', 'v', 'm')
               AND c.relnamespace::regnamespace::text NOT IN ('member', 'public', 'pg_catalog', 'information_schema')
               AND has_schema_privilege(r.oid, c.relnamespace, 'USAGE')
               AND has_any_column_privilege(r.oid, c.oid, 'SELECT, INSERT, UPDATE')
             ORDER BY 1",
        ))
        .fetch_all(&admin)
        .await?;
        assert_eq!(elsewhere, [""; 0]);
        Ok(())
    })
    .await
}
