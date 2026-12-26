-- The standing deals of the files' kinds on parcels inside an industrial complex, each once with the parcels it may be on.
--
-- Inputs: complex_shapes (complex_id, wkb), placed_codes (code, current_code: every 법정동 code a parcel may stand
-- under and the one in force), placed_kinds (dataset_slug, kind), and the current rows of the parcels' marker points
-- (@points@), documents (@documents@) and zoning lines (@zonings@), each read for the parcels its own list names.
--
-- Output: @target@, a deal a row: its fields, `candidates` (how many places it may have been, one when its lot number is
-- whole; null when the document does not say) and `spots` (the parcels of those places that lie in a complex: the place's
-- number, how many parcels the place has, the parcel's point, and whether the government's record says 산업단지).
-- Which complex, or whether every parcel is in it, is the reader's to work out from the boundary.

-- A parcel any of whose points was inside one: its current point is asked again below.
CREATE OR REPLACE TEMP TABLE placed_touched AS
SELECT DISTINCT p.pnu
FROM @every_point@ p
JOIN (SELECT ST_GeomFromWKB(wkb) AS shape FROM complex_shapes) s ON ST_Contains(s.shape, ST_Point(p.marker_lon, p.marker_lat));

CREATE OR REPLACE TEMP TABLE placed_parcels AS
WITH points AS (
  SELECT coalesce(c.current_code, left(p.pnu, 10)) || substr(p.pnu, 11) AS pnu,
         -- One under the code in force before one a former code left.
         arg_min({'lat': round(marker_lat, 6), 'lon': round(marker_lon, 6)}, c.current_code IS DISTINCT FROM left(p.pnu, 10)) AS at
  FROM (@points@) p LEFT JOIN placed_codes c ON c.code = left(p.pnu, 10)
  GROUP BY 1
)
SELECT DISTINCT p.pnu, p.at.lat AS lat, p.at.lon AS lon
FROM points p
JOIN (SELECT ST_GeomFromWKB(wkb) AS shape FROM complex_shapes) s ON ST_Contains(s.shape, ST_Point(p.at.lon, p.at.lat));

-- Every number the parcels' rows may stand under: a table not built since a code moved holds the former one.
CREATE OR REPLACE TEMP TABLE placed_held AS
SELECT coalesce(c.code, left(p.pnu, 10)) || substr(p.pnu, 11) AS held, p.pnu
FROM placed_parcels p LEFT JOIN placed_codes c ON c.current_code = left(p.pnu, 10);

CREATE OR REPLACE TEMP TABLE placed_official AS
SELECT DISTINCT h.pnu
FROM (@zonings@) z JOIN placed_held h ON h.held = z.pnu
-- 1 포함, 2 저촉; 3 is 접함, a parcel only beside it.
WHERE z.inclusion_code IN ('1', '2') AND (@official@);

CREATE OR REPLACE TEMP TABLE placed_rows AS
SELECT h.pnu, k.kind, unnest(d.deal)
FROM (
  SELECT pnu, unnest(from_json(json_extract(real_transaction_json, '$.transactions'),
    '[{"dataset_slug":"VARCHAR","deal_date":"DATE","deal_amount_10k_krw":"BIGINT","land_area_m2":"DOUBLE","building_area_m2":"DOUBLE","building_type":"VARCHAR","building_use":"VARCHAR","land_use":"VARCHAR","jimok":"VARCHAR","build_year":"INTEGER","floor":"VARCHAR","jibun_raw":"VARCHAR","share_dealing_type":"VARCHAR","cancelled":"BOOLEAN","place_identity_grade":"VARCHAR","place_candidate_count":"INTEGER","place_lots":["VARCHAR"]}]')) AS deal
  FROM (@documents@)
) d
JOIN placed_held h ON h.held = d.pnu
JOIN placed_kinds k ON k.dataset_slug = d.deal.dataset_slug
WHERE d.deal.cancelled IS NOT TRUE AND d.deal.deal_date IS NOT NULL AND d.deal.deal_amount_10k_krw IS NOT NULL;

-- A document names no deal: two entries are of one deal when they say the same of it, and the second of two alike on one
-- parcel is another deal (parcels of one size sold on one day for one price).
CREATE TABLE @target@ AS
WITH alike AS (
  SELECT *, left(pnu, 10) AS legal_dong_code, coalesce(place_lots, [pnu]) AS place,
         row_number() OVER (PARTITION BY @fields@, legal_dong_code, pnu, place ORDER BY place_identity_grade) AS copy
  FROM placed_rows
),
spotted AS (
  SELECT a.*, p.lat, p.lon, o.pnu IS NOT NULL AS official,
         dense_rank() OVER (PARTITION BY @fields@, legal_dong_code, copy ORDER BY place) AS candidate
  FROM alike a JOIN placed_parcels p USING (pnu) LEFT JOIN placed_official o USING (pnu)
)
SELECT @fields@, legal_dong_code,
       -- A document of the rules before the count was told lists a masked lot's candidates and not how many: not known.
       any_value(coalesce(place_candidate_count, CASE WHEN NOT starts_with(place_identity_grade, 'inferred') THEN 1 END)) AS candidates,
       list({'candidate': candidate, 'lots': len(place), 'lat': lat, 'lon': lon, 'official': official} ORDER BY candidate, pnu) AS spots
FROM spotted
GROUP BY @fields@, legal_dong_code, copy
ORDER BY kind, legal_dong_code, deal_date DESC, @fields@, copy;
