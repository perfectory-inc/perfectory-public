-- The facilities of `f_{facilities}` that may be nearest to a point of each fine cell of `{cells}`, as
-- fcand_{facilities}(fx, fy, row_key), by coarse_candidates.sql's rule. A fine cell of a coarse cell that
-- ccand_{facilities} does not hold has none. Inputs: {cells}(cx, cy, fx, fy), f_{facilities}, ccand_{facilities}.
-- Parameter: {fine} (the cell size in degrees).
CREATE OR REPLACE TABLE fcand_{facilities} AS
WITH fc AS (
  SELECT DISTINCT cx, cy, fx, fy, (fx + 0.5) * {fine} AS lon, (fy + 0.5) * {fine} AS lat FROM {cells}
),
fd AS (
  SELECT fc.fx, fc.fy, f.row_key, nearby_spheroid_m(fc.lon, fc.lat, f.lon, f.lat) AS d,
         nearby_spheroid_m(fc.fx * {fine}, fc.fy * {fine}, (fc.fx + 1) * {fine}, (fc.fy + 1) * {fine}) AS diagonal
  FROM fc JOIN ccand_{facilities} USING (cx, cy) JOIN f_{facilities} f USING (row_key)
)
SELECT DISTINCT fx, fy, row_key FROM (SELECT *, min(d) OVER (PARTITION BY fx, fy) AS d0 FROM fd)
WHERE d <= d0 + diagonal + 2;
