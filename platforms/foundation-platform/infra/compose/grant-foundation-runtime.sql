\set ON_ERROR_STOP on

-- Who writes which schema. A role holds what its programs do and nothing else; the listing and member services' are in
-- infra/aws-base/foundation-runtime-grants-aws.sql, which runs after this.
--   foundation_api        the collectors, and the lineage load
--   foundation_reader     the loads: they read what the collectors landed and write nothing here
--   foundation_publisher  the tile bakes
--   foundation_staff      the console's service
-- In one transaction, so that a run under way never finds a right taken before it is given back.
BEGIN;

-- What foundation_api held of the others' while every run and the console's service were that one role.
REVOKE ALL ON SCHEMA public, listing, member, audit FROM foundation_api;
REVOKE ALL ON TABLE public._sqlx_migrations FROM foundation_api;
REVOKE ALL ON ALL TABLES IN SCHEMA collect, staff, listing, member, audit FROM foundation_api;
REVOKE ALL ON ALL SEQUENCES IN SCHEMA collect FROM foundation_api;
REVOKE ALL ON ALL SEQUENCES IN SCHEMA member FROM foundation_api;
REVOKE EXECUTE ON FUNCTION
    audit.append(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid, text),
    audit.advance_cursor(text, text, text)
    FROM foundation_api;
ALTER DEFAULT PRIVILEGES FOR ROLE foundation_migrator IN SCHEMA catalog REVOKE ALL ON TABLES FROM foundation_api;
ALTER DEFAULT PRIVILEGES FOR ROLE foundation_migrator IN SCHEMA catalog REVOKE ALL ON SEQUENCES FROM foundation_api;

-- The console's service is ready when the migrations it was built with are the database's (`/readyz`).
GRANT USAGE ON SCHEMA public TO foundation_staff;
GRANT SELECT ON TABLE public._sqlx_migrations TO foundation_staff;

-- collect: what the sources gave. A collector adds to it, and says again of a source, a run and an object what it is now.
GRANT USAGE ON SCHEMA collect TO foundation_api, foundation_reader;
GRANT SELECT ON ALL TABLES IN SCHEMA collect TO foundation_api, foundation_reader;
GRANT INSERT ON TABLE collect.source_catalog, collect.ingestion_run, collect.bronze_object, collect.bronze_object_version,
    collect.bronze_object_measurement, collect.bronze_object_member, collect.seen TO foundation_api;
GRANT UPDATE ON TABLE collect.source_catalog, collect.ingestion_run, collect.bronze_object TO foundation_api;
-- The console's data status counts it.
GRANT USAGE ON SCHEMA collect TO foundation_staff;
GRANT SELECT ON TABLE collect.source_catalog, collect.bronze_object TO foundation_staff;

-- staff: what staff ask for, decide and are told. A run-now starts a lane's job, so no lane may ask for one; a request is
-- answered and never removed. The row of data status is its judge's (foundation-runtime-grants-aws.sql).
GRANT USAGE ON SCHEMA staff TO foundation_staff, foundation_api;
GRANT SELECT ON ALL TABLES IN SCHEMA staff TO foundation_staff;
GRANT INSERT ON TABLE staff.operator_action, staff.lineage_steward_decision, staff.lineage_steward_approval TO foundation_staff;
GRANT INSERT, UPDATE, DELETE ON TABLE staff.lineage_review_claim TO foundation_staff;
-- To lock the one row a claim or an approval is of, which takes the right to write a column of it.
GRANT UPDATE (item_id) ON TABLE staff.lineage_review_item TO foundation_staff;
GRANT UPDATE (decision_id) ON TABLE staff.lineage_steward_decision TO foundation_staff;
GRANT EXECUTE ON FUNCTION staff.lineage_waiting_counts() TO foundation_staff;
-- The lineage load fills the stewards' queue anew, reads what they decided, and says which decisions it has folded in.
GRANT SELECT ON TABLE staff.lineage_review_item, staff.lineage_steward_decision, staff.lineage_standing_decision,
    staff.lineage_steward_fold TO foundation_api;
GRANT INSERT, DELETE ON TABLE staff.lineage_review_item TO foundation_api;
-- It keeps since when each item waits.
GRANT SELECT ON TABLE staff.lineage_review_state TO foundation_api;
-- A claim goes with the item it is on.
GRANT SELECT, DELETE ON TABLE staff.lineage_review_claim TO foundation_api;
GRANT INSERT ON TABLE staff.lineage_steward_fold TO foundation_api;

