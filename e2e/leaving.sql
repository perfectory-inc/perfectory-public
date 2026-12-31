-- What the flow makes none of, for the seller before they leave: run.sh looks that each store a leaving erases held
-- something of who left. The request names seed.sql's notice. Nothing here is acted on: the claim is refused, the request
-- ended, the suspension lifted. The photo is one whose file an earlier run did not come to delete.
\set ON_ERROR_STOP on
\set seller '''00000000-0000-7000-8000-000000000001'''
\set business '''00000000-0000-7000-8000-000000000003'''
BEGIN;
INSERT INTO member.claim (claim_id, member_id, kind, registration_number, state, state_reason, trade_name)
VALUES (:seller, :seller, 'business', '0000000000', 'refused', 'not_open', '합성 상호');
INSERT INTO member.claim_decision (claim_id, step, state, state_reason) VALUES (:seller, 1, 'refused', 'not_open');
INSERT INTO member.refused_attempt (member_id) VALUES (:seller);
INSERT INTO member.member_suspension (member_id, version, suspended, staff_subject, reason) VALUES (:seller, 1, false, 'e2e', '합성 해제');
INSERT INTO member.paper_statement (document_id, member_id, words)
SELECT document_id, member_id, '2026-12-31' FROM member.document WHERE member_id = :seller LIMIT 1;
INSERT INTO member.deal_request
  (request_id, member_id, version, purpose, conditions, status, end_reason, ended_at, notice_version, terms_id, idempotency_key)
SELECT :seller, :seller, 1, 'own_use', '{}', 'ended', 'withdrawn', now(), 1, terms_id, :seller FROM member.consent_terms LIMIT 1;
INSERT INTO member.deal_request_step (request_id, version, step_id, kind, actor) VALUES (:seller, 1, :seller, 'asked', 'member');
INSERT INTO member.deal_lead (lead_id, request_id, organization_id) VALUES (:seller, :seller, :business);
INSERT INTO member.deal_offer (request_id, listing_id, sent, sent_at) SELECT :seller, listing_id, true, now() FROM listing.listing;
INSERT INTO member.seller_look (staff_id, looked_on, request_id, listing_id) SELECT 'e2e', current_date, :seller, listing_id FROM listing.listing;
INSERT INTO listing.proposal (lead_id, listing_id) SELECT :seller, listing_id FROM listing.listing;
INSERT INTO listing.photo_leaving VALUES ('media/listing-photo/sha256/0000000000000000000000000000000000000000000000000000000000000000.jpg');
COMMIT;
