-- Staff put a member in an office, or take them out, when the identity verification cannot be had or the roster has
-- not yet listed the office: a membership version that staff decided (`verified_by` 'staff'), with who decided
-- (`staff_subject`, the staff member's Zitadel subject) and why (`staff_evidence`, the memo of the documents they
-- checked). No new state: the same versions, active or not. The erasure run deletes a leaving member's versions, the
-- memo with them; the audit event names the office and the role, never the memo.
-- Additive: no row an old check accepted is refused.

-- A widening, not a contract step: the release before this one still writes what it wrote.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.brokerage_membership_version
    DROP CONSTRAINT brokerage_membership_version_verified_by_check,
    ADD CONSTRAINT brokerage_membership_version_verified_by_check
        CHECK (verified_by IN ('registry', 'vworld_live', 'staff')),
    ADD COLUMN staff_subject text CHECK (length(btrim(staff_subject)) > 0),
    ADD COLUMN staff_evidence text CHECK (length(btrim(staff_evidence)) BETWEEN 1 AND 2000),
    ADD CONSTRAINT a_staff_decision_names_who_and_why
        CHECK ((verified_by IS NOT DISTINCT FROM 'staff') = (staff_subject IS NOT NULL AND staff_evidence IS NOT NULL));

-- The view's `*` was expanded when it was made: made again, it carries the new columns.
CREATE OR REPLACE VIEW member.brokerage_membership_current AS
SELECT DISTINCT ON (brokerage_id, member_id) *
FROM member.brokerage_membership_version
ORDER BY brokerage_id, member_id, version DESC;
