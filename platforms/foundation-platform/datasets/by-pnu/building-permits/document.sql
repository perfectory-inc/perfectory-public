-- 필지마다 건축 인허가 문서 하나. 목록마다 50건까지 싣고 모두 센다. 딸린 자료가 없는 목록은 null 이다.
WITH permit_lists AS (
  SELECT place_id, count(*) AS total, list_slice(list({
    'arch_kind_name': arch_kind_name,
    'main_purpose_name': main_purpose_name,
    'plot_area_m2': plot_area_m2,
    'building_area_m2': building_area_m2,
    'total_floor_area_m2': total_floor_area_m2,
    'permit_date': permit_date,
    'start_scheduled_date': start_scheduled_date,
    'start_delayed_date': start_delayed_date,
    'start_actual_date': start_actual_date,
    'use_approval_date': use_approval_date,
    'indoor_self_parking_count': indoor_self_parking_count,
    'outdoor_self_parking_count': outdoor_self_parking_count,
    'indoor_mechanical_parking_count': indoor_mechanical_parking_count
  } ORDER BY
    -- 다섯 날짜 가운데 가장 늦은 것이 새로운 순서다. 날짜가 하나도 없으면 맨 뒤다.
    greatest(coalesce(use_approval_date, ''), coalesce(start_actual_date, ''), coalesce(start_delayed_date, ''), coalesce(start_scheduled_date, ''), coalesce(permit_date, '')) DESC,
    arch_kind_name NULLS FIRST,
    main_purpose_name NULLS FIRST,
    plot_area_m2 NULLS FIRST,
    building_area_m2 NULLS FIRST,
    total_floor_area_m2 NULLS FIRST,
    permit_date NULLS FIRST,
    start_scheduled_date NULLS FIRST,
    start_delayed_date NULLS FIRST,
    start_actual_date NULLS FIRST,
    use_approval_date NULLS FIRST,
    mgmt_key NULLS FIRST
  ), 1, 50) AS records
  FROM permits
  GROUP BY place_id
),
building_outlines_lists AS (
  SELECT place_id, {'total': count(*), 'records': list_slice(list({
    'main_annex_name': main_annex_name,
    'main_purpose_name': main_purpose_name,
    'structure_name': structure_name,
    'roof_name': roof_name,
    'building_area_m2': building_area_m2,
    'total_floor_area_m2': total_floor_area_m2,
    'far_floor_area_m2': far_floor_area_m2,
    'unit_count': unit_count,
    'family_count': family_count,
    'household_count': household_count,
    'passenger_elevator_count': passenger_elevator_count,
    'emergency_elevator_count': emergency_elevator_count
  } ORDER BY
    main_annex_name NULLS FIRST,
    main_purpose_name NULLS FIRST,
    structure_name NULLS FIRST,
    roof_name NULLS FIRST,
    building_area_m2 NULLS FIRST,
    total_floor_area_m2 NULLS FIRST,
    far_floor_area_m2 NULLS FIRST,
    unit_count NULLS FIRST,
    family_count NULLS FIRST,
    household_count NULLS FIRST,
    passenger_elevator_count NULLS FIRST,
    emergency_elevator_count NULLS FIRST,
    mgmt_key NULLS FIRST
  ), 1, 50)} AS building_outlines
  FROM (
    SELECT DISTINCT
      place_id,
      mgmt_key,
      nullif(trim(main_annex_name, ' '), '') AS main_annex_name,
      nullif(trim(main_purpose_name, ' '), '') AS main_purpose_name,
      nullif(trim(structure_name, ' '), '') AS structure_name,
      nullif(trim(roof_name, ' '), '') AS roof_name,
      nullif(trim(building_area_m2, ' '), '') AS building_area_m2,
      nullif(trim(total_floor_area_m2, ' '), '') AS total_floor_area_m2,
      nullif(trim(far_floor_area_m2, ' '), '') AS far_floor_area_m2,
      nullif(trim(unit_count, ' '), '') AS unit_count,
      nullif(trim(family_count, ' '), '') AS family_count,
      nullif(trim(household_count, ' '), '') AS household_count,
      nullif(trim(passenger_elevator_count, ' '), '') AS passenger_elevator_count,
      nullif(trim(emergency_elevator_count, ' '), '') AS emergency_elevator_count
    FROM building_outlines
  )
  GROUP BY place_id
),
floor_overviews_lists AS (
  SELECT place_id, {'total': count(*), 'records': list_slice(list({
    'floor_kind_name': floor_kind_name,
    'floor_no': floor_no,
    'main_purpose_name': main_purpose_name,
    'structure_name': structure_name,
    'floor_area_m2': floor_area_m2,
    'arch_kind_name': arch_kind_name
  } ORDER BY
    floor_kind_name NULLS FIRST,
    floor_no NULLS FIRST,
    main_purpose_name NULLS FIRST,
    structure_name NULLS FIRST,
    floor_area_m2 NULLS FIRST,
    arch_kind_name NULLS FIRST,
    mgmt_key NULLS FIRST
  ), 1, 50)} AS floor_overviews
  FROM (
    SELECT DISTINCT
      place_id,
      mgmt_key,
      nullif(trim(floor_kind_name, ' '), '') AS floor_kind_name,
      nullif(trim(floor_no, ' '), '') AS floor_no,
      nullif(trim(main_purpose_name, ' '), '') AS main_purpose_name,
      nullif(trim(structure_name, ' '), '') AS structure_name,
      nullif(trim(floor_area_m2, ' '), '') AS floor_area_m2,
      nullif(trim(arch_kind_name, ' '), '') AS arch_kind_name
    FROM floor_overviews
  )
  GROUP BY place_id
),
site_locations_lists AS (
  SELECT place_id, {'total': count(*), 'records': list_slice(list({
    'representative_flag': representative_flag,
    'main_building_name': main_building_name,
    'land_category_name': land_category_name
  } ORDER BY
    representative_flag NULLS FIRST,
    main_building_name NULLS FIRST,
    land_category_name NULLS FIRST,
    mgmt_key NULLS FIRST
  ), 1, 50)} AS site_locations
  FROM (
    SELECT DISTINCT
      place_id,
      mgmt_key,
      nullif(trim(representative_flag, ' '), '') AS representative_flag,
      nullif(trim(main_building_name, ' '), '') AS main_building_name,
      nullif(trim(land_category_name, ' '), '') AS land_category_name
    FROM site_locations
  )
  GROUP BY place_id
),
major_repairs_lists AS (
  SELECT place_id, {'total': count(*), 'records': list_slice(list({
    'major_repair_kind_name': major_repair_kind_name,
    'major_repair_change_name': major_repair_change_name
  } ORDER BY
    major_repair_kind_name NULLS FIRST,
    major_repair_change_name NULLS FIRST,
    mgmt_key NULLS FIRST
  ), 1, 50)} AS major_repairs
  FROM (
    SELECT DISTINCT
      place_id,
      mgmt_key,
      nullif(trim(major_repair_kind_name, ' '), '') AS major_repair_kind_name,
      nullif(trim(major_repair_change_name, ' '), '') AS major_repair_change_name
    FROM major_repairs
  )
  GROUP BY place_id
),
temporary_buildings_lists AS (
  SELECT place_id, {'total': count(*), 'records': list_slice(list({
    'main_purpose_name': main_purpose_name,
    'structure_name': structure_name,
    'building_area_m2': building_area_m2,
    'total_floor_area_m2': total_floor_area_m2,
    'plot_area_m2': plot_area_m2,
    'ground_floor_count': ground_floor_count,
    'existence_expiry_date': existence_expiry_date
  } ORDER BY
    coalesce(existence_expiry_date, '') DESC,
    main_purpose_name NULLS FIRST,
    structure_name NULLS FIRST,
    building_area_m2 NULLS FIRST,
    total_floor_area_m2 NULLS FIRST,
    plot_area_m2 NULLS FIRST,
    ground_floor_count NULLS FIRST,
    existence_expiry_date NULLS FIRST,
    mgmt_key NULLS FIRST
  ), 1, 50)} AS temporary_buildings
  FROM (
    SELECT DISTINCT
      place_id,
      mgmt_key,
      nullif(trim(main_purpose_name, ' '), '') AS main_purpose_name,
      nullif(trim(structure_name, ' '), '') AS structure_name,
      nullif(trim(building_area_m2, ' '), '') AS building_area_m2,
      nullif(trim(total_floor_area_m2, ' '), '') AS total_floor_area_m2,
      nullif(trim(plot_area_m2, ' '), '') AS plot_area_m2,
      nullif(trim(ground_floor_count, ' '), '') AS ground_floor_count,
      nullif(trim(existence_expiry_date, ' '), '') AS existence_expiry_date
    FROM temporary_buildings
  )
  GROUP BY place_id
),
annex_parkings_lists AS (
  SELECT place_id, {'total': count(*), 'records': list_slice(list({
    'land_category_name': land_category_name,
    'related_jibun_name': related_jibun_name
  } ORDER BY
    land_category_name NULLS FIRST,
    related_jibun_name NULLS FIRST,
    mgmt_key NULLS FIRST
  ), 1, 50)} AS annex_parkings
  FROM (
    SELECT DISTINCT
      place_id,
      mgmt_key,
      nullif(trim(land_category_name, ' '), '') AS land_category_name,
      nullif(trim(related_jibun_name, ' '), '') AS related_jibun_name
    FROM annex_parkings
  )
  GROUP BY place_id
),
structures_lists AS (
  SELECT place_id, {'total': count(*), 'records': list_slice(list({
    'facility_kind_name': facility_kind_name,
    'structure_name': structure_name,
    'length': length,
    'height': height,
    'area_m2': area_m2,
    'building_coverage_ratio': building_coverage_ratio,
    'zone_name': zone_name,
    'district_name': district_name,
    'precinct_name': precinct_name
  } ORDER BY
    facility_kind_name NULLS FIRST,
    structure_name NULLS FIRST,
    length NULLS FIRST,
    height NULLS FIRST,
    area_m2 NULLS FIRST,
    building_coverage_ratio NULLS FIRST,
    zone_name NULLS FIRST,
    district_name NULLS FIRST,
    precinct_name NULLS FIRST,
    mgmt_key NULLS FIRST
  ), 1, 50)} AS structures
  FROM (
    SELECT DISTINCT
      place_id,
      mgmt_key,
      nullif(trim(facility_kind_name, ' '), '') AS facility_kind_name,
      nullif(trim(structure_name, ' '), '') AS structure_name,
      nullif(trim(length, ' '), '') AS length,
      nullif(trim(height, ' '), '') AS height,
      nullif(trim(area_m2, ' '), '') AS area_m2,
      nullif(trim(building_coverage_ratio, ' '), '') AS building_coverage_ratio,
      nullif(trim(zone_name, ' '), '') AS zone_name,
      nullif(trim(district_name, ' '), '') AS district_name,
      nullif(trim(precinct_name, ' '), '') AS precinct_name
    FROM structures
  )
  GROUP BY place_id
),
housing_permits_lists AS (
  SELECT place_id, {'total': count(*), 'records': list_slice(list({
    'purpose_name': purpose_name,
    'structure_name': structure_name,
    'main_building_count': main_building_count,
    'total_floor_area_m2': total_floor_area_m2,
    'total_household_count': total_household_count,
    'approval_date': approval_date,
    'start_scheduled_date': start_scheduled_date,
    'start_actual_date': start_actual_date,
    'use_inspection_scheduled_date': use_inspection_scheduled_date,
    'use_inspection_date': use_inspection_date
  } ORDER BY
    coalesce(approval_date, '') DESC,
    purpose_name NULLS FIRST,
    structure_name NULLS FIRST,
    main_building_count NULLS FIRST,
    total_floor_area_m2 NULLS FIRST,
    total_household_count NULLS FIRST,
    approval_date NULLS FIRST,
    start_scheduled_date NULLS FIRST,
    start_actual_date NULLS FIRST,
    use_inspection_scheduled_date NULLS FIRST,
    use_inspection_date NULLS FIRST,
    mgmt_key NULLS FIRST
  ), 1, 50)} AS housing_permits
  FROM (
    SELECT DISTINCT
      place_id,
      mgmt_key,
      nullif(trim(purpose_name, ' '), '') AS purpose_name,
      nullif(trim(structure_name, ' '), '') AS structure_name,
      nullif(trim(main_building_count, ' '), '') AS main_building_count,
      nullif(trim(total_floor_area_m2, ' '), '') AS total_floor_area_m2,
      nullif(trim(total_household_count, ' '), '') AS total_household_count,
      nullif(trim(approval_date, ' '), '') AS approval_date,
      nullif(trim(start_scheduled_date, ' '), '') AS start_scheduled_date,
      nullif(trim(start_actual_date, ' '), '') AS start_actual_date,
      nullif(trim(use_inspection_scheduled_date, ' '), '') AS use_inspection_scheduled_date,
      nullif(trim(use_inspection_date, ' '), '') AS use_inspection_date
    FROM housing_permits
  )
  GROUP BY place_id
),
regular_inspections_lists AS (
  SELECT place_id, {'total': count(*), 'records': list_slice(list({
    'inspection_agency_name': inspection_agency_name,
    'inspection_start_date': inspection_start_date,
    'processed_date': processed_date
  } ORDER BY
    coalesce(inspection_start_date, '') DESC,
    inspection_agency_name NULLS FIRST,
    inspection_start_date NULLS FIRST,
    processed_date NULLS FIRST,
    mgmt_key NULLS FIRST
  ), 1, 50)} AS regular_inspections
  FROM regular_inspections
  GROUP BY place_id
),
parcels AS (
  SELECT place_id FROM permit_lists
  UNION SELECT place_id FROM building_outlines_lists
  UNION SELECT place_id FROM floor_overviews_lists
  UNION SELECT place_id FROM site_locations_lists
  UNION SELECT place_id FROM major_repairs_lists
  UNION SELECT place_id FROM temporary_buildings_lists
  UNION SELECT place_id FROM annex_parkings_lists
  UNION SELECT place_id FROM structures_lists
  UNION SELECT place_id FROM housing_permits_lists
  UNION SELECT place_id FROM regular_inspections_lists
)
SELECT
  place_id,
  to_json({
    'records': coalesce(permit_lists.records, []),
    'building_outlines': building_outlines_lists.building_outlines,
    'floor_overviews': floor_overviews_lists.floor_overviews,
    'site_locations': site_locations_lists.site_locations,
    'major_repairs': major_repairs_lists.major_repairs,
    'temporary_buildings': temporary_buildings_lists.temporary_buildings,
    'annex_parkings': annex_parkings_lists.annex_parkings,
    'structures': structures_lists.structures,
    'housing_permits': housing_permits_lists.housing_permits,
    'regular_inspections': regular_inspections_lists.regular_inspections
  })::VARCHAR AS building_permits_json,
  coalesce(permit_lists.total, 0) AS building_permit_total
FROM parcels
LEFT JOIN permit_lists USING (place_id)
LEFT JOIN building_outlines_lists USING (place_id)
LEFT JOIN floor_overviews_lists USING (place_id)
LEFT JOIN site_locations_lists USING (place_id)
LEFT JOIN major_repairs_lists USING (place_id)
LEFT JOIN temporary_buildings_lists USING (place_id)
LEFT JOIN annex_parkings_lists USING (place_id)
LEFT JOIN structures_lists USING (place_id)
LEFT JOIN housing_permits_lists USING (place_id)
LEFT JOIN regular_inspections_lists USING (place_id)
