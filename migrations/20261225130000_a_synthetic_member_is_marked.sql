-- Synthetic members (aws-platform.contract.json identity.synthetic_members, coordinator 2026-12-21): the load members
-- and the owner's temporary member, made in code alone. The member service makes a member of such a sign-in at its
-- first look and marks it here, in the same transaction. The mark alone stands in for an identity verification, and
-- keeps the member out of the third-party recipients and the notifications. Appended once, never rewritten; the
-- members go on launch day (count 0 deletes their sign-ins).
CREATE TABLE member.synthetic_member (
    member_id   uuid PRIMARY KEY REFERENCES member.member (member_id),
    kind        text NOT NULL CHECK (kind IN ('load', 'temporary')),
    recorded_at timestamptz NOT NULL DEFAULT now()
);
