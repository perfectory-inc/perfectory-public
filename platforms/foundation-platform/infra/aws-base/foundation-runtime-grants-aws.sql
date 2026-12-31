-- What the AWS ledger's publisher role writes beyond the runtime role.
--
-- The shared grants file (infra/compose/grant-foundation-runtime.sql) takes the revision ledgers' writes from the
-- runtime role foundation_api, which every run on AWS and, once the staff plane moves, foundation-api connect as.
-- The tile bakes insert a publication revision with each new release: they connect as foundation_publisher
-- (foundation-bootstrap.sql: a member of the runtime role, inheriting its rights), which alone gets the INSERT. The revisions' trigger
-- (publication_revision_publisher_only) still refuses every UPDATE and DELETE and an INSERT outside a publisher
-- transaction.
--
-- AWS only: the migrate task's grants step runs it after the shared file; the host never does.

-- What a login holds on the members' and the listings' rows is what this file says, and no more. One transaction, so a
-- running service is never without its rights.
BEGIN;
REVOKE ALL ON ALL TABLES IN SCHEMA member, listing FROM foundation_api, foundation_audit_importer,
    foundation_broker_roster, foundation_listing, foundation_listing_eraser, foundation_listing_holder,
    foundation_listing_import, foundation_member, foundation_member_erase, foundation_member_import,
    foundation_operator_requests, foundation_publisher, foundation_reader, foundation_staff;
REVOKE ALL ON ALL SEQUENCES IN SCHEMA member, listing FROM foundation_api, foundation_audit_importer,
    foundation_broker_roster, foundation_listing, foundation_listing_eraser, foundation_listing_holder,
    foundation_listing_import, foundation_member, foundation_member_erase, foundation_member_import,
    foundation_operator_requests, foundation_publisher, foundation_reader, foundation_staff;
REVOKE ALL ON SCHEMA member, listing FROM foundation_api;

GRANT INSERT ON TABLE catalog.publication_revision TO foundation_publisher;

