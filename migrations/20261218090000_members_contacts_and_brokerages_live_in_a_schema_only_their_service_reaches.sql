-- Members, contacts and broker offices: the members-and-customers domain's store (root ADR-0664 §3, §4).
--
-- Only the member service's role is granted anything here (infra/compose/grant-foundation-runtime.sql and
-- the AWS grants name no other role on this schema), so no lane run can read a person even by mistake.
-- A person is reached by id from every other domain (`member_id`, `contact_id`, `brokerage_id`); the
-- personal values (a contact's name, e-mail and phone) are in `member.contact_version` alone, the columns
-- the contract marks `x-member.pii: contact` (config/member.contract.json).
--
-- Nothing is rewritten: an identity row (`member.member`, `member.brokerage`) is written once, and what
-- changes about it is the next version (append-only, as listing.listing_version). The one exception is
-- the erasure of a departed person's contact values (root ADR-0664 §5), which comes with its own grant.
--
-- A broker office copies nothing from the national roster (root ADR-0550): it names a roster office by
-- its key (sigungu_code, registration_no), and a read joins the roster's current row for its name and
-- standing. A roster row's id changes with every load that touches its office, so the office's own id is
-- `brokerage_id`, one per roster key.
CREATE SCHEMA IF NOT EXISTS member;

-- A person who signs in: one per Zitadel subject, joined by `zitadel_sub` alone (never the e-mail).
CREATE TABLE member.member (
    member_id uuid PRIMARY KEY,
    zitadel_sub text NOT NULL UNIQUE CHECK (length(btrim(zitadel_sub)) > 0),
    recorded_at timestamptz NOT NULL DEFAULT now()
);

-- Someone who can be contacted: a member's own card, or a company's contact who never signs in.
CREATE TABLE member.contact_version (
    contact_id uuid NOT NULL,
    version integer NOT NULL CHECK (version >= 1),
    member_id uuid REFERENCES member.member (member_id),
    name text,
    email text,
    phone text,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (contact_id, version)
);

CREATE VIEW member.contact_current AS
SELECT DISTINCT ON (contact_id) *
FROM member.contact_version
ORDER BY contact_id, version DESC;

CREATE TABLE member.member_version (
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    version integer NOT NULL CHECK (version >= 1),
    kind text NOT NULL CHECK (kind IN ('person', 'company')),
    contact_id uuid,
    left_at timestamptz,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (member_id, version)
);

CREATE VIEW member.member_current AS
SELECT DISTINCT ON (member_id) *
FROM member.member_version
ORDER BY member_id, version DESC;

CREATE TABLE member.brokerage (
    brokerage_id uuid PRIMARY KEY,
    sigungu_code text NOT NULL CHECK (length(btrim(sigungu_code)) > 0),
    registration_no text NOT NULL CHECK (length(btrim(registration_no)) > 0),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (sigungu_code, registration_no)
);

-- A member's place in an office; its newest version says whether it still holds (`active`).
CREATE TABLE member.brokerage_membership_version (
    brokerage_id uuid NOT NULL REFERENCES member.brokerage (brokerage_id),
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    version integer NOT NULL CHECK (version >= 1),
    role text NOT NULL CHECK (role IN ('representative', 'broker', 'assistant')),
    active boolean NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (brokerage_id, member_id, version)
);

CREATE VIEW member.brokerage_membership_current AS
SELECT DISTINCT ON (brokerage_id, member_id) *
FROM member.brokerage_membership_version
ORDER BY brokerage_id, member_id, version DESC;

CREATE INDEX brokerage_membership_version_member ON member.brokerage_membership_version (member_id);
