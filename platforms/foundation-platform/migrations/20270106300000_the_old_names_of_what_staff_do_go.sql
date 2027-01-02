-- No program names these any more: the release before this one reads and writes the tables where they are. That a decision
-- was folded into the lineage is in the lineage's own rows, and nothing reads a second record of it.
-- squawk-ignore ban-drop-view
DROP VIEW catalog.operator_action, catalog.data_status, catalog.lineage_steward_decision, catalog.lineage_steward_approval,
    catalog.lineage_review_claim, catalog.lineage_review_item;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.lineage_steward_fold;
DROP FUNCTION catalog.reject_steward_record_mutation();

-- What a new table of the catalog gave the collectors' login by itself, and where the code server's found the old names.
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_api') THEN
        ALTER DEFAULT PRIVILEGES IN SCHEMA catalog REVOKE ALL ON TABLES FROM foundation_api;
        ALTER DEFAULT PRIVILEGES IN SCHEMA catalog REVOKE ALL ON SEQUENCES FROM foundation_api;
    END IF;
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_operator_requests') THEN
        REVOKE USAGE ON SCHEMA catalog FROM foundation_operator_requests;
    END IF;
END;
$$;
