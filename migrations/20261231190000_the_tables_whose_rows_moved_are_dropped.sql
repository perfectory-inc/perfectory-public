-- The old tables of offices, businesses and papers, whose rows moved to member.organization and the tables beside it:
-- no release reads them any more. Nothing is dropped with them unsaid: each is named, and one more dependent stops it.
-- squawk-ignore ban-drop-view -- the release before reads and writes only the new tables
DROP VIEW member.brokerage_membership_current, member.business_membership_current, member.business_standing_current;
-- squawk-ignore ban-drop-function
DROP FUNCTION member.business_claim_head();
-- squawk-ignore ban-drop-table -- the release before reads and writes only the new tables
DROP TABLE member.brokerage_membership_version, member.brokerage_invite, member.brokerage_claim_failure, member.brokerage,
    member.title_deed_place, member.title_deed_reading, member.paper_masking, member.broker_document,
    member.business_certificate, member.business_certificate_attempt, member.business_claim_review,
    member.business_claim_decision, member.business_claim_place, member.business_claim, member.business_standing,
    member.business_membership_version, member.business;
-- squawk-ignore ban-drop-function
DROP FUNCTION member.its_rows_have_moved();

-- A listing's papers are member.document's: the release before this one was the last to add others.
ALTER TABLE member.listing_document ADD CONSTRAINT listing_document_document_id_fkey
    FOREIGN KEY (document_id) REFERENCES member.document (document_id) NOT VALID;
