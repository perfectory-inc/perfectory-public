-- 표제부 한 장이 건물 하나다. 대장은 안 적은 칸에도 0 을 적어, 재는 수의 0 은 모르는 값이다.
WITH cards AS (
  SELECT
    place_id,
    mgm_bldrgst_pk AS register_pk,
    main_or_annex_kind IS NOT DISTINCT FROM 'annex' AS is_annex,
    nullif(floor_area_m2, 0) AS stated_area_m2,
    list_sum([
      indoor_mechanical_parking_count,
      outdoor_mechanical_parking_count,
      indoor_self_parking_count,
      outdoor_self_parking_count
    ]) AS parking_count,
    nullif(building_coverage_ratio, 0) AS building_coverage_ratio,
    nullif(floor_area_ratio, 0) AS floor_area_ratio,
    {
      'register_pk': mgm_bldrgst_pk,
      'register_division_name': nullif(trim(register_kind_name_raw), ''),
      'is_annex': is_annex,
      'dong_name': nullif(trim(dong_name_raw), ''),
      'purpose_name': nullif(trim(purpose_name_raw), ''),
      'structure_name': nullif(trim(structure_name_raw), ''),
      'floor_area_m2': stated_area_m2,
      -- 지상층이 0 인 건물은 지하층이 적혀 있을 때만 땅속 건물이다.
      'stories': CASE WHEN greatest(ground_floor_count, basement_floor_count) > 0 THEN ground_floor_count END,
      'below_ground_floors': basement_floor_count,
      'built_year': approval_year,
      -- 대장 열에 하나는 연도만 적는다. 없는 날을 지어내지 않는다.
      'approval_date': CASE
        WHEN approval_year IS NOT NULL AND regexp_full_match(approval_date_raw, '[0-9]{8}')
          THEN strftime(try_strptime(approval_date_raw, '%Y%m%d'), '%Y-%m-%d')
      END,
      'height_m': nullif(height_m, 0),
      'passenger_elevator_count': nullif(passenger_elevator_count, 0),
      'emergency_elevator_count': nullif(emergency_elevator_count, 0)
    } AS card
  FROM titles
),
floor_lists AS (
  SELECT
    place_id,
    register_pk,
    CASE
      WHEN count(*) > count(DISTINCT floor_row_id) THEN error('층: 줄 번호가 없거나 겹친다')
      ELSE list({
        'floor_kind': floor_kind,
        'floor_number': floor_number,
        'floor_index': floor_index,
        'floor_label': floor_label,
        'floor_name': floor_name,
        'usage_name': nullif(trim(usage_name_raw), ''),
        'area_m2': CASE WHEN area_m2 > 0 THEN area_m2 END
      } ORDER BY floor_kind = 'rooftop', floor_index NULLS LAST, floor_number NULLS LAST, area_m2 DESC NULLS LAST)
    END AS floors,
    list(CASE WHEN is_disputed THEN 'buildings.floors.floor_number' END) AS disagrees
  FROM floors
  GROUP BY place_id, register_pk
),
facilities AS (
  SELECT
    place_id,
    register_pk,
    nullif(trim(mode_cd_nm), '') AS method_name,
    -- 단위가 루베인 줄은 용량이 인용 칸에 적혀 있다.
    CASE WHEN trim(unit_gb_cd_nm) IS DISTINCT FROM '루베' THEN nullif(number_of(capa_psper), 0) END AS capacity_persons,
    coalesce(
      nullif(number_of(capa_lube), 0),
      CASE WHEN trim(unit_gb_cd_nm) = '루베' THEN nullif(number_of(capa_psper), 0) END
    ) AS capacity_m3,
    [
      if_unread('buildings.sewage_facilities.capacity_persons', capa_psper, number_of(capa_psper)),
      if_unread('buildings.sewage_facilities.capacity_m3', capa_lube, number_of(capa_lube))
    ] AS unread
  FROM sewage
),
sewage_lists AS (
  SELECT
    place_id,
    register_pk,
    list({'method_name': method_name, 'capacity_persons': capacity_persons, 'capacity_m3': capacity_m3}
      ORDER BY capacity_persons DESC NULLS LAST, capacity_m3 DESC NULLS LAST, method_name NULLS LAST)
      FILTER (WHERE coalesce(method_name, capacity_persons::VARCHAR, capacity_m3::VARCHAR) IS NOT NULL) AS sewage_facilities,
    flatten(list(unread)) AS unread
  FROM facilities
  GROUP BY place_id, register_pk
),
homes AS (
  SELECT place_id, register_pk, count(*) AS unit_count
  FROM (FROM units QUALIFY NOT written_twice(units))
  GROUP BY place_id, register_pk
),
building_lists AS (
  SELECT
    place_id,
    list(struct_insert(
      card,
      sewage_facilities := coalesce(sewage_facilities, []),
      floors := coalesce(floors, []),
      unit_count := coalesce(unit_count, 0)
    ) ORDER BY register_pk) AS buildings,
    flatten(list(floor_lists.disagrees)) AS disagrees,
    flatten(list(sewage_lists.unread)) AS unread
  FROM cards
  LEFT JOIN floor_lists USING (place_id, register_pk)
  LEFT JOIN sewage_lists USING (place_id, register_pk)
  LEFT JOIN homes USING (place_id, register_pk)
  GROUP BY place_id
),
-- 땅 전체의 값은 총괄표제부가 말하고, 그것이 없는 땅은 주건축물의 카드가 말한다. 주건축물의 연면적에는 부속건축물의 것이
-- 들어 있어 부속은 더하지 않는다.
site_cards AS (
  SELECT
    place_id,
    1 AS turn,
    list_contains(odd, 'total_floor_area_m2') AS is_odd,
    nullif(number_of(total_floor_area_m2), 0) AS floor_area_m2,
    nullif(try_cast(number_of(parking_count) AS BIGINT), 0) AS parking_count,
    nullif(number_of(building_coverage_ratio), 0) AS building_coverage_ratio,
    nullif(number_of(floor_area_ratio), 0) AS floor_area_ratio
  FROM (SELECT DISTINCT * FROM registers)
  UNION ALL
  SELECT
    place_id,
    2,
    FALSE,
    stated_area_m2,
    nullif(parking_count, 0),
    building_coverage_ratio,
    floor_area_ratio
  FROM cards WHERE NOT is_annex
),
-- 연면적은 카드마다 제 것이라 더한다. 주차와 비율은 카드마다 땅 전체의 것을 되풀이하기도 해, 카드가 하나일 때만 안다.
site_words AS (
  SELECT
    place_id,
    turn,
    bool_or(is_odd) AS is_odd,
    CASE
      WHEN count(floor_area_m2) = count(*) THEN CAST(sum(CAST(floor_area_m2 AS DECIMAL(38, 6))) AS DOUBLE)
    END AS floor_area_m2,
    CASE WHEN count(*) = 1 THEN any_value(parking_count) END AS parking_count,
    CASE WHEN count(*) = 1 THEN any_value(building_coverage_ratio) END AS building_coverage_ratio,
    CASE WHEN count(*) = 1 THEN any_value(floor_area_ratio) END AS floor_area_ratio
  FROM site_cards GROUP BY place_id, turn
),
-- 총괄표제부가 연면적을 적지 않으면 주건축물의 합이지만, 나머지는 비운다: 대지가 다른 필지에도 걸쳐 있을 수 있다. 적은 값이
-- 표제부의 합과 소수점만 다르면 합으로도 채우지 않는다: 둘 가운데 어느 쪽이 잘못 적은 것인지 모른다.
sites AS (
  SELECT
    place_id,
    CASE WHEN NOT bool_or(is_odd) THEN any_value(floor_area_m2 ORDER BY turn) END AS stated_area_m2,
    {
      'floor_area_m2': stated_area_m2,
      'floor_area_source': CASE
        WHEN stated_area_m2 IS NULL THEN NULL
        WHEN count(floor_area_m2) FILTER (WHERE turn = 1) > 0 THEN 'site_register'
        ELSE 'main_buildings'
      END,
      'parking_count': first(parking_count ORDER BY turn),
      'building_coverage_ratio': first(building_coverage_ratio ORDER BY turn),
      'floor_area_ratio': first(floor_area_ratio ORDER BY turn)
    } AS site
  FROM site_words GROUP BY place_id
),
site_unread AS (
  SELECT place_id, flatten(list([
    if_unread('site.floor_area_m2', total_floor_area_m2, number_of(total_floor_area_m2)),
    if_unread('site.parking_count', parking_count, number_of(parking_count)),
    if_unread('site.building_coverage_ratio', building_coverage_ratio, number_of(building_coverage_ratio)),
    if_unread('site.floor_area_ratio', floor_area_ratio, number_of(floor_area_ratio))
  ])) AS unread
  FROM registers GROUP BY place_id
)
SELECT
  place_id,
  site,
  coalesce(buildings, []) AS buildings,
  coalesce(loose.unit_count, 0) AS unlinked_unit_count,
  building_lists.disagrees,
  list_concat(building_lists.unread, site_unread.unread) AS unread
FROM building_lists
FULL JOIN (FROM homes WHERE register_pk IS NULL) AS loose USING (place_id)
LEFT JOIN sites USING (place_id)
LEFT JOIN site_unread USING (place_id)
