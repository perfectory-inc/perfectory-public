-- The member flow probe (aws-platform.contract.json identity.synthetic_members, kind `probe`): two synthetic members who
-- walk the member and listing flow every day. The load and temporary members go on launch day; the probe's stay, since
-- the flow is walked after launch too.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.synthetic_member DROP CONSTRAINT synthetic_member_kind_check,
    ADD CONSTRAINT synthetic_member_kind_check CHECK (kind IN ('load', 'temporary', 'probe'));
