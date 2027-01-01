WITH histories AS (
  SELECT
    register_pk,
    CASE
      WHEN count(*) > count(DISTINCT base_date)
        OR bool_or(price_won IS NULL OR price_won < 0 OR NOT regexp_full_match(base_date, '[0-9]{8}'))
        THEN error('공동주택 공시가격: 한 호의 기준일이 겹치거나 값이 잘못됐다')
      ELSE to_json(list({'base_date': base_date, 'price_won': price_won} ORDER BY base_date DESC, price_won DESC))
    END AS official_price_history
  FROM prices GROUP BY register_pk
),
unit_entries AS (
  SELECT place_id, title_pk, to_json(list({
    'dong_name': dong_name,
    'ho_name': ho_name,
    'id': catalog_id('building_unit', register_pk),
    'parcel_id': coalesce(unit_place_id, place_id),
    'building_id': catalog_id('building', title_pk),
    'register_pk': register_pk,
    'building_register_pk': building_register_pk,
    'building_name': building_name,
    'floor_label': floor_label,
    'exclusive_area_m2': exclusive_area_m2,
    'usage_name': usage_name,
    'structure_name': structure_name,
    'official_price_history': coalesce(official_price_history, CAST('[]' AS JSON)),
    'building_link_evidence': CAST(building_link_evidence AS JSON)
  } ORDER BY dong_name, ho_name, catalog_id('building_unit', register_pk))) AS units
  FROM units LEFT JOIN histories USING (register_pk)
  GROUP BY place_id, title_pk
),
floor_entries AS (
  SELECT
    register_pk,
    CASE
      WHEN count(*) > count(DISTINCT floor_row_id) THEN error('층: 줄 번호가 없거나 겹친다')
      ELSE to_json(list({
        'floor_row_id': floor_row_id,
        'floor_kind': floor_kind,
        'floor_number': floor_number,
        'floor_index': floor_index,
        'floor_display_ko': floor_display_ko
      } ORDER BY floor_row_id))
    END AS floors,
    bool_or(floor_kind = 'rooftop') AS has_rooftop
  FROM floors GROUP BY register_pk
),
sewage_entries AS (
  SELECT register_pk, to_json(list({
    'method_name': method_name,
    'capacity_persons': capacity_persons,
    'capacity_m3': capacity_m3
  } ORDER BY capacity_persons DESC NULLS LAST, capacity_m3 DESC NULLS LAST, mgmt_key)) AS sewage_facilities
  FROM sewage GROUP BY register_pk
),
-- 땅 전체의 값은 총괄표제부가 말하고, 그것이 없는 땅은 주건축물의 카드가 말한다. 주건축물의 연면적에는 부속건축물의 것이
-- 들어 있어 부속은 더하지 않는다. 0 과, 0.01% 에도 못 미치거나 있을 수 없는 비율은 적지 않은 것이다.
site_cards AS (
  SELECT
    place_id,
    turn,
    floors,
    CASE WHEN building_area_m2 > 0 THEN building_area_m2 END AS building_area_m2,
    CASE WHEN floor_area_m2 > 0 THEN floor_area_m2 END AS floor_area_m2,
    CASE WHEN parking_count > 0 THEN parking_count END AS parking_count,
    CASE WHEN building_coverage_ratio BETWEEN 0.01 AND 100 THEN building_coverage_ratio END AS building_coverage_ratio,
    CASE WHEN floor_area_ratio BETWEEN 0.01 AND 1500 THEN floor_area_ratio END AS floor_area_ratio
  FROM (
    -- 카드가 한 장도 없는 시도는 모든 칸이 글자인 빈 표로 온다. 그래서 수로 바꿔 읽는다.
    SELECT
      place_id,
      1 AS turn,
      CAST(building_area_m2 AS DOUBLE) AS building_area_m2,
      NULL AS floors,
      CAST(floor_area_m2 AS DOUBLE) AS floor_area_m2,
      CAST(parking_count AS INTEGER) AS parking_count,
      CAST(building_coverage_ratio AS DOUBLE) AS building_coverage_ratio,
      CAST(floor_area_ratio AS DOUBLE) AS floor_area_ratio
    FROM sites
    UNION ALL
    SELECT
      place_id,
      2 AS turn,
      CAST(building_area_m2 AS DOUBLE) AS building_area_m2,
      coalesce(CAST(stories AS INTEGER), 0) + CAST(below_ground_floors AS INTEGER) AS floors,
      CAST(floor_area_m2 AS DOUBLE) AS floor_area_m2,
      CAST(parking_count AS INTEGER) AS parking_count,
      CAST(building_coverage_ratio AS DOUBLE) AS building_coverage_ratio,
      CAST(floor_area_ratio AS DOUBLE) AS floor_area_ratio
    FROM buildings WHERE NOT is_annex
  )
),
-- 연면적은 카드마다 제 것이라 더한다. 주차와 비율은 카드마다 땅 전체의 것을 되풀이하기도 해, 카드가 하나일 때만 안다.
site_words AS (
  SELECT
    place_id,
    turn,
    sum(building_area_m2) AS building_area_m2,
    max(floors) AS floors,
    CASE
      WHEN count(floor_area_m2) = count(*) THEN CAST(sum(CAST(floor_area_m2 AS DECIMAL(38, 6))) AS DOUBLE)
    END AS floor_area_m2,
    CASE WHEN count(*) = 1 THEN any_value(parking_count) END AS parking_count,
    CASE WHEN count(*) = 1 THEN any_value(building_coverage_ratio) END AS building_coverage_ratio,
    CASE WHEN count(*) = 1 THEN any_value(floor_area_ratio) END AS floor_area_ratio
  FROM site_cards GROUP BY place_id, turn
),
-- 총괄표제부가 연면적을 적지 않으면 주건축물의 합이지만, 나머지는 비운다: 대지가 다른 필지에도 걸쳐 있을 수 있다. 적은 값이
-- 소수점이 빠진 것이면 합으로 채우지 않는다: 따로 선 지하주차장은 어느 주건축물의 연면적에도 없어 합이 모자란다.
site_entries AS (
  SELECT place_id, to_json({
    'floor_area_m2': stated_floor_area(
      any_value(floor_area_m2 ORDER BY turn),
      any_value(building_area_m2 ORDER BY turn),
      max(floors)
    ),
    'parking_count': first(parking_count ORDER BY turn),
    'building_coverage_ratio': first(building_coverage_ratio ORDER BY turn),
    'floor_area_ratio': first(floor_area_ratio ORDER BY turn)
  }) AS site
  FROM site_words GROUP BY place_id
),
parcel_buildings AS (
  SELECT buildings.place_id, to_json(list({
    'register_pk': buildings.register_pk,
    'id': catalog_id('building', buildings.register_pk),
    'parcel_id': buildings.place_id,
    'register_division_name': register_division_name,
    'is_annex': is_annex,
    'dong_name': dong_name,
    'purpose_code': purpose_code,
    'purpose_name': purpose_name,
    'structure_code': structure_code,
    'structure_name': structure_name,
    'floor_area_m2': floor_area_m2,
    'stories': stories,
    'below_ground_floors': below_ground_floors,
    'has_rooftop': coalesce(has_rooftop, FALSE),
    'rooftop_area_m2': rooftop_area_m2,
    'rooftop_usage': rooftop_usage,
    'built_year': built_year,
    'approval_date': approval_date,
    'height_m': height_m,
    'passenger_elevator_count': passenger_elevator_count,
    'emergency_elevator_count': emergency_elevator_count,
    'sewage_facilities': coalesce(sewage_facilities, CAST('[]' AS JSON)),
    'floors': coalesce(floors, CAST('[]' AS JSON)),
    'units': coalesce(units, CAST('[]' AS JSON))
  } ORDER BY buildings.register_pk)) AS buildings
  FROM buildings
  LEFT JOIN floor_entries ON floor_entries.register_pk = buildings.register_pk
  LEFT JOIN sewage_entries ON sewage_entries.register_pk = buildings.register_pk
  LEFT JOIN unit_entries ON title_pk = buildings.register_pk
  GROUP BY buildings.place_id
)
SELECT
  place_id,
  CAST(site AS VARCHAR) AS site_json,
  CAST(coalesce(buildings, '[]') AS VARCHAR) AS buildings_json,
  CAST(coalesce(units, '[]') AS VARCHAR) AS unlinked_units_json
FROM (SELECT place_id FROM buildings UNION SELECT place_id FROM unit_parcels) AS places
LEFT JOIN site_entries USING (place_id)
LEFT JOIN parcel_buildings USING (place_id)
LEFT JOIN (SELECT place_id, units FROM unit_entries WHERE title_pk IS NULL) AS unlinked USING (place_id)
