-- How many wrong passwords one name gave within a minute, counted together by every copy of the member service.
SET LOCAL lock_timeout = '10s';

-- The next try at any name deletes those a minute old. Unlogged: a count that a crash empties does no harm, and it
-- reaches no backup.
CREATE UNLOGGED TABLE member.wrong_password (
    name_sha256 bytea PRIMARY KEY CHECK (octet_length(name_sha256) = 32),
    since timestamptz NOT NULL DEFAULT now(),
    tries integer NOT NULL DEFAULT 1
);
