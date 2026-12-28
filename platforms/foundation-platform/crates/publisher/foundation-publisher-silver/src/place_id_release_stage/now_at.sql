-- The place standing today on the spot of each parcel place that ended: where to look, not the same land.
--
-- A split or a merger carries no id, and the lot a merger went to is often split again the same month, so the
-- records of what became what end in the wrong lot or in none. The ground stays: the place is the one whose lot, in the served edition,
-- holds the marker point of the ended lot's last shape (`parcel_marker_stage::MARKER_POINT_MACRO`), and of a point no lot
-- holds (a gap in the map), the lot that covers most of the shape. None where the served edition draws nothing there.
--
-- Inputs: ended_places(place_id, pnu, closed_in, last_lon, last_lat, now_at), its last three filled from the release
--   before where they still hold; registry_rows; @parcels@, the boundaries of every edition.
-- Parts, split by `-- step:` lines; the stage runs them in its order.

-- step: last_editions
-- The last edition that drew each lot `wanted_shapes(place_id)` names, before the one it was gone from: a number may be another lot's since.
CREATE OR REPLACE TEMP TABLE last_editions AS
SELECT e.place_id, e.pnu, max(s.source_snapshot_id) AS edition
FROM @parcels@ s JOIN ended_places e ON s.pnu = e.pnu
WHERE e.place_id IN (SELECT place_id FROM wanted_shapes) AND s.source_snapshot_id < e.closed_in
  AND (@held@) AND s.geometry_wkb IS NOT NULL
GROUP BY e.place_id, e.pnu;
CREATE OR REPLACE TEMP TABLE last_shapes (place_id VARCHAR, shape GEOMETRY);

-- step: last_shapes
-- One edition at a time, so the others are not read.
INSERT INTO last_shapes
SELECT l.place_id, ST_GeomFromWKB(s.geometry_wkb)
FROM @parcels@ s JOIN last_editions l ON s.pnu = l.pnu
WHERE s.source_snapshot_id = '@edition@' AND l.edition = '@edition@' AND (@held@) AND s.geometry_wkb IS NOT NULL;

-- step: points
UPDATE ended_places SET last_lon = ST_X(p.point), last_lat = ST_Y(p.point)
FROM (SELECT place_id, marker_point(shape) AS point FROM last_shapes) p
WHERE ended_places.place_id = p.place_id;

-- step: lots_at_points
-- Two lots drawn over each other both hold the point: the lower number, so a run repeats.
CREATE OR REPLACE TEMP TABLE lots_now AS
SELECT e.place_id, min(s.pnu) AS pnu
FROM (SELECT pnu, ST_GeomFromWKB(geometry_wkb) AS shape FROM @parcels@
      WHERE source_snapshot_id = '@served@' AND (@held@) AND geometry_wkb IS NOT NULL) s
JOIN (SELECT place_id, ST_Point(last_lon, last_lat) AS point FROM ended_places
      WHERE now_at IS NULL AND last_lon IS NOT NULL) e ON ST_Contains(s.shape, e.point)
GROUP BY e.place_id;

-- step: lots_over_shapes
-- A hundredth of the shape at least: where the land itself is no longer drawn, a neighbour's line still grazes it.
INSERT INTO lots_now
SELECT place_id, arg_max(pnu, {'area': area, 'pnu': pnu}) FROM (
  SELECT e.place_id, s.pnu, ST_Area(ST_Intersection(ST_MakeValid(s.shape), ST_MakeValid(e.shape))) AS area,
         ST_Area(ST_MakeValid(e.shape)) AS whole
  FROM (SELECT pnu, ST_GeomFromWKB(geometry_wkb) AS shape FROM @parcels@
        WHERE source_snapshot_id = '@served@' AND (@held@) AND geometry_wkb IS NOT NULL) s
  JOIN last_shapes e ON ST_Intersects(s.shape, e.shape))
WHERE area >= whole / 100 GROUP BY place_id;

-- step: places
UPDATE ended_places SET now_at = p.parcel_id
FROM lots_now l JOIN (
  SELECT parcel_id, pnu FROM (
    SELECT parcel_id, pnu, status, @newest_row@ AS n FROM registry_rows
    WHERE parcel_id IN (SELECT parcel_id FROM registry_rows WHERE pnu IN (SELECT pnu FROM lots_now)))
  WHERE n = 1 AND status = '@current@') p ON p.pnu = l.pnu
WHERE ended_places.place_id = l.place_id;
