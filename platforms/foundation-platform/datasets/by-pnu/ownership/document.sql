-- 필지마다 소유 문서 하나: 땅의 소유자는 100명까지 싣고 모두 센다. 집합건물 각 호의 소유자는 소유구분마다 수만 싣는다.
WITH each_owner AS (
  -- 원천에 여러 번 나온 줄은 그 수만큼의 사람이다.
  FROM owners
  UNION ALL
  SELECT owners.* FROM owners, unnest(range(source_row_count - 1)) WHERE source_row_count > 1
),
marked AS (
  -- 집합건물 일련번호가 비었거나 0뿐이면 땅의 소유자다.
  SELECT *, coalesce(regexp_matches(collective_building_serial_no, '^0*$'), true) AS of_land FROM each_owner
),
land AS (
  SELECT pnu, count(*) AS owner_total, list({
    'co_owner_serial_no': co_owner_serial_no,
    'ownership_kind_code': ownership_kind_code,
    'ownership_kind_name': ownership_kind_name,
    'residence_kind_code': residence_kind_code,
    'residence_kind_name': residence_kind_name,
    'state_agency_kind_code': state_agency_kind_code,
    'state_agency_kind_name': state_agency_kind_name,
    'ownership_change_reason_code': ownership_change_reason_code,
    'ownership_change_reason': ownership_change_reason,
    'ownership_changed_on': ownership_changed_on,
    'co_owner_count': co_owner_count::INTEGER
  } ORDER BY
    co_owner_serial_no NULLS FIRST,
    ownership_kind_code NULLS FIRST,
    ownership_kind_name NULLS FIRST,
    residence_kind_code NULLS FIRST,
    residence_kind_name NULLS FIRST,
    state_agency_kind_code NULLS FIRST,
    state_agency_kind_name NULLS FIRST,
    ownership_change_reason_code NULLS FIRST,
    ownership_change_reason NULLS FIRST,
    ownership_changed_on NULLS FIRST,
    co_owner_count::INTEGER NULLS FIRST
  ) AS owners
  FROM marked
  WHERE of_land
  GROUP BY pnu
),
units AS (
  SELECT pnu, sum(owners)::BIGINT AS unit_owner_total, list(
    {'ownership_kind_name': ownership_kind_name, 'count': owners}
    ORDER BY owners DESC, ownership_kind_name NULLS FIRST
  ) AS unit_owner_kinds
  FROM (
    SELECT pnu, ownership_kind_name, count(*) AS owners FROM marked WHERE NOT of_land GROUP BY pnu, ownership_kind_name
  )
  GROUP BY pnu
),
newest AS (
  SELECT
    pnu,
    max(ownership_changed_on) AS latest_changed_on,
    max(base_year_month) AS base_year_month,
    max(data_reference_date) AS data_reference_date
  FROM owners
  GROUP BY pnu
)
SELECT
  pnu,
  to_json({
    'owners': coalesce(list_slice(land.owners, 1, 100), []),
    'unit_owner_total': coalesce(unit_owner_total, 0),
    'unit_owner_kinds': coalesce(unit_owner_kinds, []),
    'latest_changed_on': latest_changed_on,
    'base_year_month': base_year_month,
    'data_reference_date': data_reference_date
  })::VARCHAR AS ownership_json,
  coalesce(owner_total, 0) AS owner_total
FROM newest LEFT JOIN land USING (pnu) LEFT JOIN units USING (pnu)
