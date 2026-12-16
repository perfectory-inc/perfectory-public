-- One 시군구's rows of the regulation zones Gold (regulation_zone_stage, root ADR-0375), appended to `built`.
-- Inputs: rz_parcels (the part's served parcels with their polygons), rz_pieces(part, piece_id) (the pieces whose box
-- meets one of theirs), rz_zone_pieces (every zone piece), rz_zones (each zone's words and release).
-- Parameters: @targets@ (TRUE or the targets' PNUs), @scale@ (m² of a squared degree on the equator), @min_share@,
-- @min_area@, @page@, @source_snapshot_id@, @published_at_utc@.
--
-- A parcel's overlap with a zone is the sum over the zone's pieces (they do not overlap one another). The document is
-- Spark's to_json(struct, ignoreNullFields=false): every key, a missing value written null. `row_digest` is
-- sha2(to_json(struct(pnu, regulation_zones_json, zone_total, attached_via)), 256) with Spark's default that leaves a
-- null field out (attached_via is always null here).
INSERT INTO built
WITH parcels AS (
  SELECT pnu, g, ST_Area(g) * @scale@ * cos(radians(lat)) AS area_m2, lat
  FROM (SELECT pnu, g, (ST_YMin(g) + ST_YMax(g)) / 2 AS lat
        FROM (SELECT pnu, ST_CollectionExtract(ST_MakeValid(ST_GeomFromWKB(geometry_wkb)), 3) AS g
              FROM rz_parcels WHERE @targets@)
        WHERE NOT ST_IsEmpty(g))
),
pieces AS (
  SELECT z.layer_code, z.zone_feature_id, z.sigungu_code, ST_GeomFromWKB(z.piece_wkb) AS g
  FROM rz_zone_pieces z WHERE z.piece_id IN (SELECT piece_id FROM rz_pieces)
),
pairs AS (
  SELECT p.pnu, any_value(p.area_m2) AS area_m2, z.layer_code, z.zone_feature_id, z.sigungu_code,
         sum(ST_Area(ST_Intersection(p.g, z.g))) * @scale@ * cos(radians(any_value(p.lat))) AS overlap_m2
  FROM parcels p JOIN pieces z ON ST_Intersects(p.g, z.g)
  GROUP BY p.pnu, z.layer_code, z.zone_feature_id, z.sigungu_code
),
entries AS (
  SELECT c.pnu, w.zone_id, w.layer_code, w.layer_name, w.zone_code, w.zone_name, w.release_date, w.zone_feature_id
  FROM pairs c JOIN rz_zones w USING (layer_code, zone_feature_id, sigungu_code)
  WHERE c.overlap_m2 > 0 AND (c.overlap_m2 >= @min_area@ OR c.overlap_m2 >= c.area_m2 * @min_share@)
),
d AS (
  SELECT pnu,
    to_json({'zones': list({'zone_id': zone_id, 'layer_code': layer_code, 'layer_name': layer_name,
                            'zone_code': zone_code, 'zone_name': zone_name, 'release_date': release_date}
                           ORDER BY layer_code NULLS FIRST, zone_code NULLS FIRST, zone_feature_id NULLS FIRST,
                                    zone_id NULLS FIRST)[1:@page@]})::VARCHAR AS regulation_zones_json,
    CAST(count(*) AS BIGINT) AS zone_total
  FROM entries GROUP BY pnu
)
SELECT pnu, regulation_zones_json, zone_total, CAST(NULL AS VARCHAR) AS attached_via,
       sha256('{"pnu":' || to_json(pnu) || ',"regulation_zones_json":' || to_json(regulation_zones_json)
              || ',"zone_total":' || zone_total || '}') AS row_digest,
       '@source_snapshot_id@' AS source_snapshot_id, '@published_at_utc@' AS published_at_utc
FROM d;
