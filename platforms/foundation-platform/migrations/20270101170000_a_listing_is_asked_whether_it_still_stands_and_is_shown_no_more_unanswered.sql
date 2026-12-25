-- Whether a listing is offered still: its lister is asked, and one nobody answers for is shown no more until they do.

-- The day it is, where the listings are: what ends or begins with a day is read against this alone.
CREATE FUNCTION listing.today() RETURNS date LANGUAGE sql STABLE PARALLEL SAFE
    RETURN (now() AT TIME ZONE 'Asia/Seoul')::date;

-- Of a published listing: the day its lister is asked next, since when a question waits for an answer, and the last day
-- it is shown without one. What starts them anew is written with the version or the answer that does
-- (store::commit_in, validity). No state: hidden is read against the day. No index: the daily run writes many.
ALTER TABLE listing.listing ADD COLUMN ask_on date, ADD COLUMN asked_at timestamptz, ADD COLUMN lapses_on date;
-- As a listing put out now (x-listing.validity.first_ask_days).
UPDATE listing.listing SET ask_on = (published_at AT TIME ZONE 'Asia/Seoul')::date
       + CASE organization_kind WHEN 'brokerage' THEN 30 ELSE 7 END
 WHERE publication = 'published';

-- That it is offered still, as its lister said, and when to ask next. Who said it is in the audit log.
CREATE TABLE listing.validity_answer (
    answer_id uuid PRIMARY KEY,
    listing_id uuid NOT NULL REFERENCES listing.listing (listing_id) ON DELETE CASCADE,
    answered_at timestamptz NOT NULL DEFAULT now(),
    ask_next_on date NOT NULL
);
CREATE INDEX validity_answer_of_a_listing ON listing.validity_answer (listing_id, answered_at);

-- What the daily run told of a listing: that its lister is asked, or that it is shown no more.
CREATE TABLE listing.validity_notice (
    listing_id uuid NOT NULL REFERENCES listing.listing (listing_id) ON DELETE CASCADE,
    said text NOT NULL CHECK (said IN ('asked', 'lapsed')),
    said_at timestamptz NOT NULL DEFAULT now(),
    written_tx xid8 NOT NULL DEFAULT pg_current_xact_id(),
    PRIMARY KEY (listing_id, said_at, said)
);
CREATE INDEX validity_notice_written ON listing.validity_notice (written_tx);
CREATE VIEW listing.validity_news AS
SELECT n.listing_id, n.said, n.said_at, n.written_tx, l.organization_id, l.organization_kind, l.owner_member_id,
       l.body->>'category' AS category, listing.address_end(l.address) AS address
  FROM listing.validity_notice n JOIN listing.listing l USING (listing_id);

CREATE OR REPLACE VIEW listing.contract_over AS
SELECT listing_id, from_version FROM listing.entrusted WHERE ends_on < listing.today();

-- What the buyers the brokerage's agent spoke with, and who asked or said so within a month, look for; not who they are.
-- An owner is told whether one would have their listing.
CREATE VIEW member.buyer_wants AS
SELECT r.conditions
  FROM member.deal_request r JOIN member.acting_member USING (member_id)
 WHERE r.side = 'buy' AND r.status IN ('received', 'working')
   AND NOT EXISTS (SELECT FROM member.deal_again a WHERE a.request_id = r.request_id)
   AND EXISTS (SELECT FROM member.deal_request_step s WHERE s.request_id = r.request_id AND s.kind = 'called'
                  AND s.detail->'reached' = 'true')
   AND EXISTS (SELECT FROM member.deal_request_step s WHERE s.request_id = r.request_id AND s.actor = 'member'
                  AND s.recorded_at > now() - interval '30 days');

-- What is told of the listings that are out is told of none nobody answers for.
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
           AND (n.lapses_on IS NULL OR n.lapses_on >= listing.today())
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
   AND NOT EXISTS (SELECT FROM listing.contract_over c WHERE c.listing_id = l.listing_id)
   AND (l.lapses_on IS NULL OR l.lapses_on >= listing.today());

CREATE OR REPLACE VIEW listing.contactable AS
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
        OR EXISTS (SELECT FROM member.shown_listing s WHERE s.listing_id = l.listing_id AND s.member_id = m.member_id))
   AND NOT EXISTS (SELECT FROM listing.contract_over c WHERE c.listing_id = l.listing_id)
   AND (l.lapses_on IS NULL OR l.lapses_on >= listing.today());

CREATE OR REPLACE VIEW listing.spoken_of AS
SELECT listing_id, filterable->>'category' AS category, address, publication = 'published' AND NOT over AS published,
       -- The edge serves the photos of a public listing alone.
       CASE WHEN publication = 'published' AND NOT over AND visibility = 'public' THEN body #>> '{photos,0}' END AS photo
  FROM listing.listing l
 CROSS JOIN LATERAL (SELECT EXISTS (SELECT FROM listing.contract_over c WHERE c.listing_id = l.listing_id)
                              OR coalesce(l.lapses_on < listing.today(), false) AS over) contract;
