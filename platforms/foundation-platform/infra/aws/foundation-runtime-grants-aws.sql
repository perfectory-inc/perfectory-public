-- What the AWS ledger's publisher role writes beyond the runtime role.
--
-- The shared grants file (infra/compose/grant-foundation-runtime.sql) takes the revision ledgers' writes from the
-- runtime role foundation_api, which every run on AWS and, once the staff plane moves, foundation-api connect as.
-- The tile bakes insert a publication revision with each new release, and the ledger import moves the tile
-- publication ledger's revisions: both connect as foundation_publisher (foundation-bootstrap.sql: a member of the
-- runtime role, inheriting its rights), which alone gets the INSERT. The revisions' trigger
-- (publication_revision_publisher_only) still refuses every UPDATE and DELETE and an INSERT outside a publisher
-- transaction.
--
-- AWS only: the migrate task's grants step runs it after the shared file; the host never does.
GRANT INSERT ON TABLE catalog.publication_revision TO foundation_publisher;

-- The console's run-now requests on AWS: the code location's sensor
-- operator_run_now reads the ledger's rows as foundation_operator_requests, which may read that one table and nothing else.
-- A run-now row starts a lane job, so only the staff task's role may insert one: every lane run connects as the runtime
-- role. The shared file grants the runtime role the INSERT (the data host's foundation-api is that role); here it is
-- the staff role's alone, which reads and writes the rest through its membership of the runtime role.
REVOKE INSERT ON TABLE catalog.operator_action FROM foundation_api;
GRANT INSERT ON TABLE catalog.operator_action TO foundation_staff;
GRANT USAGE ON SCHEMA catalog TO foundation_operator_requests;
GRANT SELECT ON TABLE catalog.operator_action TO foundation_operator_requests;
-- The same role is the code server's observer of the listing store (contract collect.observed_sources listing_store): it
-- executes the function that gives the store's head, and reads no listing.
GRANT USAGE ON SCHEMA listing TO foundation_operator_requests;
GRANT EXECUTE ON FUNCTION listing.listing_version_head() TO foundation_operator_requests;

-- The listing service connects as its own role: it reads the listing store, and appends a
-- version with its outbox event and never rewrites one. Each write is one audit event of
-- source listing in the write's own transaction (§7), written to the listing service's own listing.audit_event through
-- its door listing.audit (listing.audit_writer names this role that source's writer); the audit importer chains it.
GRANT USAGE ON SCHEMA listing TO foundation_listing;
GRANT SELECT ON TABLE listing.listing_version, listing.listing_current TO foundation_listing;
-- Why review rejected a listing, for its owner: the reviewer's reason, read from its own audit events through this view.
GRANT SELECT ON TABLE listing.rejection_reason TO foundation_listing;
GRANT INSERT ON TABLE listing.listing_version, listing.outbox_event TO foundation_listing;
-- Its events were the catalog's outbox's until the listing service had its own: what it held there goes.
REVOKE INSERT ON TABLE catalog.outbox_event FROM foundation_listing, foundation_listing_eraser;
REVOKE USAGE ON SCHEMA catalog FROM foundation_listing, foundation_listing_eraser;
GRANT EXECUTE ON FUNCTION
    listing.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid)
    TO foundation_listing;

-- The member service reads a member, an office and a membership, and an office's name and standing from its copy of
-- the broker roster (config/member.contract.json x-member.roster), which the roster lane loads into the schema member.
-- It signs a member up, records a membership, keeps an interest and a notification and marks one read
-- by adding rows and versions, keeps a terms draft's revisions and decisions, publishes an approved version and records
-- a consent or a withdrawal the same way, and never rewrites one (the terms tables' triggers refuse it besides).
GRANT USAGE ON SCHEMA member TO foundation_member;
GRANT SELECT ON ALL TABLES IN SCHEMA member TO foundation_member;
GRANT INSERT ON TABLE member.member, member.member_version, member.contact_version, member.brokerage,
    member.brokerage_membership_version, member.interest_version, member.notification, member.notification_read,
    member.consent_terms, member.consent_terms_draft, member.consent_terms_decision, member.consent,
    member.brokerage_claim_failure TO foundation_member;
-- A verified sign-up keeps the HMAC of the person's CI with the new member (one person, one member).
GRANT INSERT ON TABLE member.identity_verification TO foundation_member;
REVOKE USAGE ON SCHEMA catalog FROM foundation_member;
-- A listing's owner and what review made of it, from the listing service's version events alone (never the listing
-- store): it tells the owner of an approval, a rejection and an interest taken.
GRANT USAGE ON SCHEMA listing TO foundation_member;
GRANT SELECT ON TABLE listing.listing_version_event TO foundation_member;
-- Its read audit: one event per answer that returns a person's values, written to its own
-- member.audit_event through member.audit as source member (member.audit_writer names this role its writer), in the
-- read's own transaction; the audit importer chains it.
GRANT EXECUTE ON FUNCTION
    member.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid)
    TO foundation_member;

-- The erasure run (config/privacy-retention.contract.json, kinds member_contact and member_activity) is the only role that
-- deletes in the schema member: it reads who left and deletes a left member's contact, interests, notifications and their
-- read marks, brokerage memberships and refused office claims (the member API's `erase`). It reads those tables because a DELETE's WHERE does.
-- The erasure ledger, not the database, says who left: a member a restore took back gets its leaving version again,
-- with one audit event of source erasure (member.leave) in the same transaction.
GRANT USAGE ON SCHEMA member TO foundation_member_erase;
GRANT SELECT ON TABLE member.member TO foundation_member_erase;
GRANT SELECT, INSERT ON TABLE member.member_version TO foundation_member_erase;
GRANT SELECT, DELETE ON TABLE member.contact_version, member.interest_version, member.notification,
    member.notification_read, member.brokerage_membership_version, member.identity_verification,
    member.brokerage_claim_failure TO foundation_member_erase;
-- Before it deletes a verification it keeps the HMAC apart for the rejoin check (rejoin_check).
GRANT SELECT, INSERT, DELETE ON TABLE member.left_identity TO foundation_member_erase;
-- A leaving member's consents go once the leaving is older than consent_record's days.
GRANT SELECT, DELETE ON TABLE member.consent TO foundation_member_erase;
GRANT EXECUTE ON FUNCTION
    member.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid)
    TO foundation_member_erase;

-- The old Gongzzang members' import (config/gongzzang-member-import.contract.json, one-off): it makes a member, its
-- version, contact and CI HMAC for each old member it maps, records which member it made, and on a
-- later run appends what changed or a leaving. It only adds rows, and a trigger holds it to the members it made
-- (member.import_writes_only_its_members); one audit event of source member_import a member it made or changed.
GRANT USAGE ON SCHEMA member TO foundation_member_import;
GRANT SELECT ON TABLE member.member_current, member.contact_current TO foundation_member_import;
GRANT SELECT, INSERT ON TABLE member.member, member.member_version, member.contact_version,
    member.identity_verification, member.gongzzang_import TO foundation_member_import;
GRANT EXECUTE ON FUNCTION
    member.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid)
    TO foundation_member_import;

