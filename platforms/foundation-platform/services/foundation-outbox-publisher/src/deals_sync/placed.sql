-- The standing deals of the kinds told on parcels inside an industrial complex, each once with the parcels it may be on.
--
-- Inputs: deal_places (place_id, the number it shows, lat, lon: the parcels whose marker point a complex takes in),
-- placed_official (place_id: the parcels the government's record says are in 산업단지), placed_kinds (dataset_slug, kind),
-- placed_documents (place_id, real_transaction_json: the current documents of these parcels, each deal of them named).
--
-- Output: placed_deals, a deal a row: its fields, what is told of each deal, `candidates` (how many places it may have been,
-- one when its lot number is whole) and `spots` (the parcels of those places that lie in a complex: the place's number, how
-- many parcels the place has, the parcel's point, and whether the government's record says 산업단지).
-- Which complex, or whether every parcel is in it, is the reader's to work out from the boundary.

CREATE OR REPLACE TEMP TABLE placed_rows AS
SELECT d.place_id, k.kind, unnest(d.deal)
FROM (
  -- Strict: a field the documents call otherwise is an error, not a deal without it.
  SELECT place_id, unnest(from_json_strict(json_extract(real_transaction_json, '$.transactions'),
    '[{"row_key":"VARCHAR","dataset_slug":"VARCHAR","deal_date":"DATE","deal_amount_10k_krw":"BIGINT","land_area_m2":"DOUBLE","building_area_m2":"DOUBLE","building_type":"VARCHAR","building_use":"VARCHAR","land_use":"VARCHAR","jimok":"VARCHAR","build_year":"INTEGER","floor":"VARCHAR","jibun_raw":"VARCHAR","share_dealing_type":"VARCHAR","cancelled":"BOOLEAN","place_identity_grade":"VARCHAR","place_candidate_count":"INTEGER","place_lots":["VARCHAR"]}]')) AS deal
  FROM placed_documents
) d
JOIN placed_kinds k ON k.dataset_slug = d.deal.dataset_slug
WHERE d.deal.cancelled IS NOT TRUE AND d.deal.deal_date IS NOT NULL AND d.deal.deal_amount_10k_krw IS NOT NULL;

CREATE TEMP TABLE placed_deals AS
WITH spotted AS (
  SELECT r.*, p.pnu, p.lat, p.lon, left(p.pnu, 10) AS legal_dong_code, o.place_id IS NOT NULL AS official,
         dense_rank() OVER (PARTITION BY row_key, legal_dong_code
                            ORDER BY coalesce(r.place_lots::VARCHAR, r.place_id)) AS candidate
  FROM placed_rows r JOIN deal_places p USING (place_id) LEFT JOIN placed_official o USING (place_id)
)
SELECT @fields@, legal_dong_code,
       any_value(coalesce(place_candidate_count, 1)) AS candidates,
       list({'candidate': candidate, 'lots': coalesce(len(place_lots), 1), 'lat': lat, 'lon': lon, 'official': official}
            ORDER BY candidate, pnu) AS spots,
       @told@
FROM spotted
GROUP BY row_key, @fields@, legal_dong_code
ORDER BY kind, legal_dong_code, deal_date DESC, @fields@, row_key;
