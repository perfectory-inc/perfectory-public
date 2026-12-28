-- Where each parcel a listing names is today: the place standing on its spot, in the listing's order, the parcel's own
-- while it stands or when the registry names none there, and null before it has one. A listing is found by it alone, on a
-- parcel, on the map and beside the others there: a number changes, and land is divided and merged.
SET LOCAL lock_timeout = '10s';

-- The service writes it as it reads the land (place::values), and reads every listing that is not over after this deploy.
ALTER TABLE listing.listing ADD COLUMN now_at text[] NOT NULL DEFAULT '{}';
UPDATE listing.listing SET now_at = ARRAY(
    SELECT parcel->>'place_id' FROM jsonb_array_elements(body->'parcels') WITH ORDINALITY AS named (parcel, at) ORDER BY at);
CREATE INDEX listing_now_at ON listing.listing USING gin (now_at);
DROP INDEX listing.listing_at_number, listing.listing_at_parcel;

-- As before; the others on its parcel are those on any of its parcels now.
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
         WHERE n.now_at && l.now_at
           AND n.listing_id <> l.listing_id AND n.publication = 'published'
           AND (n.contract_ends_on IS NULL OR n.contract_ends_on >= listing.today())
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
   AND (l.contract_ends_on IS NULL OR l.contract_ends_on >= listing.today())
   AND (l.lapses_on IS NULL OR l.lapses_on >= listing.today());
