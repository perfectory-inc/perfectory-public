-- An office is claimed by its 대표 alone: the member's identity verification (본인인증) gives the name, the roster must
-- list that name as the 대표 of the office the registration number names, and the name is compared and never kept. A
-- 소속공인중개사 or 중개보조원 the roster lists in the office asks to join, and the office's representative approves
-- or refuses. A request is a membership version that is `pending` (not active); the decision is the next version, with
-- the representative who made it in `decided_by` (a member id, no foreign key: a departed representative's decisions
-- keep naming the id the erasure run leaves behind in member.member).
--
-- brokerage_claim_failure counts a member's refused claims, so a member who keeps guessing is stopped for the day
-- (config/member.contract.json x-member.claims). It holds the member id and the time, nothing a claim asked; the erasure run
-- deletes a leaving member's rows (member_activity).
-- Additive: no row an old check accepted is refused.

ALTER TABLE member.brokerage_membership_version
    ADD COLUMN pending boolean NOT NULL DEFAULT false,
    ADD COLUMN decided_by uuid;
ALTER TABLE member.brokerage_membership_version
    ADD CONSTRAINT a_request_holds_no_place CHECK (NOT (pending AND active)) NOT VALID;

-- The view's `*` was expanded when it was made: made again, it carries the new columns.
CREATE OR REPLACE VIEW member.brokerage_membership_current AS
SELECT DISTINCT ON (brokerage_id, member_id) *
FROM member.brokerage_membership_version
ORDER BY brokerage_id, member_id, version DESC;

CREATE TABLE member.brokerage_claim_failure (
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    failed_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX brokerage_claim_failure_by_member ON member.brokerage_claim_failure (member_id, failed_at);
