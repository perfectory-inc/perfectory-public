-- What the rows of member.interest, member.consent_answer and member.notification.read_at took over: no release reads
-- or writes these any more.
-- squawk-ignore ban-drop-view -- the release before reads the tables
DROP VIEW member.interest_current, member.consent_current;
-- squawk-ignore ban-drop-table -- the release before marks a notification read on its own row
DROP TABLE member.notification_read;
-- squawk-ignore ban-drop-function
DROP FUNCTION member.a_read_notification_says_when();

-- A name is in the member's contact alone, and is compared there: no release reads its hash any more.
-- squawk-ignore ban-drop-table
DROP TABLE member.verified_name;
-- squawk-ignore ban-drop-column
ALTER TABLE member.identity_verification DROP COLUMN name_hash;

-- Added NOT VALID by the deploy before.
ALTER TABLE member.listing_document VALIDATE CONSTRAINT listing_document_document_id_fkey;
ALTER TABLE member.member_suspension VALIDATE CONSTRAINT a_lifting_has_no_end_and_no_rule;
