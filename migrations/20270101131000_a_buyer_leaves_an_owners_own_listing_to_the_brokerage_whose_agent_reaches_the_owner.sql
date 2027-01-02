-- A buyer who finds a listing its owner lists themselves writes to them, or leaves it to the brokerage, whose agent then
-- reaches the owner for them: by the number of the owner who agreed to that, on record, or by a conversation of its own.

-- A widening, not a contract step: every row the old check accepted, this accepts.
ALTER TABLE member.deal_offer
    -- The member found it and left it to the brokerage; the agent did not send it.
    ADD COLUMN by_member boolean NOT NULL DEFAULT false,
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT deal_offer_answer_check,
    ADD CONSTRAINT deal_offer_answer_check CHECK (answer IN ('visit', 'broker', 'direct', 'known', 'no')) NOT VALID;

-- What a member found is not shown to them for it: they see it while who lists it lets them.
CREATE OR REPLACE VIEW member.shown_listing AS
    SELECT r.member_id, f.listing_id
      FROM member.deal_request r
      JOIN member.deal_offer s USING (request_id)
      JOIN listing.offer f USING (listing_id)
     WHERE r.status <> 'ended' AND s.sent AND NOT s.by_member
    UNION ALL
    SELECT m.member_id, f.listing_id
      FROM listing.offer f
     CROSS JOIN member.deal_brokerage b
      JOIN member.membership_current m ON m.organization_id = b.organization_id AND m.role IN ('representative', 'broker');

