-- The facilities of `f_{facilities}` that may be nearest to a point of each coarse cell of `{cells}`, as
-- ccand_{facilities}(cx, cy, row_key). Inputs: {cells}(cx, cy, …), f_{facilities}(row_key, lat, lon, …).
-- Parameter: {coarse} (the cell size in degrees).
--
-- Candidates by the triangle inequality: every parcel p of a cell with centre o has
-- d(o, f*) <= d(p, f*) + d(o, p) <= d(p, f0) + d(o, p) <= d(o, f0) + 2 d(o, p) <= d(o, f0) + diagonal
-- for its nearest facility f* and any facility f0, so a cell's candidates are the facilities within
-- (the one nearest its centre) + (its diagonal) of its centre, plus 2 m for the spheroid's rounding.
-- Coarse cells first; a fine cell takes its candidates from its coarse cell's (fine_candidates.sql). Every
-- facility at the nearest distance is a candidate, so the tie rule (nearest.sql) sees all of them.
CREATE OR REPLACE TABLE ccand_{facilities} AS
WITH cc AS (
  SELECT DISTINCT cx, cy, (cx + 0.5) * {coarse} AS lon, (cy + 0.5) * {coarse} AS lat FROM {cells}
),
cd AS (
  SELECT cc.cx, cc.cy, f.row_key, nearby_spheroid_m(cc.lon, cc.lat, f.lon, f.lat) AS d,
         nearby_spheroid_m(cc.cx * {coarse}, cc.cy * {coarse}, (cc.cx + 1) * {coarse}, (cc.cy + 1) * {coarse}) AS diagonal
  FROM cc CROSS JOIN f_{facilities} f
)
SELECT cx, cy, row_key FROM (SELECT *, min(d) OVER (PARTITION BY cx, cy) AS d0 FROM cd)
WHERE d <= d0 + diagonal + 2;
