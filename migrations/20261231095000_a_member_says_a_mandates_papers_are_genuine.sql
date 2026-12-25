-- What a member said when they handed in a 위임장 or an 인감증명서: that it is genuine and gives them the power it names.
-- One row a time they said it, naming the version of the words they read. It is kept when the paper is deleted, so it
-- names the paper by its id alone, and goes with the member.
CREATE TABLE member.paper_statement (
    document_id uuid NOT NULL,
    member_id   uuid NOT NULL REFERENCES member.member (member_id),
    words       text NOT NULL CHECK (words <> ''),
    stated_at   timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (document_id, stated_at)
);
CREATE INDEX paper_statement_member ON member.paper_statement (member_id);
