-- A member's identity verification (본인인증) is one for life, and every claim compares the name written on it with the
-- one that verification gave. Who changed their name, or was imported or verified before a name was kept, verifies again
-- with the same CI: the name it gave is appended here, as its keyed hash, and the newest is the member's
-- (foundation-member-api identity.rs). The verification's own row stays, and takes these with it when it is erased.
CREATE TABLE member.verified_name (
    member_id   uuid NOT NULL REFERENCES member.identity_verification (member_id) ON DELETE CASCADE,
    name_hash   bytea NOT NULL CHECK (length(name_hash) = 32),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (member_id, recorded_at)
);
