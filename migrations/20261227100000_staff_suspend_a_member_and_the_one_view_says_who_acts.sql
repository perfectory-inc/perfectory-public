-- Staff suspend a member and lift it (이용약관 제12조), each decision a version kept with who, when and why.
CREATE TABLE member.member_suspension (
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    version integer NOT NULL CHECK (version >= 1),
    suspended boolean NOT NULL,
    staff_subject text NOT NULL CHECK (length(btrim(staff_subject)) > 0),
    reason text NOT NULL CHECK (length(btrim(reason)) > 0),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (member_id, version)
);

-- The members a sign-in may act as: neither left nor suspended. Every request finds its member here, so both take
-- effect at the next one, in every service that asks the member service who the caller is.
CREATE VIEW member.acting_member AS
SELECT m.member_id, m.zitadel_sub, m.recorded_at AS joined_at, v.kind, v.contact_id
FROM member.member m
CROSS JOIN LATERAL (
    SELECT n.kind, n.contact_id, n.left_at FROM member.member_version n
    WHERE n.member_id = m.member_id ORDER BY n.version DESC LIMIT 1
) v
WHERE v.left_at IS NULL
AND NOT coalesce((
    SELECT s.suspended FROM member.member_suspension s
    WHERE s.member_id = m.member_id ORDER BY s.version DESC LIMIT 1
), false);

-- The offices with someone left to act for them: an active member who may act as one.
CREATE VIEW member.acting_brokerage AS
SELECT s.brokerage_id
FROM member.brokerage_membership_current s
JOIN member.acting_member a ON a.member_id = s.member_id
WHERE s.active;
