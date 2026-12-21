-- An office takes its 소속공인중개사 and 중개보조원 by its invite code (owner 2026-12-02, 2026-12-21): its
-- representative shows or remakes the code, and a member who opens it joins at once. The code is the representative's
-- consent, so no one asks and no one approves. The roster only gives the role a joiner starts with; the
-- representative decides it. Such a version says so (`verified_by` 'invite'), names the representative whose code it
-- was (`decided_by`), and names the roster row that gave the role when one did. An office's codes are versions, kept:
-- the newest is the one taken, a remade code ends the one before it, and each names who made it.
--
-- No one waits for approval any more: a request still waiting ends, as a refused one did. The pending column stays
-- until a later release drops it (the release before this one still writes it).

CREATE TABLE member.brokerage_invite (
    brokerage_id uuid NOT NULL REFERENCES member.brokerage (brokerage_id),
    version integer NOT NULL CHECK (version > 0),
    -- Eight Crockford base32 characters, as the member service makes them.
    code text NOT NULL UNIQUE CHECK (code ~ '^[0-9A-HJKMNP-TV-Z]{8}$'),
    -- The representative who made it (a member id, no foreign key: as `decided_by`, it outlives their leaving).
    made_by uuid NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (brokerage_id, version)
);

-- A widening, not a contract step: the release before this one still writes what it wrote.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.brokerage_membership_version DROP CONSTRAINT brokerage_membership_version_verified_by_check,
    ADD CONSTRAINT brokerage_membership_version_verified_by_check
        CHECK (verified_by IN ('registry', 'vworld_live', 'invite', 'staff', 'gongzzang-import'));

-- A roster row is named by a version the roster proved, or whose role it gave.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.brokerage_membership_version DROP CONSTRAINT brokerage_membership_version_verified_roster_member_id_check,
    ADD CONSTRAINT brokerage_membership_version_verified_roster_member_id_check
        CHECK (verified_roster_member_id IS NULL OR verified_by IN ('registry', 'invite', 'gongzzang-import'));

INSERT INTO member.brokerage_membership_version
    (brokerage_id, member_id, version, role, active, pending, verified_by, verified_roster_member_id)
SELECT brokerage_id, member_id, version + 1, role, false, false, verified_by, verified_roster_member_id
FROM member.brokerage_membership_current
WHERE pending;
