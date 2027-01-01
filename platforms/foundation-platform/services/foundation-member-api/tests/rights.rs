//! Who reaches the members' rows, asked of the rights the rollout really gives each role, inherited ones too.

use foundation_disposable_database::{run_in_production_database, TestResult};

/// The member service, the erasure run and the old members' import.
const THEIRS: &str = "('foundation_member', 'foundation_member_erase', 'foundation_member_import')";

/// Each role `r` that holds `privilege` (its role at `{}`), as its own or through a role it inherits, and neither owns the
/// schema, administers the test nor is `PostgreSQL`'s own.
fn holds(privilege: &str) -> String {
    let its = privilege.replace("{}", "r.oid");
    format!("NOT r.rolsuper AND r.rolname <> 'foundation_migrator' AND r.rolname NOT LIKE 'pg\\_%' AND {its}")
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn a_members_rows_are_read_by_their_own_service_and_rewritten_by_few() -> TestResult {
    run_in_production_database("member_rights", |admin| async move {
        let ask = async |sql: String| {
            sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql.as_str())).fetch_all(&admin).await
        };
        // The broker roster is public; of the rest a lane, the listing service and staff read no name, contact or paper.
        let read_by_others = ask(format!(
            "SELECT format('%s %s(%s)', r.rolname, c.relname, string_agg(a.attname, ' ' ORDER BY a.attname)) COLLATE \"C\"
             FROM pg_roles r, pg_class c JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
             WHERE c.relnamespace = 'member'::regnamespace AND c.relkind IN ('r', 'p', 'v', 'm')
               AND r.rolname NOT IN {THEIRS} AND c.relname NOT LIKE 'real_estate_broker_%' AND {}
             GROUP BY r.rolname, c.relname ORDER BY 1",
            holds("has_column_privilege({}, c.oid, a.attnum, 'SELECT')"),
        ))
        .await?;
        assert_eq!(
            read_by_others,
            [
                "foundation_broker_roster claim(address claim_id placed_at recorded_at)",
                "foundation_broker_roster document_reading(address placed_at reading_id recorded_at)",
                "foundation_broker_roster place_redirect(place_id redirect_to)",
                "foundation_broker_roster roster_gap(held load_id lost sigungu_code)",
                "foundation_listing acting_member(member_id)",
                "foundation_listing buyer_wants(conditions)",
                "foundation_listing deal_brokerage(organization_id)",
                "foundation_listing may_entrust(listing_id member_id organization_id request_id)",
                "foundation_listing member(left_at member_id suspended_until version zitadel_sub)",
                "foundation_listing membership_current(joined_at kind member_id organization_id role)",
                "foundation_listing office_lead(lead_id open organization_id)",
                "foundation_listing organization(organization_id standing)",
                "foundation_listing organization_open(organization_id)",
                "foundation_listing organization_standing(organization_id standing)",
                "foundation_listing shown_listing(listing_id member_id)",
                "foundation_listing signed_in(member_id standing zitadel_sub)",
                "foundation_listing_eraser acting_member(member_id)",
                "foundation_listing_eraser organization_open(organization_id)",
                "foundation_listing_holder membership_current(joined_at kind member_id organization_id role)",
                "foundation_listing_holder organization_ending(closed empty_since organization_id)",
            ]
        );
        let doors = ask(format!(
            "SELECT format('%s %s', r.rolname, c.proname) COLLATE \"C\" FROM pg_roles r, pg_proc c
             WHERE c.pronamespace = 'member'::regnamespace AND c.prosecdef AND r.rolname NOT IN {THEIRS} AND {}
             ORDER BY 1",
            holds("has_function_privilege({}, c.oid, 'EXECUTE')"),
        ))
        .await?;
        assert_eq!(doors, ["foundation_operator_requests address_head", "foundation_operator_requests staff_waiting_counts", "platform_admin canary_contact"]);

        // Rows are added; what stands now is written again. The erasure run deletes, and the member service a used pass.
        let rewritten = ask(format!(
            "SELECT format('%s %s %s', r.rolname, p.kind, c.relname) COLLATE \"C\"
             FROM pg_roles r, pg_class c, unnest(ARRAY['UPDATE', 'DELETE', 'TRUNCATE']) AS p (kind)
             WHERE c.relnamespace = 'member'::regnamespace AND c.relkind IN ('r', 'p', 'v') AND {}
             ORDER BY 1",
            holds("CASE p.kind WHEN 'UPDATE' THEN has_any_column_privilege({}, c.oid, 'UPDATE') ELSE has_table_privilege({}, c.oid, p.kind) END"),
        ))
        .await?;
        assert_eq!(
            rewritten,
            [
                "foundation_broker_roster DELETE place_redirect",
                "foundation_broker_roster UPDATE claim",
                "foundation_broker_roster UPDATE document_reading",
                "foundation_broker_roster UPDATE real_estate_broker_lookup_load",
                "foundation_broker_roster UPDATE real_estate_broker_member",
                "foundation_broker_roster UPDATE real_estate_broker_office",
                "foundation_member DELETE stream_pass",
                "foundation_member UPDATE alias",
                "foundation_member UPDATE claim",
                "foundation_member UPDATE conversation",
                "foundation_member UPDATE conversation_message",
                "foundation_member UPDATE conversation_photo",
                "foundation_member UPDATE conversation_visit",
                "foundation_member UPDATE deal_offer",
                "foundation_member UPDATE deal_request",
                "foundation_member UPDATE document",
                "foundation_member UPDATE document_reading",
                "foundation_member UPDATE listing_news",
                "foundation_member UPDATE member",
                "foundation_member UPDATE notification",
                "foundation_member UPDATE organization",
                "foundation_member UPDATE password_try",
                "foundation_member UPDATE saved_reply",
                "foundation_member UPDATE staff_saved_reply",
                "foundation_member_erase DELETE access_record",
                "foundation_member_erase DELETE alias",
                "foundation_member_erase DELETE claim",
                "foundation_member_erase DELETE consent",
                "foundation_member_erase DELETE contact_version",
                "foundation_member_erase DELETE conversation",
                "foundation_member_erase DELETE conversation_message",
                "foundation_member_erase DELETE conversation_photo",
                "foundation_member_erase DELETE conversation_report",
                "foundation_member_erase DELETE conversation_report_memo",
                "foundation_member_erase DELETE deal_request",
                "foundation_member_erase DELETE document",
                "foundation_member_erase DELETE gongzzang_import",
                "foundation_member_erase DELETE identity_verification",
                "foundation_member_erase DELETE inquiry_done",
                "foundation_member_erase DELETE interest_version",
                "foundation_member_erase DELETE left_identity",
                "foundation_member_erase DELETE listing_document",
                "foundation_member_erase DELETE member_suspension",
                "foundation_member_erase DELETE membership_version",
                "foundation_member_erase DELETE notification",
                "foundation_member_erase DELETE paper_statement",
                "foundation_member_erase DELETE password_try",
                "foundation_member_erase DELETE refused_attempt",
                "foundation_member_erase DELETE saved_reply",
                "foundation_member_erase UPDATE deal_request",
                "foundation_member_import UPDATE deal_request",
                "foundation_member_import UPDATE organization",
            ]
        );

        // Of another service's rows their roles read the views the listing schema makes for them.
        let elsewhere = ask(format!(
            "SELECT format('%s %s', r.rolname, c.oid::regclass) COLLATE \"C\" FROM pg_roles r, pg_class c
             WHERE r.rolname IN {THEIRS} AND c.relkind IN ('r', 'p', 'v', 'm')
               AND c.relnamespace::regnamespace::text NOT IN ('member', 'public', 'pg_catalog', 'information_schema')
               AND {}
             ORDER BY 1",
            holds("has_any_column_privilege({}, c.oid, 'SELECT, INSERT, UPDATE')"),
        ))
        .await?;
        assert_eq!(
            elsewhere,
            [
                "foundation_member listing.contactable",
                "foundation_member listing.direct_only",
                "foundation_member listing.entrust_news",
                "foundation_member listing.entrusted",
                "foundation_member listing.lifted_news",
                "foundation_member listing.listing_of",
                "foundation_member listing.offer",
                "foundation_member listing.proposed",
                "foundation_member listing.put_in_charge",
                "foundation_member listing.removal_news",
                "foundation_member listing.report_news",
                "foundation_member listing.review_news",
                "foundation_member listing.seller_to_call",
                "foundation_member listing.spoken_of",
                "foundation_member listing.to_entrust",
                "foundation_member listing.validity_news",
                "foundation_member service.answered",
                "foundation_member_erase listing.listing_of",
            ]
        );

        // The collectors' login, the tile bakes' and the console's reach nothing here; of the members' rows no other service
        // adds any but the roster's load.
        let common = ask(format!(
            "SELECT format('%s %s %s', r.rolname, p.kind, c.oid::regclass) COLLATE \"C\"
             FROM pg_roles r, pg_class c, unnest(ARRAY['SELECT', 'INSERT', 'UPDATE']) AS p (kind)
             WHERE c.relkind IN ('r', 'p', 'v', 'm') AND c.relnamespace::regnamespace::text IN ('member', 'listing')
               AND (r.rolname IN ('foundation_api', 'foundation_publisher', 'foundation_reader', 'foundation_staff') OR p.kind = 'INSERT'
                    AND r.rolname NOT IN {THEIRS} AND c.relnamespace = 'member'::regnamespace) AND {}
             ORDER BY 1",
            holds("has_any_column_privilege({}, c.oid, p.kind)"),
        ))
        .await?;
        assert_eq!(
            common,
            [
                "foundation_broker_roster INSERT member.place_redirect",
                "foundation_broker_roster INSERT member.real_estate_broker_lookup_load",
                "foundation_broker_roster INSERT member.real_estate_broker_member",
                "foundation_broker_roster INSERT member.real_estate_broker_office",
                "foundation_broker_roster INSERT member.roster_gap",
            ]
        );
        Ok(())
    })
    .await
}
