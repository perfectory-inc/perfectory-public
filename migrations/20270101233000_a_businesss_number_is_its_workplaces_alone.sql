-- A business has no number of its own any more: each is a workplace's. An organization's registration number is a broker
-- office's. The release before this one still writes a business's while this is applied, which nothing reads.

-- That release makes the workplace itself.
-- squawk-ignore ban-drop-trigger -- so nothing is missed
DROP TRIGGER a_business_begins_at_a_workplace ON member.organization;
-- squawk-ignore ban-drop-function -- the trigger alone called it
DROP FUNCTION member.a_business_begins_at_a_workplace();
DO $$
BEGIN
    IF EXISTS (SELECT FROM member.organization o WHERE o.kind = 'business'
                  AND NOT EXISTS (SELECT FROM member.workplace w WHERE w.organization_id = o.organization_id)) THEN
        RAISE EXCEPTION 'a business has no workplace';
    END IF;
END $$;

-- Businesses have no number to be told apart by here.
-- squawk-ignore ban-drop-constraint -- the index below holds the same of the offices
ALTER TABLE member.organization DROP CONSTRAINT organization_kind_sigungu_code_registration_number_key;
CREATE UNIQUE INDEX organization_office ON member.organization (kind, sigungu_code, registration_number);
-- squawk-ignore ban-drop-not-null -- every reader of it reads offices alone
ALTER TABLE member.organization ALTER COLUMN registration_number DROP NOT NULL,
    ADD CONSTRAINT an_office_has_its_number CHECK (kind = 'business' OR registration_number IS NOT NULL) NOT VALID;
UPDATE member.organization SET registration_number = NULL WHERE kind = 'business';

-- What it kept is kept of each workplace (member.workplace_standing).
-- squawk-ignore ban-drop-table -- nothing has read or written it since the release before this one
DROP TABLE member.nts_standing;

ALTER TABLE member.claim VALIDATE CONSTRAINT a_claim_names_where_its_member_is;
