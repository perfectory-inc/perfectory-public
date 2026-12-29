-- 필지마다 토지 문서 하나. 부분이 없는 필지도 한 줄을 갖는다.
WITH judged AS (
  -- 포함(1)과 저촉(2)만 싣고 접함(3)은 뺀다. 한 필지에 같은 코드가 여럿이면 포함을 먼저 본다.
  SELECT
    place_id,
    zone_code,
    max(nullif(trim(zone_name, ' '), '')) AS zone_name,
    max(anchor_code) AS anchor_code,
    min(inclusion_code) AS inclusion_code
  FROM zonings JOIN zone_anchors USING (zone_code)
  WHERE inclusion_code IN ('1', '2')
  GROUP BY place_id, zone_code
),
zoning AS (
  SELECT place_id, to_json(list({
    'zone_code': zone_code,
    'zone_name': zone_name,
    'anchor_code': anchor_code,
    'inclusion_code': inclusion_code
  } ORDER BY inclusion_code, zone_code))::VARCHAR AS zonings_json
  FROM judged
  GROUP BY place_id
),
plan_line AS (
  SELECT DISTINCT
    place_id,
    zone_code,
    nullif(trim(zone_name, ' '), '') AS zone_name,
    inclusion_code,
    nullif(trim(remark, ' '), '') AS remark
  FROM zonings
),
regulation AS (
  -- 토지이용계획이 이 필지에 적은 것 전부에서 위의 용도지역으로 이미 보인 줄만 뺀다. 접함(3)도 싣는다.
  -- 줄이 하나도 없는 필지는 여기에 없어 빈 값으로 남는다: 아직 받은 자료가 없다는 뜻이고, 빈 목록과 다르다.
  SELECT place_id, to_json(coalesce(list({
    'zone_code': plan_line.zone_code,
    'zone_name': plan_line.zone_name,
    'inclusion_code': plan_line.inclusion_code,
    'remark': plan_line.remark
  } ORDER BY plan_line.inclusion_code, plan_line.zone_code, plan_line.zone_name NULLS FIRST, plan_line.remark NULLS FIRST)
    FILTER (WHERE judged.place_id IS NULL), []))::VARCHAR AS regulations_json
  FROM plan_line LEFT JOIN judged USING (place_id, zone_code, inclusion_code)
  GROUP BY place_id
),
price_numbers AS (
  -- 글자로 온 숫자. 소수점 아래는 버리고, 숫자가 아니면 비운다.
  SELECT
    place_id,
    pnu,
    TRY_CAST(regexp_extract(base_year, '^ *([+-]?[0-9]+)([.][0-9]*)? *$', 1) AS INTEGER) AS base_year,
    TRY_CAST(regexp_extract(base_month, '^ *([+-]?[0-9]+)([.][0-9]*)? *$', 1) AS INTEGER) AS base_month,
    TRY_CAST(regexp_extract(price_per_m2, '^ *([+-]?[0-9]+)([.][0-9]*)? *$', 1) AS BIGINT) AS price_per_m2,
    nullif(trim(announced_date, ' '), '') AS announced_date
  FROM prices
),
price_of_year AS (
  -- 해마다 하나. 7월 1일에 다시 매긴 필지는 그 해의 나중 값이다. 옛 번호와 지금 번호에 다 있는 해는 지금 번호의 값이다.
  SELECT price_numbers.* FROM price_numbers JOIN parcels USING (place_id)
  WHERE base_year > 0 AND base_month BETWEEN 1 AND 12 AND price_per_m2 >= 0
  QUALIFY row_number() OVER (
    PARTITION BY place_id, base_year
    ORDER BY base_month DESC, price_numbers.pnu = parcels.pnu DESC, price_per_m2 DESC, announced_date ASC NULLS FIRST
  ) = 1
),
price AS (
  -- 가장 새 공시지가 하나와 모든 해의 값. 0 은 원천이 값 없는 해에 적는 숫자라 해마다의 값에 싣지 않는다.
  SELECT place_id, to_json({
    'price_per_m2': arg_max(price_per_m2, base_year),
    'base_year': max(base_year),
    'base_month': arg_max(base_month, base_year),
    'announced_date': arg_max_null(announced_date, base_year),
    'history': coalesce(
      list({'base_year': base_year, 'price_per_m2': price_per_m2} ORDER BY base_year DESC) FILTER (WHERE price_per_m2 > 0),
      []
    )
  })::VARCHAR AS price_json
  FROM price_of_year GROUP BY place_id
),
characteristic AS (
  -- 한 필지에 줄이 둘이면 어느 쪽이 맞는지 알 수 없어 짓지 않는다.
  SELECT place_id, CASE WHEN count(*) > 1 THEN error('토지특성: 한 필지의 줄이 둘 이상이다') ELSE max(to_json({
    'land_category': land_category,
    'area_m2': area_m2::DOUBLE,
    'land_use_situation': land_use_situation,
    'terrain_height': terrain_height,
    'terrain_shape': terrain_shape,
    'road_contact': road_contact
  })::VARCHAR) END AS characteristics_json
  FROM characteristics
  WHERE area_m2::DOUBLE > 0 AND NOT isnan(area_m2::DOUBLE)
  GROUP BY place_id
),
forest AS (
  SELECT place_id, CASE WHEN count(*) > 1 THEN error('임야대장: 한 필지의 줄이 둘 이상이다') ELSE max(to_json({
    'land_category': land_category,
    'area_m2': area_m2::DOUBLE,
    'ownership_kind': ownership_kind_code,
    'ownership_kind_name': ownership_kind_name,
    'co_owner_count': co_owner_count::INTEGER
  })::VARCHAR) END AS forest_ledger_json
  FROM forests
  WHERE area_m2::DOUBLE > 0 AND NOT isnan(area_m2::DOUBLE) AND coalesce(co_owner_count::INTEGER, 0) >= 0
  GROUP BY place_id
),
transfer AS (
  -- 이동 하나는 (번호, 이동 순번, 필지 이력 순번)이다. 이력 순번이 없으면 어느 이동인지 알 수 없어 짓지 않는다.
  SELECT
    place_id,
    pnu,
    transfer_history_seq::BIGINT AS history_seq,
    CASE WHEN nullif(trim(parcel_history_seq, ' '), '') IS NULL THEN error('토지이동이력: 필지 이력 순번이 빈 줄이 있다')
      ELSE trim(parcel_history_seq, ' ') END AS own_seq,
    reason_code,
    reason,
    moved_at,
    erased_at,
    land_category,
    area_m2::DOUBLE AS area_m2,
    closure_seq
  FROM transfers
),
one_transfer AS (
  -- 옛 번호와 지금 번호 쪽에 다 적힌 이동은 지금 번호의 것 하나다.
  SELECT transfer.* FROM transfer JOIN parcels USING (place_id)
  QUALIFY row_number() OVER (
    PARTITION BY place_id, transfer.pnu, history_seq, own_seq
    ORDER BY reason_code ASC NULLS FIRST, reason ASC NULLS FIRST, moved_at ASC NULLS FIRST,
      erased_at ASC NULLS FIRST, land_category ASC NULLS FIRST, area_m2 ASC NULLS FIRST, closure_seq ASC NULLS FIRST
  ) = 1 AND rank() OVER (
    PARTITION BY place_id, moved_at, reason_code, reason
    ORDER BY transfer.pnu = parcels.pnu DESC, transfer.pnu DESC
  ) = 1
),
transfer_history AS (
  SELECT place_id, to_json(list({
    'reason': reason,
    'reason_code': reason_code,
    'moved_at': moved_at,
    'erased_at': erased_at,
    'land_category': land_category,
    'area_m2': area_m2,
    'history_seq': history_seq,
    'parcel_history_seq': own_seq,
    'closure_seq': closure_seq
  } ORDER BY moved_at DESC NULLS LAST, history_seq DESC, own_seq DESC))::VARCHAR AS transfer_history_json
  FROM one_transfer
  GROUP BY place_id
),
one_right AS (
  SELECT
    place_id,
    right_serial_no,
    building_name,
    coalesce(dong_name, '') AS dong,
    coalesce(floor_name, '') AS floor,
    coalesce(ho_name, '') AS ho,
    coalesce(room_name, '') AS room,
    right_ratio,
    closure_kind_name,
    closure_kind_code
  FROM land_rights
  QUALIFY row_number() OVER (
    PARTITION BY place_id, right_serial_no, dong, floor, ho, room
    ORDER BY building_name ASC NULLS FIRST, right_ratio ASC NULLS FIRST, closure_kind_code ASC NULLS FIRST,
      closure_kind_name ASC NULLS FIRST
  ) = 1
),
land_right AS (
  -- 문서에는 API 한 쪽 분량인 앞 200줄만 싣고, 수는 전부 센다.
  SELECT place_id, count(*) AS land_right_total, to_json(list_slice(list({
    'right_serial_no': right_serial_no,
    'building_name': building_name,
    'dong_name': dong,
    'floor_name': floor,
    'ho_name': ho,
    'room_name': room,
    'right_ratio': right_ratio,
    'closure_kind': closure_kind_name,
    'closure_kind_code': closure_kind_code
  } ORDER BY right_serial_no ASC NULLS FIRST, dong, floor, ho, room), 1, 200))::VARCHAR AS land_rights_json
  FROM one_right
  GROUP BY place_id
),
address AS (
  -- 옛 번호의 두 필지가 한 필지가 되면 같은 주소가 두 번 온다. 하나라도 대표지번이면 대표지번이다.
  -- 주소가 한 줄도 없는 시도는 모든 칸이 글자인 빈 표로 온다. 그래서 참·거짓으로 바꿔 읽는다.
  SELECT
    place_id,
    road_name,
    underground,
    building_main_no,
    building_sub_no,
    bool_or(representative_lot::BOOLEAN) AS representative_lot
  FROM road_addresses
  GROUP BY ALL
),
addressed AS (
  SELECT place_id, to_json(list({
    'road_name': road_name,
    'underground': underground,
    'building_main_no': building_main_no,
    'building_sub_no': building_sub_no,
    'representative_lot': representative_lot
  } ORDER BY representative_lot DESC, road_name, underground, building_main_no, building_sub_no))::VARCHAR
    AS road_addresses_json
  FROM address
  GROUP BY place_id
)
SELECT
  place_id,
  NULL AS kind,
  NULL AS area_m2,
  coalesce(zonings_json, '[]') AS zonings_json,
  regulations_json,
  price_json,
  characteristics_json,
  forest_ledger_json,
  coalesce(transfer_history_json, '[]') AS transfer_history_json,
  coalesce(land_rights_json, '[]') AS land_rights_json,
  coalesce(land_right_total, 0) AS land_right_total,
  NULL AS lineage_json,
  NULL AS attached_via_json,
  legal_dong_json,
  coalesce(road_addresses_json, '[]') AS road_addresses_json
FROM parcels
LEFT JOIN zoning USING (place_id)
LEFT JOIN regulation USING (place_id)
LEFT JOIN price USING (place_id)
LEFT JOIN characteristic USING (place_id)
LEFT JOIN forest USING (place_id)
LEFT JOIN transfer_history USING (place_id)
LEFT JOIN land_right USING (place_id)
LEFT JOIN legal_dongs USING (legal_dong_code)
LEFT JOIN addressed USING (place_id)
