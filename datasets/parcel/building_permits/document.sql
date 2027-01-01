-- 땅마다 건축 인허가 하나: 허가와 그 허가의 동·층, 허가 없이 대장이 바뀐 것, 그 밖에 딸린 자료. 목록마다 쉰 건까지 싣고 수는 모두 센다.
WITH floor_list AS (
  SELECT
    place_id,
    permit_pk,
    building_pk,
    list(floor ORDER BY
      floor.floor_kind_name = '옥탑',
      CASE WHEN floor.floor_kind_name = '지하' THEN -floor.floor_number ELSE floor.floor_number END,
      floor,
      floor_pk
    )[:50] AS floors,
    count(*) AS floor_total,
    sum(floor.floor_area_m2::DECIMAL(18, 3)) AS area_m2,
    bool_and(floor.arch_kind_name IS NOT DISTINCT FROM '증축' AND floor.floor_area_m2 IS NOT NULL) AS all_added,
    flatten(list(unread)) AS unread
  FROM permit_floors
  GROUP BY place_id, permit_pk, building_pk
),
building_list AS (
  -- 동의 줄이 없는 층은 동의 칸이 빈 항목 밑에 둔다.
  SELECT
    place_id,
    permit_pk,
    list(struct_insert(building, floors := coalesce(floors, []), floor_total := coalesce(floor_total, 0)) ORDER BY
      building.main_annex_name DESC NULLS LAST,
      building.total_floor_area_m2 DESC NULLS LAST,
      building,
      building_pk
    )[:50] AS buildings,
    count(*) AS building_total,
    count(*) + coalesce(sum(floor_total), 0) AS attached,
    -- 넓이가 안 적힌 층이나 증축이 아닌 층이 섞였으면 더한 넓이를 셀 수 없다.
    CASE WHEN bool_and(all_added) THEN sum(area_m2) END AS added_m2,
    list_concat(flatten(list(permit_buildings.unread)), flatten(list(floor_list.unread))) AS unread
  FROM permit_buildings FULL JOIN floor_list USING (place_id, permit_pk, building_pk)
  GROUP BY place_id, permit_pk
),
numbered AS (
  -- 번호만 다르고 나머지가 모두 같은 허가는 하나다. 딸린 줄이 가장 많은 번호로 부른다.
  SELECT
    place_id,
    permit_pk AS permit_mgmt_key,
    first_value(permit_pk) OVER (
      PARTITION BY place_id, permit, permits.unread, disagrees ORDER BY attached DESC NULLS LAST, permit_pk
    ) AS permit_pk
  FROM permits LEFT JOIN building_list USING (place_id, permit_pk)
),
one_permit AS (
  -- 종류가 빈 허가에 가설건축물이 딸렸으면 가설건축물의 신고다. 가설건축물은 대장에 오르지 않아 견줄 것이 없다.
  SELECT
    permits.*,
    coalesce(permit.arch_kind_name LIKE '가설%', has_temporary, FALSE) AS is_temporary
  FROM permits
  SEMI JOIN numbered USING (place_id, permit_pk)
  LEFT JOIN (
    SELECT DISTINCT place_id, permit_pk, TRUE AS has_temporary
    FROM temporary_buildings JOIN numbered USING (place_id, permit_mgmt_key)
  ) USING (place_id, permit_pk)
),
register AS (
  -- 부속건축물의 넓이는 주건축물의 카드에 들어 있기도, 따로이기도 해 두 합을 다 본다.
  SELECT
    place_id,
    list(floor_area_m2) AS areas,
    sum(floor_area_m2::DECIMAL(18, 3))::DOUBLE AS area_m2,
    (sum(floor_area_m2::DECIMAL(18, 3)) FILTER (WHERE main_or_annex_kind IS DISTINCT FROM 'annex'))::DOUBLE AS main_area_m2,
    count(floor_area_m2) = count(*) AS whole,
    CASE WHEN bool_or(coalesce(approval_year, 0) < 2000) THEN 2000 END AS records_missing_before
  FROM (
    SELECT
      place_id,
      main_or_annex_kind,
      stated_floor_area(
        floor_area_m2, building_area_m2, coalesce(ground_floor_count, 0) + coalesce(basement_floor_count, 0)
      ) AS floor_area_m2,
      approval_year
    FROM titles
  )
  GROUP BY place_id
),
last_finished AS (
  -- 넓이를 바꾸지 않는 허가는 건너뛴다. 같은 날 사용승인된 것이 둘이면 어느 쪽이 마지막인지 모른다.
  SELECT place_id, permit_pk, TRUE AS is_last
  FROM one_permit
  WHERE permit.use_approval_date IS NOT NULL
    AND NOT is_temporary
    AND coalesce(permit.arch_kind_name, '') NOT IN ('대수선', '용도변경', '허가/신고사항변경')
  QUALIFY rank() OVER (PARTITION BY place_id ORDER BY permit.use_approval_date DESC) = 1
    AND count(*) OVER (PARTITION BY place_id, permit.use_approval_date) = 1
),
record AS (
  SELECT
    place_id,
    struct_concat({'permit_pk': permit_pk}, permit, {
      'floor_area_before_m2': CASE
        WHEN permit.arch_kind_name = '증축' AND permit.total_floor_area_m2 > added_m2
          THEN (permit.total_floor_area_m2::DECIMAL(18, 3) - added_m2)::DOUBLE
      END,
      'register_agreement': CASE
        WHEN is_temporary THEN NULL
        WHEN list_bool_or([
          abs(area - permit.total_floor_area_m2) <= 0.05 FOR area IN list_concat(areas, [area_m2, main_area_m2])
        ]) THEN 'same'
        -- 건물이 여럿인 땅에서 합보다 작은 허가는 어느 동의 것인지 몰라 다르다고 할 수 없다.
        WHEN is_last
          AND permit.arch_kind_name IN ('신축', '증축')
          AND whole
          AND (permit.total_floor_area_m2 > area_m2 OR permit.total_floor_area_m2 > 0 AND len(areas) = 1)
          THEN 'different'
      END,
      'buildings': coalesce(buildings, []),
      'building_total': coalesce(building_total, 0)
    }) AS record,
    disagrees,
    list_concat(one_permit.unread, building_list.unread) AS unread
  FROM one_permit
  LEFT JOIN building_list USING (place_id, permit_pk)
  LEFT JOIN last_finished USING (place_id, permit_pk)
  LEFT JOIN register USING (place_id)
),
changes AS (
  -- 그 달의 땅의 합은 지금의 합에서 그 뒤에 바뀐 만큼을 뺀 것이다.
  SELECT
    place_id,
    {'register_pk': register_pk, 'changed_in': changed_in, 'before': before, 'after': after} AS change,
    register_changes.floor_area_m2,
    area_m2 - later AS area_m2,
    main_area_m2 - later AS main_area_m2
  FROM (
    SELECT *, coalesce(sum(after.floor_area_m2 - before.floor_area_m2) OVER (
      PARTITION BY place_id ORDER BY changed_in DESC
      RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW EXCLUDE GROUP
    ), 0) AS later
    FROM register_changes
    SEMI JOIN titles ON titles.place_id = register_changes.place_id AND mgm_bldrgst_pk = register_pk
  ) AS register_changes
  JOIN register USING (place_id)
),
unexplained AS (
  FROM changes
  ANTI JOIN one_permit ON one_permit.place_id = changes.place_id
    AND least(
      abs(permit.total_floor_area_m2 - floor_area_m2),
      abs(permit.total_floor_area_m2 - area_m2),
      abs(permit.total_floor_area_m2 - main_area_m2)
    ) <= 0.05
    AND (change.before.floor_area_m2 IS NOT NULL OR permit.main_purpose_name = change.after.purpose_name)
),
entry AS (
  SELECT place_id, record, disagrees, unread FROM record
  UNION ALL BY NAME
  SELECT place_id, change FROM unexplained
  UNION ALL BY NAME
  SELECT place_id, records_missing_before FROM register WHERE records_missing_before IS NOT NULL
  UNION ALL BY NAME
  SELECT DISTINCT
    place_id,
    {
      'permit_pk': coalesce(permit_pk, nullif(trim(permit_mgmt_key), '')),
      'representative': CASE trim(representative_flag) WHEN '1' THEN TRUE WHEN '0' THEN FALSE END,
      'main_building_name': nullif(trim(main_building_name), ''),
      'land_category_name': nullif(trim(land_category_name), '')
    } AS site_location
  FROM site_locations LEFT JOIN numbered USING (place_id, permit_mgmt_key)
  UNION ALL BY NAME
  SELECT DISTINCT
    place_id,
    {
      'permit_pk': coalesce(permit_pk, nullif(trim(permit_mgmt_key), '')),
      'major_repair_kind_name': nullif(trim(major_repair_kind_name), ''),
      'major_repair_change_name': nullif(trim(major_repair_change_name), '')
    } AS major_repair
  FROM major_repairs LEFT JOIN numbered USING (place_id, permit_mgmt_key)
  UNION ALL BY NAME
  SELECT DISTINCT
    place_id,
    {
      'permit_pk': coalesce(permit_pk, nullif(trim(permit_mgmt_key), '')),
      'main_purpose_name': nullif(trim(main_purpose_name), ''),
      'structure_name': nullif(trim(structure_name), ''),
      'building_area_m2': nullif(number_of(building_area_m2), 0),
      'total_floor_area_m2': nullif(number_of(total_floor_area_m2), 0),
      'plot_area_m2': nullif(number_of(plot_area_m2), 0),
      'ground_floor_count': nullif(try_cast(number_of(ground_floor_count) AS BIGINT), 0),
      'existence_expiry_date': day_of(existence_expiry_date)
    } AS temporary_building,
    [
      if_unread('temporary_buildings.records.building_area_m2', building_area_m2, number_of(building_area_m2)),
      if_unread('temporary_buildings.records.total_floor_area_m2', total_floor_area_m2, number_of(total_floor_area_m2)),
      if_unread('temporary_buildings.records.plot_area_m2', plot_area_m2, number_of(plot_area_m2)),
      if_unread('temporary_buildings.records.ground_floor_count', ground_floor_count, number_of(ground_floor_count)),
      if_unread('temporary_buildings.records.existence_expiry_date', existence_expiry_date, day_of(existence_expiry_date))
    ] AS unread
  FROM temporary_buildings LEFT JOIN numbered USING (place_id, permit_mgmt_key)
  UNION ALL BY NAME
  SELECT DISTINCT
    place_id,
    {
      'permit_pk': coalesce(permit_pk, nullif(trim(permit_mgmt_key), '')),
      'land_category_name': nullif(trim(land_category_name), ''),
      'related_jibun_name': nullif(trim(related_jibun_name), '')
    } AS annex_parking
  FROM annex_parkings LEFT JOIN numbered USING (place_id, permit_mgmt_key)
  UNION ALL BY NAME
  SELECT DISTINCT
    place_id,
    {
      'permit_pk': coalesce(permit_pk, nullif(trim(permit_mgmt_key), '')),
      'facility_kind_name': nullif(trim(facility_kind_name), ''),
      'structure_name': nullif(trim(structure_name), ''),
      'length': nullif(number_of(length), 0),
      'height': nullif(number_of(height), 0),
      'area_m2': nullif(number_of(area_m2), 0),
      'building_coverage_ratio': nullif(number_of(building_coverage_ratio), 0),
      'zone_name': nullif(trim(zone_name), ''),
      'district_name': nullif(trim(district_name), ''),
      'precinct_name': nullif(trim(precinct_name), '')
    } AS structure,
    [
      if_unread('structures.records.length', length, number_of(length)),
      if_unread('structures.records.height', height, number_of(height)),
      if_unread('structures.records.area_m2', area_m2, number_of(area_m2)),
      if_unread('structures.records.building_coverage_ratio', building_coverage_ratio, number_of(building_coverage_ratio))
    ] AS unread
  FROM structures LEFT JOIN numbered USING (place_id, permit_mgmt_key)
  UNION ALL BY NAME
  SELECT DISTINCT
    place_id,
    {
      'purpose_name': nullif(trim(purpose_name), ''),
      'structure_name': nullif(trim(structure_name), ''),
      'main_building_count': try_cast(number_of(main_building_count) AS BIGINT),
      'total_floor_area_m2': nullif(number_of(total_floor_area_m2), 0),
      'total_household_count': try_cast(number_of(total_household_count) AS BIGINT),
      'approval_date': day_of(approval_date),
      'start_scheduled_date': day_of(start_scheduled_date),
      'start_actual_date': day_of(start_actual_date),
      'use_inspection_scheduled_date': day_of(use_inspection_scheduled_date),
      'use_inspection_date': day_of(use_inspection_date)
    } AS housing_permit,
    [
      if_unread('housing_permits.records.main_building_count', main_building_count, number_of(main_building_count)),
      if_unread('housing_permits.records.total_floor_area_m2', total_floor_area_m2, number_of(total_floor_area_m2)),
      if_unread('housing_permits.records.total_household_count', total_household_count, number_of(total_household_count)),
      if_unread('housing_permits.records.approval_date', approval_date, day_of(approval_date)),
      if_unread('housing_permits.records.start_scheduled_date', start_scheduled_date, day_of(start_scheduled_date)),
      if_unread('housing_permits.records.start_actual_date', start_actual_date, day_of(start_actual_date)),
      if_unread(
        'housing_permits.records.use_inspection_scheduled_date',
        use_inspection_scheduled_date,
        day_of(use_inspection_scheduled_date)
      ),
      if_unread('housing_permits.records.use_inspection_date', use_inspection_date, day_of(use_inspection_date))
    ] AS unread
  FROM housing_permits
  UNION ALL BY NAME
  SELECT
    place_id,
    {
      'inspection_agency_name': nullif(trim(inspection_agency_name), ''),
      'inspection_start_date': day_of(inspection_start_date),
      'processed_date': day_of(processed_date)
    } AS regular_inspection,
    [
      if_unread('regular_inspections.records.inspection_start_date', inspection_start_date, day_of(inspection_start_date)),
      if_unread('regular_inspections.records.processed_date', processed_date, day_of(processed_date))
    ] AS unread
  FROM regular_inspections
)
SELECT
  place_id,
  coalesce((list(record ORDER BY
    greatest(
      record.use_approval_date,
      record.start_actual_date,
      record.start_delayed_date,
      record.start_scheduled_date,
      record.permit_date
    ) DESC NULLS LAST,
    record.permit_pk
  ) FILTER (WHERE record IS NOT NULL))[:50], []) AS records,
  count(record) AS total,
  max(records_missing_before) AS records_missing_before,
  coalesce(
    (list(change ORDER BY change.changed_in DESC, change.register_pk) FILTER (WHERE change IS NOT NULL))[:50], []
  ) AS register_changes,
  count(change) AS register_change_total,
  CASE WHEN count(site_location) > 0 THEN {
    'total': count(site_location),
    'records': (list(site_location ORDER BY site_location.representative DESC NULLS LAST, site_location)
      FILTER (WHERE site_location IS NOT NULL))[:50]
  } END AS site_locations,
  CASE WHEN count(major_repair) > 0 THEN {
    'total': count(major_repair),
    'records': (list(major_repair ORDER BY major_repair) FILTER (WHERE major_repair IS NOT NULL))[:50]
  } END AS major_repairs,
  CASE WHEN count(temporary_building) > 0 THEN {
    'total': count(temporary_building),
    'records': (list(temporary_building
      ORDER BY temporary_building.existence_expiry_date DESC NULLS LAST, temporary_building
    ) FILTER (WHERE temporary_building IS NOT NULL))[:50]
  } END AS temporary_buildings,
  CASE WHEN count(annex_parking) > 0 THEN {
    'total': count(annex_parking),
    'records': (list(annex_parking ORDER BY annex_parking) FILTER (WHERE annex_parking IS NOT NULL))[:50]
  } END AS annex_parkings,
  CASE WHEN count(structure) > 0 THEN {
    'total': count(structure),
    'records': (list(structure ORDER BY structure) FILTER (WHERE structure IS NOT NULL))[:50]
  } END AS structures,
  CASE WHEN count(housing_permit) > 0 THEN {
    'total': count(housing_permit),
    'records': (list(housing_permit ORDER BY housing_permit.approval_date DESC NULLS LAST, housing_permit)
      FILTER (WHERE housing_permit IS NOT NULL))[:50]
  } END AS housing_permits,
  CASE WHEN count(regular_inspection) > 0 THEN {
    'total': count(regular_inspection),
    'records': (list(regular_inspection
      ORDER BY regular_inspection.inspection_start_date DESC NULLS LAST, regular_inspection
    ) FILTER (WHERE regular_inspection IS NOT NULL))[:50]
  } END AS regular_inspections,
  flatten(list(disagrees)) AS disagrees,
  flatten(list(unread)) AS unread
FROM entry
GROUP BY place_id
