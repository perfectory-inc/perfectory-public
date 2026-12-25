-- A member writes to whoever holds a listing, and to the agent of their request for help buying. A conversation has two
-- sides, who looks for a place (the seeker) and who has it or finds it (the holder), and is about one listing or one
-- request.

-- What a member is called where their name is no one's to read: one a person, one a business.
CREATE TABLE member.alias (
    member_id uuid UNIQUE REFERENCES member.member (member_id),
    organization_id uuid UNIQUE REFERENCES member.organization (organization_id),
    name text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 20),
    CONSTRAINT an_alias_is_someones CHECK (num_nonnulls(member_id, organization_id) = 1)
);

CREATE TABLE member.conversation (
    conversation_id uuid PRIMARY KEY,
    listing_id uuid,
    request_id uuid UNIQUE REFERENCES member.deal_request (request_id) ON DELETE CASCADE,
    -- Who began it, or asked for help; it is their business's when they began it for one. What staff write is sealed with
    -- their key.
    seeker_member_id uuid NOT NULL REFERENCES member.member (member_id),
    seeker_organization_id uuid REFERENCES member.organization (organization_id),
    -- The office or the business the listing is of, or its owner when it is of neither.
    holder_organization_id uuid REFERENCES member.organization (organization_id),
    holder_member_id uuid REFERENCES member.member (member_id),
    -- The number of its newest message, and up to which each side read.
    last_number integer NOT NULL DEFAULT 0 CHECK (last_number >= 0),
    seeker_read integer NOT NULL DEFAULT 0 CHECK (seeker_read BETWEEN 0 AND last_number),
    holder_read integer NOT NULL DEFAULT 0 CHECK (holder_read BETWEEN 0 AND last_number),
    closed_by text CHECK (closed_by IN ('seeker', 'holder')),
    blocked_by_seeker boolean NOT NULL DEFAULT false,
    blocked_by_holder boolean NOT NULL DEFAULT false,
    -- When something was last written, or it was opened again.
    stirred_at timestamptz NOT NULL DEFAULT now(),
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT it_is_about_one_thing CHECK (num_nonnulls(listing_id, request_id) = 1),
    CONSTRAINT one_holds_it CHECK (num_nonnulls(holder_organization_id, holder_member_id) = 1)
);
CREATE UNIQUE INDEX one_conversation_a_listing
    ON member.conversation (listing_id, coalesce(seeker_organization_id, seeker_member_id)) WHERE listing_id IS NOT NULL;
CREATE INDEX conversation_seeker ON member.conversation (seeker_member_id, created_at);
CREATE INDEX conversation_seeker_organization ON member.conversation (seeker_organization_id);
CREATE INDEX conversation_holder ON member.conversation (holder_member_id);
CREATE INDEX conversation_holder_organization ON member.conversation (holder_organization_id, stirred_at DESC);

CREATE TABLE member.conversation_message (
    conversation_id uuid NOT NULL REFERENCES member.conversation (conversation_id) ON DELETE CASCADE,
    number integer NOT NULL CHECK (number >= 1),
    -- What its words are sealed to.
    message_id uuid NOT NULL UNIQUE,
    side text NOT NULL CHECK (side IN ('seeker', 'holder')),
    -- Who wrote it: a member, or an agent of the brokerage by their staff id.
    member_id uuid REFERENCES member.member (member_id),
    staff_id text CHECK (length(btrim(staff_id)) > 0),
    -- Sealed with the key of the member who wrote them, or of the seeker when staff did.
    words bytea NOT NULL,
    idempotency_key uuid NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (conversation_id, number),
    CONSTRAINT someone_wrote_it CHECK (num_nonnulls(member_id, staff_id) = 1),
    CONSTRAINT written_once UNIQUE NULLS NOT DISTINCT (conversation_id, member_id, staff_id, idempotency_key)
);
CREATE INDEX conversation_message_writer ON member.conversation_message (member_id);

