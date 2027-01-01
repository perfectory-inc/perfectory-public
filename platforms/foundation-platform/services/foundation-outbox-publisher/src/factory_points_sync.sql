-- The registered factories as points of their parcels, and how many of each 법정동 have no industry or no point.
--
-- Inputs: point_industries (code: the five-digit codes of the contract), point_register (the current rows of the
-- factories) and the current marker points of the parcels they stand on (@points@: the place, its number, its point).

CREATE OR REPLACE TEMP TABLE point_factories AS
SELECT f.legal_dong_code, f.in_complex, f.factory_count,
       -- 0 not known, 1 under 10, 2 under 50, 3 under 300, 4 the rest.
       (CASE WHEN worker_count IS NULL THEN 0 WHEN worker_count < 10 THEN 1 WHEN worker_count < 50 THEN 2
             WHEN worker_count < 300 THEN 3 ELSE 4 END)::TINYINT AS size,
       list_intersect(from_json(f.industry_codes_json, '["VARCHAR"]'), (SELECT list(code) FROM point_industries)) AS industries,
       m.pnu, round(m.marker_lat, 6) AS lat, round(m.marker_lon, 6) AS lon
FROM point_register f LEFT JOIN (SELECT * FROM (@points@) WHERE marker_lat IS NOT NULL) m USING (place_id);

-- A factory that reports two industries is counted under each; one of none is under null.
CREATE OR REPLACE TEMP TABLE factory_points AS
SELECT industry, pnu, lat, lon, size, in_complex, sum(factory_count)::INTEGER AS factories
FROM (
  SELECT * EXCLUDE (industries), unnest(CASE WHEN len(industries) > 0 THEN industries ELSE [NULL] END) AS industry
  FROM point_factories
  WHERE pnu IS NOT NULL
)
GROUP BY ALL
ORDER BY industry NULLS FIRST, pnu, size, in_complex;

-- Under its 시군구's code, or under null, where that is all its address says.
CREATE OR REPLACE TEMP TABLE factory_regions AS
SELECT legal_dong_code AS code,
       coalesce(sum(factory_count) FILTER (len(industries) = 0), 0)::INTEGER AS unknown_industry,
       coalesce(sum(factory_count) FILTER (pnu IS NULL), 0)::INTEGER AS unplaced
FROM point_factories
GROUP BY 1
ORDER BY 1;
