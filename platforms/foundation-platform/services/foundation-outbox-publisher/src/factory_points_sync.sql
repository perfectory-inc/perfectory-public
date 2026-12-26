-- The registered factories as points of their parcels, and how many of each 법정동 have no industry or no point.
--
-- Inputs: point_industries (code: the five-digit codes of the contract), point_codes (code, current_code: every 법정동
-- code a parcel may stand under and the one in force), and the current rows of the factories (@factories@), of the
-- parcels they stand on (@parcels@) and of those parcels' marker points (@points@).

CREATE OR REPLACE TEMP TABLE point_parcels AS
SELECT place_id, min(coalesce(c.current_code, left(p.pnu, 10)) || substr(p.pnu, 11)) AS pnu
FROM (@parcels@) p LEFT JOIN point_codes c ON c.code = left(p.pnu, 10)
WHERE place_id IS NOT NULL
GROUP BY 1;

-- Every number the marker of such a parcel may stand under: it keeps the one it was drawn with.
CREATE OR REPLACE TEMP TABLE point_held AS
SELECT coalesce(c.code, left(p.pnu, 10)) || substr(p.pnu, 11) AS held, p.pnu, p.place_id
FROM point_parcels p LEFT JOIN point_codes c ON c.current_code = left(p.pnu, 10);

CREATE OR REPLACE TEMP TABLE point_factories AS
WITH spots AS (
  SELECT h.place_id, h.pnu,
         -- One under the code in force before one a former code left.
         arg_min({'lat': round(marker_lat, 6), 'lon': round(marker_lon, 6)}, h.held <> h.pnu) AS at
  FROM (@points@) m JOIN point_held h ON h.held = m.pnu
  WHERE marker_lat IS NOT NULL
  GROUP BY 1, 2
)
SELECT f.legal_dong_code, f.in_complex, f.factory_count,
       -- 0 not known, 1 under 10, 2 under 50, 3 under 300, 4 the rest.
       (CASE WHEN worker_count IS NULL THEN 0 WHEN worker_count < 10 THEN 1 WHEN worker_count < 50 THEN 2
             WHEN worker_count < 300 THEN 3 ELSE 4 END)::TINYINT AS size,
       list_intersect(from_json(f.industry_codes_json, '["VARCHAR"]'), (SELECT list(code) FROM point_industries)) AS industries,
       s.pnu, s.at.lat AS lat, s.at.lon AS lon
FROM (@factories@) f LEFT JOIN spots s USING (place_id);

-- A factory that reports two industries is counted under each; one of none is under null.
CREATE TABLE points_file.@points_table@ AS
SELECT industry, pnu, lat, lon, size, in_complex, sum(factory_count)::INTEGER AS factories
FROM (
  SELECT * EXCLUDE (industries), unnest(CASE WHEN len(industries) > 0 THEN industries ELSE [NULL] END) AS industry
  FROM point_factories
  WHERE pnu IS NOT NULL
)
GROUP BY ALL
ORDER BY industry NULLS FIRST, pnu, size, in_complex;

-- Under its 시군구's code, or under null, where that is all its address says.
CREATE TABLE points_file.@regions_table@ AS
SELECT legal_dong_code AS code,
       coalesce(sum(factory_count) FILTER (len(industries) = 0), 0)::INTEGER AS unknown_industry,
       coalesce(sum(factory_count) FILTER (pnu IS NULL), 0)::INTEGER AS unplaced
FROM point_factories
GROUP BY 1
ORDER BY 1;
