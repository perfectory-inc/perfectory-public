-- What a member of a role may do in an organization of a kind, said here alone: the member and the listing service, and
-- the views and functions below, all ask this one. A 중개보조원 answers for nothing: by law they only help. A business
-- has no one but its 대표. A role no kind has may do nothing.
CREATE FUNCTION member.duties(kind text, role text) RETURNS text[] LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN CASE kind || ' ' || role
        WHEN 'brokerage representative' THEN ARRAY['oversee', 'manage_people', 'write_listings', 'take_charge', 'answer', 'offer']
        WHEN 'brokerage broker' THEN ARRAY['write_listings', 'take_charge', 'answer', 'offer']
        WHEN 'brokerage assistant' THEN ARRAY['write_listings']
        WHEN 'business representative' THEN ARRAY['oversee', 'write_listings', 'take_charge', 'answer']
        ELSE ARRAY[]::text[] END;

-- Who answers in an organization for what `held` had: they while they may take charge there, then its 대표, then who is
-- there longest of those who may.
CREATE OR REPLACE FUNCTION member.in_charge(organization uuid, held uuid) RETURNS uuid LANGUAGE sql STABLE PARALLEL SAFE
    RETURN CASE WHEN organization IS NULL THEN held ELSE (
        SELECT m.member_id FROM member.membership_current m
         WHERE m.organization_id = organization AND 'take_charge' = ANY (member.duties(m.kind, m.role))
         ORDER BY m.member_id IS DISTINCT FROM held, m.role <> 'representative', m.joined_at, m.member_id LIMIT 1) END;

-- Each member of a side as before; one who may not answer only reads it.
CREATE OR REPLACE VIEW member.conversation_side AS
    SELECT conversation_id, 'seeker' AS side, seeker_member_id AS member_id, false AS read_only
      FROM member.conversation WHERE seeker_organization_id IS NULL
    UNION ALL
    SELECT c.conversation_id, 'seeker', m.member_id, NOT 'answer' = ANY (member.duties(m.kind, m.role))
      FROM member.conversation c JOIN member.membership_current m ON m.organization_id = c.seeker_organization_id
     WHERE c.for_request_id IS NULL
    UNION ALL
    SELECT conversation_id, 'holder', holder_member_id, false
      FROM member.conversation WHERE holder_member_id IS NOT NULL
    UNION ALL
    SELECT c.conversation_id, 'holder', m.member_id, NOT 'answer' = ANY (member.duties(m.kind, m.role))
      FROM member.conversation c JOIN member.membership_current m ON m.organization_id = c.holder_organization_id
     WHERE c.request_id IS NULL;

-- Whom a listing was sent to for their request, who may offer it at the brokerage, and what a temporary member keeps
-- private to the other.
CREATE OR REPLACE VIEW member.shown_listing AS
SELECT r.member_id, f.listing_id
  FROM member.deal_request r
  JOIN member.deal_offer s USING (request_id)
  JOIN listing.offer f ON f.listing_id = s.listing_id
 WHERE r.status <> 'ended' AND (r.lapses_on IS NULL OR r.lapses_on >= listing.today()) AND s.sent AND NOT s.by_member
UNION ALL
SELECT m.member_id, f.listing_id
  FROM listing.offer f
 CROSS JOIN member.deal_brokerage b
  JOIN member.membership_current m ON m.organization_id = b.organization_id
   AND 'offer' = ANY (member.duties(m.kind, m.role))
UNION ALL
SELECT r.member_id, l.listing_id
  FROM member.synthetic_member r
  JOIN member.synthetic_member o ON o.kind = 'temporary' AND o.member_id <> r.member_id
  JOIN listing.listing l ON l.owner_member_id = o.member_id AND l.visibility = 'private'
 WHERE r.kind = 'temporary';