-- Which members have a conversation, and on which side: a business's or an office's is everyone's who is in it now. One
-- about a request is the member's alone here, for the agents read it as staff, on record.
CREATE VIEW member.conversation_side AS
    SELECT conversation_id, 'seeker' AS side, seeker_member_id AS member_id
      FROM member.conversation WHERE seeker_organization_id IS NULL
    UNION ALL
    SELECT c.conversation_id, 'seeker', m.member_id
      FROM member.conversation c JOIN member.membership_current m ON m.organization_id = c.seeker_organization_id
    UNION ALL
    SELECT conversation_id, 'holder', holder_member_id
      FROM member.conversation WHERE holder_member_id IS NOT NULL
    UNION ALL
    SELECT c.conversation_id, 'holder', m.member_id
      FROM member.conversation c JOIN member.membership_current m ON m.organization_id = c.holder_organization_id
     WHERE c.request_id IS NULL;

-- The requests whose member took back a consent since they asked, whatever they agreed to after: read from the ledger,
-- where a taking back stays.
CREATE VIEW member.deal_taken_back AS
SELECT r.request_id FROM member.deal_request r
 WHERE r.end_reason = 'consent_withdrawn'
    OR EXISTS (SELECT FROM member.consent g JOIN member.consent_terms t USING (terms_id)
                WHERE g.member_id = r.member_id AND NOT g.given AND t.kind = 'third_party' AND g.recorded_at > r.created_at);

-- Whether anything may be written in a conversation: blocked by a side; paused while a side may not act (a member who is
-- suspended or left, an office or a business that is not open, a request that ended or waits for its member to agree
-- again); closed by a side, or quiet for 90 days when it is about a listing. All but what a side did is worked out here.
CREATE VIEW member.conversation_state AS
SELECT c.conversation_id,
       CASE WHEN c.blocked_by_seeker OR c.blocked_by_holder THEN 'blocked'
            WHEN NOT (CASE WHEN c.seeker_organization_id IS NULL
                           THEN EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = c.seeker_member_id)
                           ELSE EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = c.seeker_organization_id) END)
              OR NOT (CASE WHEN c.holder_organization_id IS NULL
                           THEN EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = c.holder_member_id)
                           ELSE EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = c.holder_organization_id) END)
              OR (c.request_id IS NOT NULL AND NOT EXISTS (
                      SELECT FROM member.deal_request r WHERE r.request_id = c.request_id AND r.status <> 'ended'
                         AND NOT EXISTS (SELECT FROM member.deal_again a WHERE a.request_id = r.request_id)))
            THEN 'paused'
            WHEN c.closed_by IS NOT NULL OR (c.listing_id IS NOT NULL AND c.stirred_at < now() - interval '90 days') THEN 'closed'
            ELSE 'open' END AS state
  FROM member.conversation c;

-- Which listings a member may begin to write about, and to whom: those they may open now (the listing service's
-- visible::opened_by, whose tests hold the two together), but one whose owner is not said, whom no one reads for.
CREATE VIEW listing.contactable AS
SELECT l.listing_id, m.member_id, l.organization_id AS holder_organization_id,
       CASE WHEN l.organization_id IS NULL THEN l.owner_member_id END AS holder_member_id
  FROM listing.listing l CROSS JOIN member.acting_member m
 WHERE l.publication = 'published'
   AND CASE WHEN l.organization_id IS NOT NULL
            THEN EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = l.organization_id)
            ELSE EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = l.owner_member_id) END
   AND (l.visibility = 'public'
        OR (l.visibility = 'verified_business'
            AND EXISTS (SELECT FROM member.membership_current b WHERE b.kind = 'business' AND b.member_id = m.member_id))
        OR EXISTS (SELECT FROM member.membership_current h
                    WHERE h.organization_id = l.organization_id AND h.member_id = m.member_id)
        OR (l.organization_id IS NULL AND l.owner_member_id = m.member_id)
        OR EXISTS (SELECT FROM member.shown_listing s WHERE s.listing_id = l.listing_id AND s.member_id = m.member_id));

-- What a conversation says of the listing it is about, whatever became of it since.
CREATE VIEW listing.spoken_of AS
SELECT listing_id, filterable->>'category' AS category, address, publication = 'published' AS published,
       -- The edge serves the photos of a public listing alone.
       CASE WHEN publication = 'published' AND visibility = 'public' THEN body #>> '{photos,0}' END AS photo
  FROM listing.listing;
