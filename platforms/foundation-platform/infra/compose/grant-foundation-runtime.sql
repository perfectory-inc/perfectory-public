\set ON_ERROR_STOP on

REVOKE ALL ON SCHEMA public FROM foundation_api;

-- What the release before this one asks before it says it is ready: which migrations the database has had.
GRANT USAGE ON SCHEMA public TO foundation_api;
GRANT SELECT ON TABLE public._sqlx_migrations TO foundation_api;

GRANT USAGE ON SCHEMA catalog, serving_postgis TO foundation_api;
GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA catalog, serving_postgis
    TO foundation_api;
GRANT USAGE, SELECT, UPDATE ON ALL SEQUENCES IN SCHEMA catalog, serving_postgis
    TO foundation_api;

-- Temporal legal-identity facts are immutable evidence. The API may read them and
-- may call the publisher function, but it cannot rewrite history directly.
--
-- The two revision ledgers are on this list for a reason the fact tables are not: their append-only
-- triggers guard UPDATE and DELETE, and `catalog.administrative_boundary_revision`'s guards only
-- those — so before this line the grant above let `foundation_api` INSERT a revision claiming any
-- canonical snapshot, with no evidence behind it and nothing to refuse it.
-- `catalog.publication_revision` additionally carries a BEFORE INSERT capability trigger, because a
-- grant is a role boundary and stops protecting the moment someone adds a role.
REVOKE INSERT, UPDATE, DELETE ON TABLE
    catalog.administrative_unit_identifier,
    catalog.administrative_unit_transition,
    catalog.administrative_unit_parent,
    catalog.parcel_identifier,
    catalog.parcel_administrative_unit,
    catalog.administrative_boundary_revision,
    catalog.publication_revision,
    catalog.parcel_publication_source_evidence,
    serving_postgis.parcel_boundary_mirror_rebuild_run,
    serving_postgis.parcel_boundary_mirror,
    serving_postgis.spatial_projection_load,
    serving_postgis.parcel_boundary_publication
    FROM foundation_api;

ALTER DEFAULT PRIVILEGES FOR ROLE foundation_migrator IN SCHEMA catalog, serving_postgis
    GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO foundation_api;
ALTER DEFAULT PRIVILEGES FOR ROLE foundation_migrator IN SCHEMA catalog, serving_postgis
    GRANT USAGE, SELECT, UPDATE ON SEQUENCES TO foundation_api;

-- staff: what staff ask for, decide and are told. A run-now starts a lane's job, so no lane may ask for one, and what a
-- person decided is theirs: the lanes read the decisions they fold into the lineage and write nothing here. A request is
-- answered and a decision stands; neither is rewritten or removed. The row of data status is its judge's
-- (infra/aws-base/foundation-runtime-grants-aws.sql). One transaction, so a running service is never without its rights.
BEGIN;
GRANT USAGE ON SCHEMA staff TO foundation_staff, foundation_api;
REVOKE ALL ON ALL TABLES IN SCHEMA staff FROM foundation_staff, foundation_api;
GRANT SELECT ON ALL TABLES IN SCHEMA staff TO foundation_staff;
GRANT INSERT ON TABLE staff.operator_action, staff.lineage_steward_decision, staff.lineage_steward_approval
    TO foundation_staff;
GRANT INSERT, UPDATE, DELETE ON TABLE staff.lineage_review_claim TO foundation_staff;
GRANT SELECT ON TABLE staff.lineage_steward_decision, staff.lineage_steward_approval TO foundation_api;
-- lineage: what the lineage leaves to a person, which the lanes put in place anew and the console reads.
GRANT USAGE ON SCHEMA lineage TO foundation_staff, foundation_api;
GRANT SELECT, INSERT, DELETE ON TABLE lineage.review_item TO foundation_api;
GRANT SELECT ON TABLE lineage.review_item TO foundation_staff;

-- The old names, for the release before this one: they go with the next. The line above for every table of the catalog gave
-- the lanes' role all of each.
REVOKE ALL ON TABLE catalog.operator_action, catalog.data_status, catalog.lineage_steward_decision,
    catalog.lineage_steward_approval, catalog.lineage_review_claim FROM foundation_api;
GRANT SELECT ON TABLE catalog.operator_action, catalog.data_status, catalog.lineage_steward_decision,
    catalog.lineage_steward_approval TO foundation_api, foundation_staff;
GRANT INSERT ON TABLE catalog.operator_action, catalog.lineage_steward_decision, catalog.lineage_steward_approval
    TO foundation_staff;
-- Its console locks the decision it approves by its row.
GRANT UPDATE (decision_id) ON TABLE catalog.lineage_steward_decision TO foundation_staff;
GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE catalog.lineage_review_claim TO foundation_staff;
-- Its lane ends the claims on the items that left the list.
GRANT SELECT, DELETE ON TABLE catalog.lineage_review_claim TO foundation_api;
COMMIT;

-- The audit record: both roles read it and write it through its two
-- doors only. No application role holds INSERT, UPDATE, DELETE or TRUNCATE on any audit table, and
-- `audit.record` (the doors' shared step, which checks no source) is executable by neither.
GRANT USAGE ON SCHEMA audit TO foundation_api, foundation_audit_importer;
REVOKE ALL ON ALL TABLES IN SCHEMA audit FROM foundation_api, foundation_audit_importer;
GRANT SELECT ON TABLE audit.event, audit.digest, audit.digest_witness, audit.import_cursor, audit.source,
    audit.chain_move
    TO foundation_api, foundation_audit_importer;
GRANT EXECUTE ON FUNCTION
    audit.append(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid, text),
    audit.advance_cursor(text, text, text)
    TO foundation_api, foundation_audit_importer;
-- The hourly digest is made and witnessed by the importer role only.
GRANT EXECUTE ON FUNCTION audit.make_digest(), audit.witness_digest(bigint, jsonb) TO foundation_audit_importer;

-- The collectors index the records beside the files of Bronze: a line once written changes only in whether its answers are
-- counted, and what each item last said is made from the lines.
GRANT USAGE ON SCHEMA collect TO foundation_api;
GRANT SELECT, INSERT, UPDATE (counted) ON TABLE collect.received TO foundation_api;
GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE collect.known TO foundation_api;
GRANT SELECT ON TABLE collect.landed TO foundation_api;
GRANT SELECT, INSERT ON TABLE collect.zip TO foundation_api;
-- What the ledgers held before, until they go.
GRANT SELECT, INSERT ON TABLE collect.seen TO foundation_api;
GRANT SELECT ON TABLE collect.seen_in_bronze TO foundation_api;

-- The members' and the listings' schemas are their services'. A lane that writes there has its own login
-- (infra/aws-base/foundation-runtime-grants-aws.sql), and no other reaches them.