-- catalog: the map's releases. The views in it are the old names of the tables that moved.
GRANT USAGE ON SCHEMA catalog TO foundation_publisher, foundation_staff, foundation_reader;
SELECT format(line, c.oid::regclass)
FROM pg_class c, unnest(ARRAY[
    'REVOKE ALL ON %s FROM foundation_api, foundation_publisher',
    'GRANT SELECT ON %s TO foundation_publisher, foundation_staff']) AS line
WHERE c.relnamespace = 'catalog'::regnamespace AND c.relkind = 'r' \gexec
-- What a bake adds. What a release was made from is evidence, and a release is one for good: neither is rewritten.
GRANT INSERT ON TABLE catalog.source_record, catalog.file_asset, catalog.publication_revision,
    catalog.vector_tile_publication_unit, catalog.vector_tile_build_job, catalog.vector_tile_release,
    catalog.vector_tile_release_layer, catalog.vector_tile_release_source_file_asset, catalog.vector_tile_runtime_manifest,
    catalog.vector_tile_runtime_manifest_unit, catalog.vector_tile_runtime_manifest_pointer,
    catalog.catalog_mutation_idempotency TO foundation_publisher;
-- How a bake stands, and which release and manifest are out now.
GRANT UPDATE ON TABLE catalog.vector_tile_publication_unit, catalog.vector_tile_build_job,
    catalog.vector_tile_runtime_manifest_pointer TO foundation_publisher;
-- To hold the release a bake is over, which takes the right to write a column of it.
GRANT UPDATE (id) ON TABLE catalog.vector_tile_release TO foundation_publisher;
GRANT DELETE ON TABLE catalog.vector_tile_release_source_file_asset, catalog.catalog_mutation_idempotency TO foundation_publisher;
-- The complexes' copy, which their load writes.
GRANT INSERT, UPDATE ON TABLE catalog.industrial_complex TO foundation_publisher;
-- An edit of the map is folded over the release it was drawn on.
GRANT SELECT ON TABLE catalog.vector_tile_release TO foundation_reader;

-- The audit record: both roles read it and write it through its two
-- doors only. No application role holds INSERT, UPDATE, DELETE or TRUNCATE on any audit table, and
-- `audit.record` (the doors' shared step, which checks no source) is executable by neither.
GRANT USAGE ON SCHEMA audit TO foundation_staff, foundation_audit_importer;
REVOKE ALL ON ALL TABLES IN SCHEMA audit FROM foundation_staff, foundation_audit_importer;
GRANT SELECT ON TABLE audit.event, audit.digest, audit.digest_witness, audit.import_cursor, audit.source,
    audit.chain_move
    TO foundation_staff, foundation_audit_importer;
GRANT EXECUTE ON FUNCTION
    audit.append(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid, text),
    audit.advance_cursor(text, text, text)
    TO foundation_staff, foundation_audit_importer;
-- The hourly digest is made and witnessed by the importer role only.
GRANT EXECUTE ON FUNCTION audit.make_digest(), audit.witness_digest(bigint, jsonb) TO foundation_audit_importer;

-- The old names give a role what the tables give it and nothing more, so the release before this one works until it stops.
CREATE TEMP VIEW old_name AS
SELECT v.oid::regclass AS name, t.oid AS moved, t.relacl
FROM pg_class v JOIN pg_class t ON t.relname = v.relname AND t.relkind = 'r'
 AND t.relnamespace IN ('collect'::regnamespace, 'staff'::regnamespace)
WHERE v.relnamespace = 'catalog'::regnamespace AND v.relkind = 'v';
SELECT format('REVOKE ALL ON %s FROM foundation_api, foundation_reader, foundation_publisher, foundation_staff', name)
FROM old_name \gexec
SELECT format('GRANT %s ON %s TO %s', a.privilege_type, name, a.grantee::regrole)
FROM old_name, aclexplode(relacl) AS a
WHERE a.grantee::regrole::text IN ('foundation_api', 'foundation_reader', 'foundation_publisher', 'foundation_staff') \gexec
SELECT format('GRANT %s (%I) ON %s TO %s', a.privilege_type, c.attname, name, a.grantee::regrole)
FROM old_name JOIN pg_attribute c ON c.attrelid = moved, aclexplode(c.attacl) AS a
WHERE a.grantee::regrole::text IN ('foundation_api', 'foundation_reader', 'foundation_publisher', 'foundation_staff') \gexec
DROP VIEW old_name;

COMMIT;
