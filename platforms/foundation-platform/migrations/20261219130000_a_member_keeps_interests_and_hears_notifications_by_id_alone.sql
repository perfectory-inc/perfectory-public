-- A member's interests (what they keep an eye on) and notifications (what they are told), the product screens'
-- bookmarks and inbox (root ADR-0664 slice 6). Both name what they are about by id alone (`target_kind`,
-- `target_id`: a listing by its listing_id, a parcel by its PNU, ...) and a person by member_id: nothing here is a
-- name or a contact, so neither is audited on read.
--
-- Append-only as the rest of the schema: dropping an interest is its next version with `active` false, and reading
-- a notification adds its row to `member.notification_read`.
CREATE TABLE member.interest_version (
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    target_kind text NOT NULL CHECK (target_kind IN ('listing', 'parcel', 'court_auction', 'manufacturer', 'industrial_complex')),
    target_id text NOT NULL CHECK (length(btrim(target_id)) BETWEEN 1 AND 64),
    version integer NOT NULL CHECK (version >= 1),
    active boolean NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (member_id, target_kind, target_id, version)
);

CREATE VIEW member.interest_current AS
SELECT DISTINCT ON (member_id, target_kind, target_id) *
FROM member.interest_version
ORDER BY member_id, target_kind, target_id, version DESC;

-- Written by a service (a listing approved, someone taking an interest in a member's listing); the screen reads the
-- target's name from its own domain at read time.
CREATE TABLE member.notification (
    notification_id uuid PRIMARY KEY,
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    kind text NOT NULL CHECK (kind IN ('listing_approved', 'listing_rejected', 'listing_bookmarked')),
    target_kind text NOT NULL CHECK (target_kind IN ('listing', 'parcel', 'court_auction', 'manufacturer', 'industrial_complex')),
    target_id text NOT NULL CHECK (length(btrim(target_id)) BETWEEN 1 AND 64),
    actor_member_id uuid REFERENCES member.member (member_id),
    recorded_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX notification_member ON member.notification (member_id, recorded_at DESC);

-- One person taking an interest in a listing tells its owner once, however often they drop it and take it again.
CREATE UNIQUE INDEX notification_once_per_actor ON member.notification (member_id, kind, target_kind, target_id, actor_member_id)
    WHERE actor_member_id IS NOT NULL;

CREATE TABLE member.notification_read (
    notification_id uuid PRIMARY KEY REFERENCES member.notification (notification_id),
    recorded_at timestamptz NOT NULL DEFAULT now()
);