-- What a business said of a brokerage that writes to it for its buyers: that it wants no more of that, or does again. Only
-- added to, and apart from the conversations, which go with the buyers' requests.
CREATE TABLE member.brokerage_refusal (
    refusal_id uuid PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES member.organization (organization_id),
    brokerage_id uuid NOT NULL REFERENCES member.organization (organization_id),
    refused boolean NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX brokerage_refusal_newest ON member.brokerage_refusal (organization_id, brokerage_id, recorded_at DESC, refusal_id DESC);
CREATE VIEW member.refused_brokerage AS
SELECT organization_id, brokerage_id
  FROM (SELECT DISTINCT ON (organization_id, brokerage_id) organization_id, brokerage_id, refused
          FROM member.brokerage_refusal
         ORDER BY organization_id, brokerage_id, recorded_at DESC, refusal_id DESC) newest
 WHERE refused;
-- The listings no one may leave to the brokerage that takes requests.
CREATE VIEW listing.direct_only AS
SELECT l.listing_id
  FROM listing.listing l
  JOIN member.refused_brokerage r USING (organization_id)
  JOIN member.deal_brokerage b ON b.organization_id = r.brokerage_id;

-- It is on the request that who lists a listing left to the brokerage stopped its agent: a widening too.
ALTER TABLE member.deal_request_step
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT deal_request_step_kind_check,
    ADD CONSTRAINT deal_request_step_kind_check CHECK (kind IN ('asked', 'changed', 'assigned', 'called', 'sent', 'unsent',
        'answered', 'seller_refused', 'next_contact', 'memo', 'agreed', 'ended')) NOT VALID,
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT a_listing_is_sent_and_answered,
    ADD CONSTRAINT a_listing_is_sent_and_answered
        CHECK ((kind IN ('sent', 'unsent', 'answered', 'seller_refused')) = (listing_id IS NOT NULL)) NOT VALID;

-- The listings left to the brokerage that takes requests, while its agent may act on them.
CREATE VIEW member.deal_entrusted AS
SELECT o.request_id, o.listing_id
  FROM member.deal_offer o
  JOIN member.deal_request r USING (request_id)
  JOIN member.acting_member USING (member_id)
  JOIN listing.offer f USING (listing_id)
 WHERE o.sent AND o.answer = 'broker' AND r.status <> 'ended' AND f.handled_by = 'direct' AND f.deal_type = 'sale'
   AND NOT EXISTS (SELECT FROM member.deal_again a WHERE a.request_id = r.request_id);

-- Whose number an agent may be given for a listing its owner lists themselves: who listed it, while they are of the
-- business it is of, and while the last they said of third-party terms gives that brokerage what those in force do.
CREATE VIEW listing.seller_to_call AS
SELECT f.listing_id, l.owner_member_id AS member_id
  FROM listing.offer f
  JOIN listing.listing l USING (listing_id)
  JOIN member.acting_member s ON s.member_id = l.owner_member_id
 WHERE f.handled_by = 'direct'
   AND EXISTS (SELECT FROM member.membership_current m
                WHERE m.organization_id = l.organization_id AND m.member_id = l.owner_member_id)
   AND EXISTS (SELECT FROM member.deal_recipient now
                 JOIN member.agreed_recipient a ON a.member_id = l.owner_member_id AND member.gives_no_more(now.given, a.line))
   AND (SELECT g.given FROM member.consent g JOIN member.consent_terms t USING (terms_id)
         WHERE g.member_id = l.owner_member_id AND t.kind = 'third_party'
         ORDER BY g.recorded_at DESC, g.consent_id DESC LIMIT 1);

-- For which listings an agent was given the owner's number, once a day each: how many owners they called on in a day.
CREATE TABLE member.seller_look (
    staff_id text NOT NULL CHECK (length(btrim(staff_id)) > 0),
    looked_on date NOT NULL,
    request_id uuid NOT NULL REFERENCES member.deal_request (request_id) ON DELETE CASCADE,
    listing_id uuid NOT NULL,
    PRIMARY KEY (staff_id, looked_on, request_id, listing_id)
);
CREATE INDEX seller_look_request ON member.seller_look (request_id);

-- The brokerage writes to the owner for the buyer whose request it is: the buyer's side is the brokerage's, sealed with the
-- buyer's key and gone with their request, and the buyer reads none of it.
ALTER TABLE member.conversation
    ADD COLUMN for_request_id uuid REFERENCES member.deal_request (request_id) ON DELETE CASCADE,
    ADD CONSTRAINT one_for_a_buyer_is_the_brokerages_about_a_listing
        CHECK (for_request_id IS NULL OR (listing_id IS NOT NULL AND seeker_organization_id IS NOT NULL)) NOT VALID;
DROP INDEX member.one_conversation_a_listing;
CREATE UNIQUE INDEX one_conversation_a_listing
    ON member.conversation (listing_id, coalesce(seeker_organization_id, seeker_member_id))
    WHERE listing_id IS NOT NULL AND for_request_id IS NULL;
CREATE UNIQUE INDEX one_conversation_a_buyer ON member.conversation (for_request_id, listing_id);

-- One for a buyer is its agents' on that side, who read it as staff, on record.
CREATE OR REPLACE VIEW member.conversation_side AS
    SELECT conversation_id, 'seeker' AS side, seeker_member_id AS member_id
      FROM member.conversation WHERE seeker_organization_id IS NULL
    UNION ALL
    SELECT c.conversation_id, 'seeker', m.member_id
      FROM member.conversation c JOIN member.membership_current m ON m.organization_id = c.seeker_organization_id
     WHERE c.for_request_id IS NULL
    UNION ALL
    SELECT conversation_id, 'holder', holder_member_id
      FROM member.conversation WHERE holder_member_id IS NOT NULL
    UNION ALL
    SELECT c.conversation_id, 'holder', m.member_id
      FROM member.conversation c JOIN member.membership_current m ON m.organization_id = c.holder_organization_id
     WHERE c.request_id IS NULL;

-- One for a buyer is paused too once the listing is no longer left to the brokerage, and blocked with all others of its
-- kind while the owner's business wants none from that brokerage.
CREATE OR REPLACE VIEW member.conversation_state AS
SELECT c.conversation_id,
       CASE WHEN c.blocked_by_seeker OR c.blocked_by_holder
              OR (c.for_request_id IS NOT NULL AND EXISTS (
                      SELECT FROM member.refused_brokerage x
                       WHERE x.organization_id = c.holder_organization_id AND x.brokerage_id = c.seeker_organization_id))
            THEN 'blocked'
            WHEN NOT (CASE WHEN c.seeker_organization_id IS NULL
                           THEN EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = c.seeker_member_id)
                           ELSE EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = c.seeker_organization_id) END)
              OR NOT (CASE WHEN c.holder_organization_id IS NULL
                           THEN EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = c.holder_member_id)
                           ELSE EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = c.holder_organization_id) END)
              OR (c.request_id IS NOT NULL AND NOT EXISTS (
                      SELECT FROM member.deal_request r WHERE r.request_id = c.request_id AND r.status <> 'ended'
                         AND NOT EXISTS (SELECT FROM member.deal_again a WHERE a.request_id = r.request_id)))
              OR (c.for_request_id IS NOT NULL AND NOT EXISTS (
                      SELECT FROM member.deal_entrusted e WHERE e.request_id = c.for_request_id AND e.listing_id = c.listing_id))
            THEN 'paused'
            WHEN c.closed_by IS NOT NULL OR (c.listing_id IS NOT NULL AND c.stirred_at < now() - interval '90 days') THEN 'closed'
            ELSE 'open' END AS state
  FROM member.conversation c;
