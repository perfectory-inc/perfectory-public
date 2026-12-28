-- A member's browser hears that a conversation changed from the member service itself, not through the web that holds its
-- sign-in: the web asks for a pass as the member, and the browser opens the news with it.
SET LOCAL lock_timeout = '10s';

-- The hash of a pass that is not used yet. Using it deletes it, a sign-out deletes the member's, and the next one given
-- deletes those that are over: a row lives a minute, and says nothing that is kept.
CREATE TABLE member.stream_pass (
    pass_sha256 bytea PRIMARY KEY CHECK (octet_length(pass_sha256) = 32),
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    expires_at timestamptz NOT NULL
);