-- The listing side of erasure (config/privacy-retention.contract.json listing_advertisement): the listing API's
-- erase-owner closes a leaving owner's listings with a version, its outbox event and one audit event of source erasure
-- (listing.erase). Deleting a closed listing once its period ends comes with its own narrow function, not a DELETE:
-- listing.photos_past_retention names its photos for the erasure run to delete first, then
-- listing.listings_past_retention deletes its versions and their outbox events.
GRANT USAGE ON SCHEMA listing TO foundation_listing_eraser;
GRANT SELECT ON TABLE listing.listing_current TO foundation_listing_eraser;
GRANT SELECT, INSERT ON TABLE listing.listing_version TO foundation_listing_eraser;
GRANT INSERT ON TABLE listing.outbox_event TO foundation_listing_eraser;
GRANT EXECUTE ON FUNCTION listing.photos_past_retention(integer), listing.listings_past_retention(integer)
    TO foundation_listing_eraser;
GRANT EXECUTE ON FUNCTION
    listing.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid)
    TO foundation_listing_eraser;

-- The monthly restore check logs in to the restored copy as the instance's master login and reads the canary member's
-- sealed contact through member.canary_contact() (SECURITY DEFINER, the canary's row alone), nothing else of the store.
GRANT USAGE ON SCHEMA member TO platform_admin;
GRANT EXECUTE ON FUNCTION member.canary_contact() TO platform_admin;

-- The services write their audit events to their own schema (listing.audit_event, member.audit_event) and hold no door
-- to the chain: what they held there goes. The audit importer, the chain's consumer, reads their rows and marks each
-- chained in the statement that appends it through audit.append (import-audit-events); it changes nothing else there.
REVOKE EXECUTE ON FUNCTION
    audit.append(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid)
    FROM foundation_listing, foundation_listing_eraser, foundation_member, foundation_member_erase,
         foundation_member_import;
REVOKE USAGE ON SCHEMA audit FROM foundation_listing, foundation_listing_eraser, foundation_member,
    foundation_member_erase, foundation_member_import;
GRANT USAGE ON SCHEMA listing TO foundation_audit_importer;
GRANT SELECT, UPDATE (chained_at) ON TABLE listing.audit_event TO foundation_audit_importer;
GRANT USAGE ON SCHEMA member TO foundation_audit_importer;
GRANT SELECT, UPDATE (chained_at) ON TABLE member.audit_event TO foundation_audit_importer;

-- The broker roster is the member service's copy (config/member.contract.json x-member.roster), loaded by the roster
-- lane, which runs as the runtime role: it reads the current rows, retires a changed office's and appends the new.
GRANT USAGE ON SCHEMA member TO foundation_api;
GRANT SELECT, INSERT, UPDATE ON TABLE member.real_estate_broker_office, member.real_estate_broker_member,
    member.real_estate_broker_lookup_load TO foundation_api;
GRANT USAGE ON SEQUENCE member.real_estate_broker_lookup_load_id_seq TO foundation_api;
-- What it held on them as catalog tables, beyond that, goes.
REVOKE DELETE, TRUNCATE, REFERENCES, TRIGGER ON TABLE member.real_estate_broker_office,
    member.real_estate_broker_member, member.real_estate_broker_lookup_load FROM foundation_api;