-- The console's run-now requests on AWS: the code location's sensor
-- operator_run_now reads the ledger's rows as foundation_operator_requests, which may read that one table of the ledger's.
-- A run-now row starts a lane job, so only the staff task's role may insert one: every lane run connects as the runtime
-- role. The shared file grants the runtime role the INSERT (the data host's foundation-api is that role); here it is
-- the staff role's alone, which reads and writes the rest through its membership of the runtime role.
REVOKE INSERT ON TABLE catalog.operator_action FROM foundation_api;
GRANT INSERT ON TABLE catalog.operator_action TO foundation_staff;
GRANT USAGE ON SCHEMA catalog TO foundation_operator_requests;
GRANT SELECT ON TABLE catalog.operator_action TO foundation_operator_requests;
-- And writes the one row it judges once a minute, the console's data status (alerts.py, data_status.py).
GRANT SELECT, INSERT, UPDATE ON TABLE catalog.data_status TO foundation_operator_requests;
-- The same role is the code server's observer of the listing store (contract collect.observed_sources listing_store): it
-- executes the function that gives the store's head, and reads no listing.
GRANT USAGE ON SCHEMA listing TO foundation_operator_requests;
GRANT EXECUTE ON FUNCTION listing.listing_version_head() TO foundation_operator_requests;
-- And of the addresses members gave (collect.observed_sources business_claims): their head, no address.
GRANT USAGE ON SCHEMA member TO foundation_operator_requests;
GRANT EXECUTE ON FUNCTION member.address_head(), member.staff_waiting_counts(jsonb) TO foundation_operator_requests;

-- The listing service connects as its own role: it appends a version and never rewrites one, and keeps the one row that
-- says what the listing is now. Each write is one audit event of source listing in the write's own transaction (§7),
-- written to the platform's one log through audit.append (below).
GRANT USAGE ON SCHEMA listing TO foundation_listing;
GRANT SELECT, INSERT ON TABLE listing.listing_version TO foundation_listing;
GRANT SELECT, INSERT, UPDATE ON TABLE listing.listing TO foundation_listing;
-- What staff wrote as they decided on it, appended with their version; and why review rejected it, for its owner.
GRANT SELECT, INSERT ON TABLE listing.staff_act TO foundation_listing;
GRANT SELECT ON TABLE listing.rejection TO foundation_listing;
-- What the release before this one asks for both.
GRANT SELECT ON TABLE listing.rejection_reason, listing.restriction_reason TO foundation_listing;
-- That staff took it down, and why.
GRANT SELECT ON TABLE listing.removed TO foundation_listing;
-- For a reviewer: each time staff did, and gave it back.
GRANT SELECT ON TABLE listing.removal_record TO foundation_listing;
-- A member's report of a listing and a reviewer's one decision on it, appended and never rewritten (x-listing.report).
-- One staff took back is one more row.
GRANT SELECT, INSERT ON TABLE listing.listing_report, listing.listing_report_decision, listing.listing_report_undone TO foundation_listing;
GRANT SELECT ON TABLE listing.posting_restriction TO foundation_listing;
-- The contract under which the platform's brokerage sells an owner's listing, only added to, and what is read of it.
GRANT SELECT, INSERT ON TABLE listing.entrustment TO foundation_listing;
GRANT SELECT ON TABLE listing.entrusted, listing.entrusted_by TO foundation_listing;
-- Who a caller is and whether they may act, whose place an office or a business is, and which of those are open: asked
-- at each request, by id. No name, contact or registration number.
GRANT USAGE ON SCHEMA member TO foundation_listing;
GRANT SELECT (zitadel_sub, member_id, standing) ON TABLE member.signed_in TO foundation_listing;
-- Of the row itself, how one member stands for a reviewer; and what the release before this one asks a sign-in by.
GRANT SELECT (member_id, zitadel_sub, version, left_at, suspended_until) ON TABLE member.member TO foundation_listing;
GRANT SELECT (member_id) ON TABLE member.acting_member TO foundation_listing;
GRANT SELECT (organization_id, member_id, kind, role, joined_at) ON TABLE member.membership_current TO foundation_listing;
GRANT SELECT (organization_id) ON TABLE member.organization_open TO foundation_listing;
GRANT SELECT (organization_id, standing) ON TABLE member.organization_standing TO foundation_listing;
-- Whom a listing was sent to for their request, or whose brokerage may send it.
GRANT SELECT (member_id, listing_id) ON TABLE member.shown_listing TO foundation_listing;
-- Which request has the brokerage sell a listing now.
GRANT SELECT ON TABLE member.may_entrust TO foundation_listing;
-- What an office proposes for a buyer it was told of: whether that lead is its own and open, and which office is the
-- brokerage that tells them. Not whose the lead is.
GRANT SELECT, INSERT ON TABLE listing.proposal TO foundation_listing;
GRANT SELECT ON TABLE member.office_lead TO foundation_listing;
GRANT SELECT (organization_id) ON TABLE member.deal_brokerage TO foundation_listing;
-- That a listing is offered still, as its lister said, and what the buyers whom the brokerage's agent spoke with look for:
-- not who they are.
GRANT INSERT ON TABLE listing.validity_answer TO foundation_listing;
GRANT SELECT ON TABLE member.buyer_wants TO foundation_listing;
-- The photo uploads a member asked for, counted over a day (x-listing.photo_upload), and the photo each became: never one
-- the erasure run is deleting.
GRANT SELECT, INSERT ON TABLE listing.photo_upload TO foundation_listing;
GRANT UPDATE (photo) ON TABLE listing.photo_upload TO foundation_listing;
GRANT SELECT ON TABLE listing.photo_to_delete TO foundation_listing;
-- What it held in the catalog goes.
REVOKE USAGE ON SCHEMA catalog FROM foundation_listing, foundation_listing_eraser;
-- The door of the release before this one.
GRANT EXECUTE ON FUNCTION
    listing.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid)
    TO foundation_listing;

