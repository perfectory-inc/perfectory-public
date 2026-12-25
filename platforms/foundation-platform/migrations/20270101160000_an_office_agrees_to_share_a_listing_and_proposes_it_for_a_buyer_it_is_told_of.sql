-- A local office is told what a buyer looks for, never who they are, and proposes a listing of its own for them. Agreeing
-- to sell a listing together with the platform's brokerage is a fact of the listing; so is a proposal, for one write makes
-- both or neither.

ALTER TABLE listing.listing_version ADD COLUMN co_brokerage boolean NOT NULL DEFAULT false;
ALTER TABLE listing.listing ADD COLUMN co_brokerage boolean NOT NULL DEFAULT false;
ALTER TABLE listing.listing ADD CONSTRAINT an_office_shares_what_others_may_see
    CHECK (NOT co_brokerage OR (organization_kind = 'brokerage' AND visibility IN ('public', 'verified_business'))) NOT VALID;

-- Where an office works: 시도 (two digits) and 시군구 (five). Only added to, the newest holds.
CREATE TABLE member.activity_area_version (
    organization_id uuid NOT NULL REFERENCES member.organization (organization_id),
    version integer NOT NULL CHECK (version >= 1),
    areas text[] NOT NULL CHECK (cardinality(areas) >= 1 AND array_to_string(areas, ',') ~ '^[0-9]{2}([0-9]{3})?(,[0-9]{2}([0-9]{3})?)*$'),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, version)
);
-- An office that never said works in the 시군구 it is in.
CREATE VIEW member.activity_area AS
SELECT o.organization_id,
       coalesce((SELECT v.areas FROM member.activity_area_version v WHERE v.organization_id = o.organization_id
                  ORDER BY v.version DESC LIMIT 1), ARRAY[o.sigungu_code]) AS areas
  FROM member.organization o WHERE o.kind = 'brokerage';

-- Which offices an agent told of a request, once each. An office knows it by lead_id alone: whose request it is, or its
-- number, is nothing it reads. It goes with the request.
CREATE TABLE member.deal_lead (
    lead_id uuid PRIMARY KEY,
    request_id uuid NOT NULL REFERENCES member.deal_request (request_id) ON DELETE CASCADE,
    organization_id uuid NOT NULL REFERENCES member.organization (organization_id),
    told_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT an_office_is_told_once UNIQUE (request_id, organization_id)
);
CREATE INDEX deal_lead_of_an_office ON member.deal_lead (organization_id, lead_id DESC);

-- Whether an office may propose for a lead now, for the listing service, which learns no more of it.
CREATE VIEW member.office_lead AS
SELECT d.lead_id, d.organization_id,
       r.status IN ('received', 'working')
           AND EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = r.member_id)
           AND NOT EXISTS (SELECT FROM member.deal_again a WHERE a.request_id = r.request_id) AS open
  FROM member.deal_lead d JOIN member.deal_request r USING (request_id);

-- A listing an office proposed for a lead of its own, once. The lead goes with its request, and this with the lead: nothing
-- is left that a buyer who is gone was proposed something.
CREATE TABLE listing.proposal (
    lead_id uuid NOT NULL REFERENCES member.deal_lead (lead_id) ON DELETE CASCADE,
    listing_id uuid NOT NULL REFERENCES listing.listing (listing_id) ON DELETE CASCADE,
    proposed_at timestamptz NOT NULL DEFAULT now(),
    written_tx xid8 NOT NULL DEFAULT pg_current_xact_id(),
    PRIMARY KEY (lead_id, listing_id)
);
CREATE INDEX proposal_of_a_listing ON listing.proposal (listing_id);
CREATE INDEX proposal_written ON listing.proposal (written_tx);
CREATE VIEW listing.proposed AS SELECT lead_id, listing_id, proposed_at, written_tx FROM listing.proposal;

-- An agent tells the offices: a widening.
ALTER TABLE member.deal_request_step
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT deal_request_step_kind_check,
    ADD CONSTRAINT deal_request_step_kind_check CHECK (kind IN ('asked', 'changed', 'assigned', 'called', 'sent', 'unsent',
        'answered', 'seller_refused', 'listed', 'offices_told', 'contracted', 'sale_signed', 'sale_broken', 'next_contact',
        'memo', 'agreed', 'ended')) NOT VALID;

-- What may be sent to a buyer has the listings offices agreed to share too. One whose office agrees no more is sent, shown
-- and written about no more, from the next read on.
CREATE OR REPLACE VIEW listing.offer AS
SELECT l.listing_id,
       CASE WHEN l.organization_id = b.organization_id THEN 'platform_brokerage' WHEN l.co_brokerage THEN 'co_broker'
            ELSE 'direct' END AS handled_by,
       l.visibility, l.pnu, l.address, l.filterable->>'category' AS category, l.filterable->>'deal_type' AS deal_type,
       l.price_krw, l.area_m2, l.floor_area_m2,
       -- The edge serves the photos of a public listing alone.
       CASE WHEN l.visibility = 'public' THEN l.body #>> '{photos,0}' END AS photo,
       (SELECT coalesce(jsonb_agg(hoist ORDER BY hoist.capacity_ton DESC NULLS LAST, hoist.lifting_type), '[]')
          FROM (SELECT one->>'lifting_type' AS lifting_type, (one->>'capacity_ton')::float8 AS capacity_ton, count(*) AS count
                  FROM jsonb_path_query(l.body, '$.spaces[*].facilities.hoist_cranes[*]') one GROUP BY 1, 2) hoist) AS hoists,
       (SELECT count(*) FROM listing.listing n
         WHERE n.body->'parcels' @> jsonb_build_array(jsonb_build_object('place_id', l.place_id))
           AND n.listing_id <> l.listing_id AND n.publication = 'published'
           AND (n.visibility = 'public' OR n.organization_id = b.organization_id OR n.co_brokerage
                OR (n.organization_kind = 'business' AND n.visibility = 'verified_business'))
           AND CASE WHEN n.organization_id IS NOT NULL
                    THEN EXISTS (SELECT FROM member.organization_open p WHERE p.organization_id = n.organization_id)
                    ELSE n.owner_member_id IS NULL
                         OR EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = n.owner_member_id) END) AS others_on_parcel
  FROM listing.listing l
  JOIN member.organization_open o USING (organization_id)
 CROSS JOIN member.deal_brokerage b
 WHERE l.publication = 'published'
   AND (l.organization_id = b.organization_id
        OR ((l.organization_kind = 'business' OR l.co_brokerage) AND l.visibility IN ('public', 'verified_business')))
   AND NOT EXISTS (SELECT FROM listing.contract_over c WHERE c.listing_id = l.listing_id);
