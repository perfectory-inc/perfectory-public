-- The terms of service and the privacy policy are terms versions too (config/member-consent-terms.contract.json):
-- a member agrees to one version, and a major change asks again at the next sign-in. Only the kinds widen; a
-- published version still never changes. The existing rows are of the two old kinds, so the wider check holds
-- them without a scan.
-- The check is replaced by a wider one in the next statement, so no row loses a guarantee.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.consent_terms DROP CONSTRAINT consent_terms_kind_check;
ALTER TABLE member.consent_terms
    ADD CONSTRAINT consent_terms_kind_check
    CHECK (kind IN ('terms_of_service', 'privacy_policy', 'third_party', 'marketing')) NOT VALID;