-- The member service reads a member, an office and a membership, and an office's name and standing from its copy of
-- the broker roster (its _office and _member), which the roster lane loads into the schema member.
-- It signs a member up, records a membership, keeps an interest and a notification
-- by adding rows and versions, keeps a terms draft's revisions and decisions, publishes an approved version and records
-- a consent or a withdrawal the same way, and never rewrites one (the terms tables' triggers refuse it besides). What it
-- does write again is named by column: how a claim stands (each move is a row of claim_decision), when a paper's file
-- was stored, when a notification was read, and a reading's start and finish.
GRANT USAGE ON SCHEMA member TO foundation_member;
GRANT SELECT ON ALL TABLES IN SCHEMA member TO foundation_member;
GRANT INSERT ON TABLE member.member, member.member_version, member.contact_version, member.organization,
    member.membership_version, member.interest_version, member.notification,
    member.consent_terms, member.consent_terms_draft, member.consent_terms_decision, member.consent,
    member.refused_attempt TO foundation_member;
-- A business's workplaces, what the tax office says of each, and the corporation's number it confirmed.
GRANT INSERT ON TABLE member.workplace, member.workplace_standing TO foundation_member;
GRANT UPDATE (corporate_registration_number) ON TABLE member.organization TO foundation_member;
-- A member's claim to an organization and each of its moves. What is written in one the tax office has not answered for is
-- written anew: as its member puts it right, and as the tax office then has it.
GRANT INSERT ON TABLE member.claim, member.claim_decision TO foundation_member;
GRANT UPDATE (state, state_reason, organization_id, power_of_attorney_id, seal_certificate_id, certificate_id, opened_on,
    trade_name, address, address_unit, sector, item, corporate_registration_number, representative_name, unconfirmed,
    pnu, place_id, unresolved_reason, placed_at, ask_again_at) ON TABLE member.claim TO foundation_member;
-- A member's papers, and each time one was read or painted.
GRANT INSERT ON TABLE member.document, member.document_reading TO foundation_member;
GRANT UPDATE (stored_at) ON TABLE member.document TO foundation_member;
GRANT UPDATE (started_at, finished_at, pages, unread_fields, unread_reason, waits_for, rules, held, read_values, address)
    ON TABLE member.document_reading TO foundation_member;
-- What a member said of a paper as they handed it in.
GRANT INSERT ON TABLE member.paper_statement TO foundation_member;
-- An office's invite codes, a version each time its representative remakes one.
GRANT INSERT ON TABLE member.invite TO foundation_member;
-- Staff's suspension of a member and its lifting, a version each.
GRANT INSERT ON TABLE member.member_suspension TO foundation_member;
-- The listing a paper is for, and each look staff took at it.
GRANT INSERT ON TABLE member.listing_document, member.listing_document_look TO foundation_member;
-- A verified sign-up keeps the HMAC of the person's CI with the new member (one person, one member), and each
-- verification everything it gave, sealed.
GRANT INSERT ON TABLE member.identity_verification, member.identity_record TO foundation_member;
-- When an account signed in or out.
GRANT INSERT ON TABLE member.access_record TO foundation_member;
-- A pass that opens a member's news once, within a minute: used, it is gone.
GRANT INSERT, DELETE ON TABLE member.stream_pass TO foundation_member;
-- How many wrong passwords came in the last minute and the last day, and when someone last came in by a browser.
GRANT INSERT, UPDATE (minute_from, in_minute, day_from, in_day, came_in_at) ON TABLE member.password_try TO foundation_member;
-- When a member last set a password.
GRANT UPDATE (password_set_at) ON TABLE member.member TO foundation_member;
-- When a member read a notification.
GRANT UPDATE (read_at) ON TABLE member.notification TO foundation_member;
-- A member's request for help buying as it stands now, each of its steps, and the listings sent for it.
GRANT INSERT ON TABLE member.deal_request, member.deal_request_step, member.deal_offer TO foundation_member;
GRANT UPDATE (version, purpose, conditions, listing_id, status, end_reason, assigned_to, next_contact_on, settle_on, worked_at, ended_at,
    notice_version, terms_id, confirmed_on, asked_at, lapses_on) ON TABLE member.deal_request TO foundation_member;
GRANT UPDATE (sent, sent_at, seen_at, answer, answered_at, by_member) ON TABLE member.deal_offer TO foundation_member;
-- Where each office works, a version each time it says so, and which offices an agent told of a request.
GRANT INSERT ON TABLE member.activity_area_version, member.deal_lead TO foundation_member;
-- For which listings an agent was given the owner's number, and which businesses want no more from the brokerage.
GRANT INSERT ON TABLE member.seller_look, member.brokerage_refusal TO foundation_member;
-- A conversation as it stands now, its messages, which are only added to, and what a member is called in one.
GRANT INSERT ON TABLE member.conversation, member.conversation_message, member.alias TO foundation_member;
GRANT UPDATE (holder_organization_id, seeker_organization_id, last_number, seeker_read, holder_read, closed_by, blocked_by_seeker,
    blocked_by_holder, stirred_at, rung_at) ON TABLE member.conversation TO foundation_member;
GRANT UPDATE (name) ON TABLE member.alias TO foundation_member;
-- What a member or an agent often writes in one, a list each changes whole.
GRANT INSERT ON TABLE member.saved_reply, member.staff_saved_reply TO foundation_member;
GRANT UPDATE (texts) ON TABLE member.saved_reply, member.staff_saved_reply TO foundation_member;
-- The photos of a conversation, each said once to be of the message it was sent with.
GRANT INSERT ON TABLE member.conversation_photo TO foundation_member;
GRANT UPDATE (message_id, place) ON TABLE member.conversation_photo TO foundation_member;
-- When who wrote a message took it back, a member's report of one they received, and staff's decision on it.
GRANT UPDATE (unsent_at) ON TABLE member.conversation_message TO foundation_member;
GRANT INSERT ON TABLE member.conversation_report, member.conversation_report_memo, member.conversation_report_decision TO foundation_member;
-- When the two sides of a conversation are to meet, and how that stands.
GRANT INSERT ON TABLE member.conversation_visit TO foundation_member;
GRANT UPDATE (state, agreed_at, told_day_at, told_hour_at) ON TABLE member.conversation_visit TO foundation_member;
-- A synthetic member's mark (identity.synthetic_members), made with the member at its first look.
GRANT INSERT ON TABLE member.synthetic_member TO foundation_member;
REVOKE USAGE ON SCHEMA catalog FROM foundation_member;
-- Whose a listing is, what a review said of it, what a decision on a report did, what may be sent to a member who asked for
-- help buying, whom a member may write to about one, what a conversation says of one, whose number an agent may be given for one, and
-- which its owner takes no brokerage for, who has been in charge of one, who may have one sold, which the brokerage has,
-- until when, and has no more, which offices proposed, which are asked whether they stand, which staff took down or brought back, and which restriction they lifted: sixteen views the listing schema makes for it, and no listing itself.
GRANT USAGE ON SCHEMA listing TO foundation_member, foundation_member_erase;
GRANT SELECT ON TABLE listing.listing_of, listing.review_news, listing.report_news, listing.offer,
    listing.contactable, listing.spoken_of, listing.seller_to_call, listing.direct_only,
    listing.put_in_charge, listing.to_entrust, listing.entrusted, listing.entrust_news,
    listing.proposed, listing.validity_news, listing.removal_news, listing.lifted_news TO foundation_member;
GRANT UPDATE (read_to, read_at) ON TABLE member.listing_news TO foundation_member;
GRANT SELECT ON TABLE listing.listing_of TO foundation_member_erase;
-- Its read audit: one event per answer that returns a person's values, written to the platform's one log through
-- audit.append (below) as source member, in the read's own transaction. It reads no row there: it asks how many members
-- a staff member saw, and when it set a member's password.
GRANT EXECUTE ON FUNCTION member.seen_by_staff(text), member.passwords_set(timestamptz),
    member.staff_waiting_counts(jsonb) TO foundation_member;
-- Which mails to the inquiry address staff are done with.
GRANT INSERT ON TABLE member.inquiry_done TO foundation_member;
-- The door of the release before this one.
GRANT EXECUTE ON FUNCTION
    member.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid)
    TO foundation_member;

