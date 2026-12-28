-- The standing deals of the files' kinds on parcels inside an industrial complex, each once with the parcels it may be on.
--
-- Inputs: deal_places (place_id, the number it shows, lat, lon: the parcels whose marker point a complex takes in),
-- place_numbers (every number each of them has had), placed_kinds (dataset_slug, kind), and the current rows of the
-- parcels' documents (@documents@) and zoning lines (@zonings@), each read for these parcels alone.
--
-- Output: @target@, a deal a row: its fields, what a file says of each deal, `candidates` (how many places it may have been, one when its lot number is
-- whole; null when the document does not say) and `spots` (the parcels of those places that lie in a complex: the place's
-- number, how many parcels the place has, the parcel's point, and whether the government's record says 산업단지).
-- Which complex, or whether every parcel is in it, is the reader's to work out from the boundary.

CREATE OR REPLACE TEMP TABLE placed_official AS
SELECT DISTINCT n.place_id
FROM (@zonings@) z JOIN place_numbers n USING (pnu)
-- 1 포함, 2 저촉; 3 is 접함, a parcel only beside it.
WHERE z.inclusion_code IN ('1', '2') AND (@official@);

CREATE OR REPLACE TEMP TABLE placed_rows AS
SELECT d.place_id, k.kind, unnest(d.deal)
FROM (
  SELECT place_id, unnest(from_json(json_extract(real_transaction_json, '$.transactions'),
    '[{"dataset_slug":"VARCHAR","deal_date":"DATE","deal_amount_10k_krw":"BIGINT","land_area_m2":"DOUBLE","building_area_m2":"DOUBLE","building_type":"VARCHAR","building_use":"VARCHAR","land_use":"VARCHAR","jimok":"VARCHAR","build_year":"INTEGER","floor":"VARCHAR","jibun_raw":"VARCHAR","share_dealing_type":"VARCHAR","cancelled":"BOOLEAN","place_identity_grade":"VARCHAR","place_candidate_count":"INTEGER","place_lots":["VARCHAR"]}]')) AS deal
  FROM (@documents@)
) d
JOIN placed_kinds k ON k.dataset_slug = d.deal.dataset_slug
WHERE d.deal.cancelled IS NOT TRUE AND d.deal.deal_date IS NOT NULL AND d.deal.deal_amount_10k_krw IS NOT NULL;

-- A document names no deal: two entries are of one deal when they say the same of it, and the second of two alike on one
-- parcel is another deal (parcels of one size sold on one day for one price).
CREATE TABLE @target@ AS
WITH alike AS (
  SELECT r.*, p.pnu, p.lat, p.lon, left(p.pnu, 10) AS legal_dong_code, coalesce(r.place_lots::VARCHAR, r.place_id) AS place,
         row_number() OVER (PARTITION BY @fields@, legal_dong_code, r.place_id, place ORDER BY r.place_identity_grade) AS copy
  FROM placed_rows r JOIN deal_places p USING (place_id)
),
spotted AS (
  SELECT a.*, o.place_id IS NOT NULL AS official,
         dense_rank() OVER (PARTITION BY @fields@, legal_dong_code, copy ORDER BY place) AS candidate
  FROM alike a LEFT JOIN placed_official o USING (place_id)
)
SELECT @fields@, legal_dong_code,
       -- A document of the rules before the count was told lists a masked lot's candidates and not how many: not known.
       any_value(coalesce(place_candidate_count, CASE WHEN NOT starts_with(place_identity_grade, 'inferred') THEN 1 END)) AS candidates,
       list({'candidate': candidate, 'lots': coalesce(len(place_lots), 1), 'lat': lat, 'lon': lon, 'official': official}
            ORDER BY candidate, pnu) AS spots,
       @told@
FROM spotted
GROUP BY @fields@, legal_dong_code, copy
ORDER BY kind, legal_dong_code, deal_date DESC, @fields@, copy;
