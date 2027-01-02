-- What a listing's card says beside its price and areas: its hoists and cranes, so many of each load; and how many others
-- stand on its first parcel, which an agent asks its owner about. Counted are those anyone sees and those that may be
-- sent: one another office shows to businesses alone is not told of.
CREATE OR REPLACE VIEW listing.offer AS
SELECT l.listing_id,
       CASE WHEN l.organization_id = b.organization_id THEN 'platform_brokerage' ELSE 'direct' END AS handled_by,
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
           AND (n.visibility = 'public' OR n.organization_id = b.organization_id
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
        OR (l.organization_kind = 'business' AND l.visibility IN ('public', 'verified_business')));