-- The erasure run (config/privacy-retention.contract.json, kinds member_contact and member_activity) is the only role that
-- deletes in the schema member: it reads who left and deletes a left member's contact, interests, notifications,
-- places in organizations, claims, papers and refused attempts (the member API's `erase`). It reads those
-- tables because a DELETE's WHERE does. A place now, a claim's moves and a paper's readings go with what they are of.
-- The erasure ledger, not the database, says who left: a member a restore took back gets its leaving version again,
-- with one audit event of source erasure (member.leave) in the same transaction, and their requests for help buying end.
GRANT USAGE ON SCHEMA member TO foundation_member_erase;
GRANT SELECT ON TABLE member.member TO foundation_member_erase;
GRANT SELECT, INSERT ON TABLE member.member_version TO foundation_member_erase;
GRANT SELECT, DELETE ON TABLE member.contact_version, member.interest_version, member.notification,
    member.membership_version, member.identity_verification, member.refused_attempt,
    member.claim, member.document, member.listing_document,
    member.member_suspension, member.gongzzang_import, member.deal_request, member.conversation_message, member.alias,
    member.paper_statement, member.access_record, member.conversation_photo, member.conversation_report,
    member.conversation_report_memo, member.saved_reply, member.conversation, member.password_try, member.inquiry_done
    TO foundation_member_erase;
GRANT UPDATE (version, status, end_reason, ended_at) ON TABLE member.deal_request TO foundation_member_erase;
-- Which reports of a message taken back wait for staff.
GRANT SELECT ON TABLE member.conversation_report_decision TO foundation_member_erase;
GRANT INSERT ON TABLE member.deal_request_step TO foundation_member_erase;
-- It finds the papers nobody needs any more: when staff decided their claim, and which staff were to paint.
GRANT SELECT ON TABLE member.claim_decision, member.document_reading TO foundation_member_erase;
-- Before it deletes a verification it keeps the HMAC apart for the rejoin check (rejoin_check).
GRANT SELECT, INSERT, DELETE ON TABLE member.left_identity TO foundation_member_erase;
-- A leaving member's consents go once the leaving is older than consent_record's days.
GRANT SELECT, DELETE ON TABLE member.consent TO foundation_member_erase;
GRANT EXECUTE ON FUNCTION
    member.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid)
    TO foundation_member_erase;

