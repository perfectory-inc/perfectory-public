-- 땅마다 토지특성 하나.
WITH said AS (
  SELECT
    place_id,
    nullif(trim(land_use_situation), '') AS situation,
    nullif(trim(terrain_height), '') AS height,
    nullif(trim(terrain_shape), '') AS shape,
    nullif(trim(road_contact), '') AS road
  FROM characteristics
)
SELECT
  place_id,
  one_value(situation) AS land_use_situation,
  one_value(height) AS terrain_height,
  one_value(shape) AS terrain_shape,
  one_value(road) AS road_contact,
  [
    if_disagrees('land_use_situation', situation),
    if_disagrees('terrain_height', height),
    if_disagrees('terrain_shape', shape),
    if_disagrees('road_contact', road)
  ] AS disagrees
FROM said
GROUP BY place_id
