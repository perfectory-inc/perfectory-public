\set ON_ERROR_STOP on

-- What each login holds in this database, and no more: nothing is inherited, and what a login held before goes here first.
--   foundation_api        the collectors, and the lanes that derive the lineage
--   foundation_reader     the loads: they read what the collectors landed and write nothing here
--   foundation_publisher  the map's releases, which no lane writes any more; it goes with their tables
--   foundation_staff      the console's service
-- The listing and member services' are in infra/aws-base/foundation-runtime-grants-aws.sql, which runs after this. One
-- transaction, so neither a service nor a run under way is ever without its rights.
BEGIN;
REVOKE ALL ON SCHEMA public, catalog, collect, staff, lineage, audit
    FROM foundation_api, foundation_reader, foundation_publisher, foundation_staff;
REVOKE ALL ON ALL TABLES IN SCHEMA public, catalog, collect, staff, lineage, audit
    FROM foundation_api, foundation_reader, foundation_publisher, foundation_staff;
REVOKE ALL ON ALL SEQUENCES IN SCHEMA catalog, collect
    FROM foundation_api, foundation_reader, foundation_publisher, foundation_staff;
REVOKE ALL ON ALL FUNCTIONS IN SCHEMA audit FROM foundation_api, foundation_reader, foundation_publisher, foundation_staff;

-- staff: what staff ask for, decide and are told. A run-now starts a lane's job, so no lane may ask for one, and what a
-- person decided is theirs: the lanes read the decisions they fold into the lineage and write nothing here. A request is
-- answered and a decision stands; neither is rewritten or removed. The row of data status is its judge's
-- (infra/aws-base/foundation-runtime-grants-aws.sql).
GRANT USAGE ON SCHEMA staff TO foundation_staff, foundation_api;
GRANT SELECT ON ALL TABLES IN SCHEMA staff TO foundation_staff;
GRANT INSERT ON TABLE staff.operator_action, staff.lineage_steward_decision, staff.lineage_steward_approval
    TO foundation_staff;
GRANT INSERT, UPDATE, DELETE ON TABLE staff.lineage_review_claim TO foundation_staff;
GRANT SELECT ON TABLE staff.lineage_steward_decision, staff.lineage_steward_approval TO foundation_api;
-- lineage: what the lineage leaves to a person, which the lanes put in place anew and the console reads.
GRANT USAGE ON SCHEMA lineage TO foundation_staff, foundation_api;
GRANT SELECT, INSERT, DELETE ON TABLE lineage.review_item TO foundation_api;
GRANT SELECT ON TABLE lineage.review_item TO foundation_staff;

-- catalog: the map's releases. What one adds: what a release was made from is evidence, and a release is one for good.
-- The revisions carry a trigger besides, which refuses an INSERT outside a publisher's transaction.
GRANT USAGE ON SCHEMA catalog TO foundation_publisher, foundation_staff, foundation_reader, foundation_api;
GRANT SELECT ON ALL TABLES IN SCHEMA catalog TO foundation_publisher;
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
GRANT DELETE ON TABLE catalog.vector_tile_release_source_file_asset, catalog.catalog_mutation_idempotency
    TO foundation_publisher;
-- The console shows which are out, and an edit of the map is folded over the release it was drawn on.
GRANT SELECT ON TABLE catalog.vector_tile_publication_unit, catalog.vector_tile_release, catalog.vector_tile_release_layer,
    catalog.vector_tile_runtime_manifest, catalog.vector_tile_runtime_manifest_unit,
    catalog.vector_tile_runtime_manifest_pointer TO foundation_staff;
GRANT SELECT ON TABLE catalog.vector_tile_release TO foundation_reader;

-- The audit record is read, and written through its doors only. No login holds INSERT, UPDATE, DELETE or TRUNCATE on any
-- audit table, and `audit.record` (the doors' shared step, which checks no source) is executable by none.
GRANT USAGE ON SCHEMA audit TO foundation_staff, foundation_audit_importer;
REVOKE ALL ON ALL TABLES IN SCHEMA audit FROM foundation_audit_importer;
GRANT SELECT ON TABLE audit.event, audit.digest, audit.digest_witness, audit.import_cursor, audit.source,
    audit.chain_move
    TO foundation_staff, foundation_audit_importer;
GRANT EXECUTE ON FUNCTION
    audit.append(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid, text)
    TO foundation_staff, foundation_audit_importer;
-- The importer's own: how far it read each source, and the hourly digest, which it makes and witnesses.
GRANT EXECUTE ON FUNCTION audit.advance_cursor(text, text, text), audit.make_digest(), audit.witness_digest(bigint, jsonb)
    TO foundation_audit_importer;

-- The collectors index the records beside the files of Bronze: a line once written changes only in whether its answers are
-- counted, and what each item last said is made from the lines.
GRANT USAGE ON SCHEMA collect TO foundation_api, foundation_reader;
GRANT SELECT, INSERT, UPDATE (counted) ON TABLE collect.received TO foundation_api;
GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE collect.known TO foundation_api;
GRANT SELECT ON TABLE collect.landed TO foundation_api;
GRANT SELECT, INSERT ON TABLE collect.zip TO foundation_api;
-- What the ledgers held before, until they go.
GRANT SELECT, INSERT ON TABLE collect.seen TO foundation_api;
GRANT SELECT ON TABLE collect.seen_in_bronze TO foundation_api;
GRANT SELECT ON TABLE catalog.source_catalog, catalog.bronze_object, catalog.bronze_object_version TO foundation_api;
-- The loads read which files landed and what a zip holds.
GRANT SELECT ON TABLE collect.received, collect.landed, collect.zip TO foundation_reader;

-- The members' and the listings' schemas are their services'. A lane that writes there has its own login
-- (infra/aws-base/foundation-runtime-grants-aws.sql), and no other reaches them.
COMMIT;