-- The old Gongzzang members' import (config/gongzzang-member-import.contract.json, one-off): it makes a member, its
-- version, contact, CI HMAC and sealed verification for each old member it maps, records which member it made, and on a
-- later run appends what changed or a leaving. It only adds rows, but that a leaving ends the member's requests for help
-- buying, and a trigger holds it to the members it made (member.import_writes_only_its_members); one audit event of source member_import a member it made or changed.
GRANT USAGE ON SCHEMA member TO foundation_member_import;
GRANT SELECT ON TABLE member.contact TO foundation_member_import;
-- What the release before this one asks.
GRANT SELECT ON TABLE member.member_current, member.contact_current TO foundation_member_import;
GRANT SELECT, INSERT ON TABLE member.member, member.member_version, member.contact_version,
    member.identity_verification, member.identity_record, member.gongzzang_import TO foundation_member_import;
GRANT SELECT, UPDATE (version, status, end_reason, ended_at) ON TABLE member.deal_request TO foundation_member_import;
GRANT INSERT ON TABLE member.deal_request_step TO foundation_member_import;
-- With them, their offices (owner 2026-12-21: no verifying again): it reads the roster to find a broker at the old
-- office's registration number, and adds the office and an active membership version of a member it made
-- (verified_through import); the same trigger holds it to those members.
GRANT SELECT ON TABLE member.real_estate_broker_member, member.real_estate_broker_office,
    member.membership_current TO foundation_member_import;
