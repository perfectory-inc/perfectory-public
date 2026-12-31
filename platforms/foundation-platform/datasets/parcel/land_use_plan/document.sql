-- 땅마다 토지이용계획. 줄마다 용도지역으로 보이거나 그 밖의 규제로 보인다.
WITH line AS (
  SELECT DISTINCT
    place_id,
    zone_code,
    nullif(trim(zone_name), '') AS zone_name,
    inclusion_code,
    CASE inclusion_code WHEN '1' THEN '포함' WHEN '2' THEN '저촉' WHEN '3' THEN '접함' END AS inclusion,
    nullif(trim(remark), '') AS remark
  FROM zonings
),
zone AS (
  -- 접하기만 한 용도지역은 이 땅의 것이 아니다. 한 코드가 포함이면서 저촉이면 포함이다.
  SELECT
    place_id,
    zone_code,
    one_value(zone_name) AS zone_name,
    min(inclusion_code) AS inclusion_code,
    arg_min(inclusion, inclusion_code) AS inclusion,
    if_disagrees('zones.zone_name', zone_name) AS disagrees
  FROM line SEMI JOIN zone_anchors USING (zone_code)
  WHERE inclusion_code IN ('1', '2')
  GROUP BY place_id, zone_code
),
zoned AS (
  SELECT
    place_id,
    -- 001 로 끝나는 코드는 도시지역처럼 더 자세한 용도지역을 묶은 이름이다.
    first({'zone_code': zone_code, 'zone_name': zone_name} ORDER BY
      coalesce(zone_name = main_name, false) DESC, ends_with(zone_code, '001'), zone_code)
      FILTER (WHERE inclusion_code = '1') AS main_zone,
    list({'zone_code': zone_code, 'zone_name': zone_name, 'inclusion': inclusion} ORDER BY inclusion_code, zone_code) AS zones,
    list(disagrees) AS disagrees
  FROM zone
  LEFT JOIN (SELECT place_id, one_value(nullif(trim(zone_name_1), '')) AS main_name FROM characteristics GROUP BY place_id)
    USING (place_id)
  GROUP BY place_id
),
regulated AS (
  SELECT
    place_id,
    list({'zone_code': zone_code, 'zone_name': zone_name, 'inclusion': inclusion, 'remark': remark}
      ORDER BY inclusion_code, zone_code, zone_name NULLS FIRST, remark NULLS FIRST) AS regulations,
    list(if_unread('regulations.inclusion', inclusion_code, inclusion)) AS unread
  FROM line ANTI JOIN zone USING (place_id, zone_code, inclusion_code)
  GROUP BY place_id
)
SELECT
  place_id,
  main_zone,
  coalesce(zones, []) AS zones,
  coalesce(regulations, []) AS regulations,
  disagrees,
  unread
FROM zoned FULL JOIN regulated USING (place_id)
