-- The nearest facility of kind {kind} to every parcel of `sp` (one 시도), exactly, on the WGS84 spheroid.
-- Inputs: sp(pnu, lon, lat, cx, cy, fx, fy), f_{kind}(row_key, lat, lon, {fields}) and fcand_{kind}(fx, fy,
-- row_key), the facilities that may be nearest in each fine cell of sp (coarse_candidates.sql,
-- fine_candidates.sql). Parameters: {fields_of_f}, {struct_fields}, {fields_order}.
--
-- The tie rule (owner 2026-11-12): the nearest by distance, then the
-- facility's stable id (`row_key`). Sedona's ST_KNN (k = 1) broke an equal-distance tie arbitrarily.
-- The words of the facility close the order only for the rows of one key that tie as current rows.
CREATE OR REPLACE TABLE n_{kind} AS
WITH pd AS (
  SELECT p.pnu, f.row_key, {fields_of_f}, nearby_spheroid_m(p.lon, p.lat, f.lon, f.lat) AS d
  FROM sp p JOIN fcand_{kind} USING (fx, fy) JOIN f_{kind} f USING (row_key)
)
SELECT pnu, {{struct_fields}, 'distance_m': CAST(round(d) AS BIGINT)} AS {kind}
FROM (SELECT *, row_number() OVER (PARTITION BY pnu ORDER BY d, row_key, {fields_order}) AS nearest FROM pd)
WHERE nearest = 1;