GRANT SELECT, INSERT ON TABLE member.organization, member.workplace, member.membership_version TO foundation_member_import;
GRANT UPDATE (corporate_registration_number) ON TABLE member.organization TO foundation_member_import;
-- With them, their old document photos (owner 2026-12-21), kept beside their key; the same trigger holds it to them.
GRANT SELECT, INSERT ON TABLE member.document, member.document_reading TO foundation_member_import;
-- With them, the old listings' owners: whether an office or business stopped is asked of the member schema's own views, and
-- the one function writes the owner of a listing no one holds. It reads and writes no listing table.
GRANT SELECT ON TABLE member.organization_standing, member.organization_open TO foundation_member_import;
GRANT USAGE ON SCHEMA listing TO foundation_member_import;
GRANT EXECUTE ON FUNCTION listing.old_listing_gets_its_owner(uuid, uuid, uuid, uuid) TO foundation_member_import;
GRANT EXECUTE ON FUNCTION
    member.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid)
    TO foundation_member_import;

-- The listing side of erasure (config/privacy-retention.contract.json listing_advertisement): the listing API's
-- erase-owner ends a leaving owner's listings, or lets their office have its own, with a version and one audit event of
-- source erasure (listing.erase, listing.hand_over); the version's trigger holds it to those. Deleting a listing that
-- closed, or was left half-written, once its period ends comes with its own narrow function, not a DELETE:
-- listing.listings_past_retention, with its versions. A report leaves once its own period (dispute_record) ends through
-- listing.listing_reports_past_retention. A leaving member's photo uploads, anyone's that came to no photo in its day and
-- anyone's older than a listing is written for leave through listing.photo_uploads_let_go. The photos that left with
-- either are in listing.photo_leaving, for the erasure run to delete those that no upload or version names any more
-- (listing.photo_to_delete), and then their rows.
GRANT USAGE ON SCHEMA listing TO foundation_listing_eraser;
GRANT SELECT, INSERT ON TABLE listing.listing_version TO foundation_listing_eraser;
GRANT SELECT, UPDATE ON TABLE listing.listing TO foundation_listing_eraser;
-- It names the photos the public sees (erase-owner --shown-photos), by the listing service's own rule.
GRANT USAGE ON SCHEMA member TO foundation_listing_eraser;
GRANT SELECT (member_id) ON TABLE member.acting_member TO foundation_listing_eraser;
GRANT SELECT (organization_id) ON TABLE member.organization_open TO foundation_listing_eraser;
GRANT EXECUTE ON FUNCTION listing.listings_past_retention(integer), listing.photo_uploads_let_go(uuid[], integer),
    listing.listing_reports_past_retention(integer) TO foundation_listing_eraser;
GRANT SELECT, DELETE ON TABLE listing.photo_leaving TO foundation_listing_eraser;
GRANT SELECT ON TABLE listing.photo_to_delete TO foundation_listing_eraser;
-- The release before calls these; they go once none does.
GRANT EXECUTE ON FUNCTION listing.photos_past_retention(integer), listing.photos_of_no_listing(uuid[]),
    listing.photo_uploads_ended(uuid[]) TO foundation_listing_eraser;
GRANT EXECUTE ON FUNCTION
    listing.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid)
    TO foundation_listing_eraser;

