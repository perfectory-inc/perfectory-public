-- What a member often writes in conversations, sealed with their key (the member API's `saved`), and what an agent does:
-- a list each, read and changed whole.
CREATE TABLE member.saved_reply (
    member_id uuid PRIMARY KEY REFERENCES member.member (member_id),
    texts bytea NOT NULL
);
CREATE TABLE member.staff_saved_reply (
    staff_id text PRIMARY KEY CHECK (length(btrim(staff_id)) > 0),
    texts text[] NOT NULL
);
