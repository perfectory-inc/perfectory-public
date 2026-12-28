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
parcel_buildings AS (
  SELECT buildings.place_id, to_json(list({
    'register_pk': buildings.register_pk,
    'id': catalog_id('building', buildings.register_pk),
    'parcel_id': buildings.place_id,
    'register_division_name': register_division_name,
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
  CAST(coalesce(buildings, '[]') AS VARCHAR) AS buildings_json,
  CAST(coalesce(units, '[]') AS VARCHAR) AS unlinked_units_json
FROM (SELECT place_id FROM buildings UNION SELECT place_id FROM unit_parcels) AS places
LEFT JOIN parcel_buildings USING (place_id)
LEFT JOIN (SELECT place_id, units FROM unit_entries WHERE title_pk IS NULL) AS unlinked USING (place_id)