-- The daily standing run's listing side: wind-up gives the listings whose contract with the brokerage is over back to who
-- answers for them, and ends those of an office or business that is over, with a version and one audit event of source
-- standing each (listing.release, listing.wind_up); the version's trigger holds it to that.
GRANT USAGE ON SCHEMA listing TO foundation_listing_holder;
GRANT SELECT, INSERT ON TABLE listing.listing_version TO foundation_listing_holder;
GRANT SELECT, UPDATE ON TABLE listing.listing TO foundation_listing_holder;
GRANT USAGE ON SCHEMA member TO foundation_listing_holder;
GRANT SELECT ON TABLE member.organization_ending TO foundation_listing_holder;
GRANT SELECT (organization_id, member_id, kind, role, joined_at) ON TABLE member.membership_current TO foundation_listing_holder;
GRANT SELECT ON TABLE listing.entrusted TO foundation_listing_holder;
GRANT SELECT, INSERT ON TABLE listing.validity_notice TO foundation_listing_holder;
GRANT EXECUTE ON FUNCTION
    listing.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid)
    TO foundation_listing_holder;

-- The old Gongzzang listings' import (one-off: 옛 공짱 매물 이전 완료): a listing's version and the row that says what it is now.
GRANT USAGE ON SCHEMA listing TO foundation_listing_import;
GRANT SELECT, INSERT ON TABLE listing.listing_version TO foundation_listing_import;
GRANT SELECT, INSERT, UPDATE ON TABLE listing.listing TO foundation_listing_import;

-- The broker roster's load: it reads the current rows, retires a changed office's and appends the new, notes a district a
-- file leaves much of out, and says once where an address a claim or a paper gives is, reading the address alone.
GRANT USAGE ON SCHEMA member TO foundation_broker_roster;
GRANT SELECT, INSERT, UPDATE ON TABLE member.real_estate_broker_office, member.real_estate_broker_member,
    member.real_estate_broker_lookup_load TO foundation_broker_roster;
GRANT USAGE ON SEQUENCE member.real_estate_broker_lookup_load_id_seq TO foundation_broker_roster;
GRANT SELECT, INSERT ON TABLE member.roster_gap TO foundation_broker_roster;
-- Which places the registry found to be another, written whole each time.
GRANT SELECT, INSERT, DELETE ON TABLE member.place_redirect TO foundation_broker_roster;
GRANT SELECT (claim_id, address, recorded_at, placed_at), UPDATE (pnu, place_id, unresolved_reason, placed_at)
    ON TABLE member.claim TO foundation_broker_roster;
GRANT SELECT (reading_id, address, recorded_at, placed_at), UPDATE (pnu, place_id, unresolved_reason, placed_at)
    ON TABLE member.document_reading TO foundation_broker_roster;

