-- 토지특성·용도지역·공시지가 문서에서 거르는 값만 꺼낸다.
WITH codes AS (
  -- 문서에는 지목의 법정 이름이 있고, 거르기는 부호로 한다.
  SELECT unnest(from_json(document -> 'categories', '[{"code": "VARCHAR", "name": "VARCHAR"}]'), recursive := true)
  FROM land_categories
)
SELECT
  p.pnu,
  codes.code AS jimok,
  CAST(json_extract_string(p.characteristics_json, '$.area_m2') AS DOUBLE) AS area,
  -- 필지가 그 안에 드는(포함 1) 용도지역 가운데 부호가 가장 작은 것.
  list_min(list_transform(
    list_filter(
      from_json(p.zonings_json, '[{"zone_code": "VARCHAR", "inclusion_code": "VARCHAR"}]'),
      lambda z: z.inclusion_code = '1'),
    lambda z: z.zone_code)) AS zone,
  CAST(json_extract_string(p.price_json, '$.price_per_m2') AS BIGINT) AS price
FROM parcel_profiles p
LEFT JOIN codes ON codes.name = trim(json_extract_string(p.characteristics_json, '$.land_category'))
