\set ON_ERROR_STOP on

REVOKE ALL ON SCHEMA public FROM foundation_api;

-- The one exception to the revoke above: `/readyz` compares the migration ledger against the
-- list the binary shipped with, because for six weeks the database held 4 of 33 migrations
-- while readiness asked only `SELECT 1` and kept passing. Reading the ledger
-- needs USAGE on the schema that holds it plus SELECT on that one table — nothing else in
-- `public` is granted, and USAGE alone opens no other table. Without this, the probe reports
-- `unknown` and `/readyz` refuses.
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

-- The operator ledger is append-only by grant as well as by trigger. The blanket grant above gave `foundation_api` UPDATE and DELETE on it, and only the
-- trigger stood in the way; the table owner can disable a trigger. The API only ever inserts a
-- request (`PgOperatorActionLedger::record`); nothing in the tree fills `consumed_at` yet
-- (2026-11-19), and the door that does will get a column grant on `consumed_at, outcome` alone.
REVOKE UPDATE, DELETE, TRUNCATE ON TABLE catalog.operator_action FROM foundation_api;
-- The console's data status is the judge's to write (infra/aws/foundation-runtime-grants-aws.sql); the API reads it.
REVOKE INSERT, UPDATE, DELETE, TRUNCATE ON TABLE catalog.data_status FROM foundation_api;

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
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid),
    audit.advance_cursor(text, text, text)
    TO foundation_api, foundation_audit_importer;
-- The hourly digest is made and witnessed by the importer role only.
GRANT EXECUTE ON FUNCTION audit.make_digest(), audit.witness_digest(bigint, jsonb) TO foundation_audit_importer;

-- The collectors append what a source gave and read it back; the table's own trigger refuses the rest.
GRANT USAGE ON SCHEMA collect TO foundation_api;
GRANT SELECT, INSERT ON TABLE collect.seen TO foundation_api;
GRANT SELECT ON TABLE collect.seen_in_bronze TO foundation_api;

-- The listings: a version is never rewritten or removed, so the runtime role may read and
-- append only. The listing service gets a role of its own on this schema alone when it is deployed.
GRANT USAGE ON SCHEMA listing TO foundation_api;
GRANT SELECT, INSERT ON TABLE listing.listing_version TO foundation_api;
GRANT SELECT ON TABLE listing.listing_current TO foundation_api;
-- The listing service's own outbox: the relay leases and marks its rows, and the listing version load reads them.
GRANT SELECT, UPDATE ON TABLE listing.outbox_event TO foundation_api;
-- The broker roster is the member service's copy, loaded by the roster
-- lane, which runs as the runtime role: it reads the current rows, retires a changed office's and appends the new.
GRANT USAGE ON SCHEMA member TO foundation_api;
-- The old listings' import reads what the public sees of one, which asks who may act.
GRANT SELECT (member_id) ON TABLE member.acting_member TO foundation_api;
GRANT SELECT (brokerage_id) ON TABLE member.acting_brokerage TO foundation_api;
GRANT SELECT, INSERT, UPDATE ON TABLE member.real_estate_broker_office, member.real_estate_broker_member,
    member.real_estate_broker_lookup_load TO foundation_api;
GRANT USAGE ON SEQUENCE member.real_estate_broker_lookup_load_id_seq TO foundation_api;
-- A file that leaves out much of a district at once is noted, and closes none of its offices.
GRANT SELECT, INSERT ON TABLE member.roster_gap TO foundation_api;
-- Each roster run first places the addresses that wait for a place with the same resolver, a business claim's and a
-- title deed's: it reads the address alone and writes where it is once. The member service decides by it.
GRANT SELECT (claim_id, address, recorded_at, placed_at), UPDATE (pnu, place_id, unresolved_reason, placed_at)
    ON TABLE member.claim TO foundation_api;
GRANT SELECT (reading_id, address, recorded_at, placed_at), UPDATE (pnu, place_id, unresolved_reason, placed_at)
    ON TABLE member.document_reading TO foundation_api;
-- The listing outbox's relay, foundation-api's background task (listing_relay.rs; on AWS the staff role, a member of
-- this role), delivers the listing service's version events to the member service's inbox, once by event id: it adds
-- rows and reads none. Its report decision events go to member.listing_report_event the same way.
GRANT INSERT ON TABLE member.listing_event, member.listing_report_event TO foundation_api;
-- What it held on them as catalog tables, beyond that, goes.
REVOKE DELETE, TRUNCATE, REFERENCES, TRIGGER ON TABLE member.real_estate_broker_office,
    member.real_estate_broker_member, member.real_estate_broker_lookup_load FROM foundation_api;