-- The monthly restore check logs in to the restored copy as the instance's master login and reads the canary member's
-- sealed contact through member.canary_contact() (SECURITY DEFINER, the canary's row alone), nothing else of the store.
GRANT USAGE ON SCHEMA member TO platform_admin;
GRANT EXECUTE ON FUNCTION member.canary_contact() TO platform_admin;

-- The services write their audit events in the platform's one log, each as the source audit.source names its role the
-- writer of, and hold nothing else there: they read, change and remove no row.
GRANT USAGE ON SCHEMA audit TO foundation_listing, foundation_listing_eraser, foundation_listing_holder,
    foundation_member, foundation_member_erase, foundation_member_import;
GRANT EXECUTE ON FUNCTION
    audit.append(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
                 text, text, text, jsonb, jsonb, text, text, text, text, text, uuid, text)
    TO foundation_listing, foundation_listing_eraser, foundation_listing_holder, foundation_member,
       foundation_member_erase, foundation_member_import;
-- The importer takes in what the release before this one wrote to its own tables (listing.audit_event,
-- member.audit_event), and holds no right on them.
GRANT EXECUTE ON FUNCTION audit.chain_service_events(integer) TO foundation_audit_importer;

-- What a request sent again is told from: the shell of each service writes, reads and lets go of its rows.
GRANT USAGE ON SCHEMA service TO foundation_listing, foundation_member, foundation_staff;
GRANT SELECT, INSERT, UPDATE, DELETE ON TABLE service.answered TO foundation_listing, foundation_member, foundation_staff;
COMMIT;

-- Counts only, for the deploy's log (prod-check logs-query, contains "unfilled rows"): what the tables no code fills
-- hold, up to 1,000 each. Goes with those tables.
SELECT 'unfilled rows: ' || string_agg(format('%s=%s', c.oid::regclass, (xpath('/row/n/text()',
           query_to_xml(format('SELECT count(*) AS n FROM (SELECT 1 FROM %s LIMIT 1000) AS s', c.oid::regclass), false, true, '')))[1]),
           ' ' ORDER BY c.oid::regclass::text) AS counted
FROM pg_class c
WHERE c.relkind = 'r' AND (c.relnamespace::regnamespace::text = 'serving_postgis'
    OR c.relnamespace::regnamespace::text = 'catalog' AND c.relname IN (
        'administrative_boundary_revision', 'administrative_unit', 'administrative_unit_identifier',
        'administrative_unit_parent', 'administrative_unit_transition', 'allowed_industry', 'blueprint', 'catalog_edit',
        'collection_job', 'complex_attachment', 'complex_notice', 'digital_twin_asset', 'industrial_complex_retired_id',
        'industry_group', 'industry_group_member', 'lakehouse_access_policy', 'lakehouse_batch_run',
        'lakehouse_data_asset', 'lakehouse_dataset_version', 'lakehouse_lineage_edge', 'lakehouse_object_artifact',
        'lakehouse_quality_check', 'lakehouse_storage_namespace', 'manufacturer', 'notice_attachment',
        'parcel_administrative_unit', 'parcel_identifier', 'parcel_industry_assignment',
        'parcel_publication_source_evidence', 'schema_profile', 'spatial_layer', 'vector_tile_artifact',
        'vector_tile_artifact_source_file_asset', 'vector_tile_manifest', 'vector_tile_patch',
        'vector_tile_refresh_observation'));
SELECT format('unfilled rows: releases=%s of_postgis=%s naming_a_load=%s revisions=%s naming_a_boundary=%s units_naming_a_patch=%s',
    (SELECT count(*) FROM catalog.vector_tile_release),
    (SELECT count(*) FROM catalog.vector_tile_release WHERE source_kind = 'dynamic_postgis'),
    (SELECT count(*) FROM catalog.vector_tile_release WHERE postgis_projection_revision IS NOT NULL),
    (SELECT count(*) FROM catalog.publication_revision),
    (SELECT count(*) FROM catalog.publication_revision WHERE derived_from_administrative_revision IS NOT NULL),
    (SELECT count(*) FROM catalog.vector_tile_runtime_manifest_unit WHERE patch_publication_generation IS NOT NULL)) AS counted;
-- What two of them hold, by name and never by value: the last jobs of the queue Dagster took over, and one file's
-- column list with the file it was read from, to see that the file gives the same list again.
SELECT format('unfilled rows: job provider=%s endpoint=%s state=%s attempt=%s created=%s completed=%s',
    provider, endpoint_slug, state, attempt, created_at::date, completed_at::date) AS counted
FROM catalog.collection_job ORDER BY created_at LIMIT 10;
SELECT format('unfilled rows: profiles=%s sources=%s runs=%s from=%s to=%s', count(*), count(DISTINCT source_catalog_id),
    count(DISTINCT ingestion_run_id), min(profiled_at)::date, max(profiled_at)::date) AS counted
FROM catalog.schema_profile;
SELECT format('unfilled rows: profile source=%s run=%s object=%s columns=%s', s.slug, p.ingestion_run_id,
    (SELECT min(b.object_key) FROM catalog.bronze_object b WHERE b.ingestion_run_id = p.ingestion_run_id), p.columns) AS counted
FROM (SELECT source_catalog_id, ingestion_run_id,
             string_agg(field_path || ':' || observed_type, ' ' ORDER BY field_path, observed_type) AS columns
        FROM catalog.schema_profile GROUP BY source_catalog_id, ingestion_run_id
       HAVING count(*) BETWEEN 5 AND 60 ORDER BY max(profiled_at) DESC LIMIT 3) p
JOIN catalog.source_catalog s ON s.id = p.source_catalog_id;
