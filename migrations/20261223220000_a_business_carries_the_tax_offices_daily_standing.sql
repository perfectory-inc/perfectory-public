-- The daily standing run (EGM review item 5, 2026-12-21) asks the National Tax Service each day how every business a
-- member represents stands (상태조회) and keeps what it said when it changed: a closed business's memberships end, a
-- suspended one's members list nothing new until it opens again (the membership answer says `suspended`). Append-only:
-- a change is a new row, and the newest row of a business is its standing now.

CREATE TABLE member.business_standing (
    business_id uuid NOT NULL REFERENCES member.business (business_id),
    standing text NOT NULL CHECK (standing IN ('open', 'suspended', 'closed', 'unregistered')),
    checked_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (business_id, checked_at)
);

CREATE VIEW member.business_standing_current AS
SELECT DISTINCT ON (business_id) *
FROM member.business_standing
ORDER BY business_id, checked_at DESC;
