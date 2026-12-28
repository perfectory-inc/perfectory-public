-- 장소마다 없어진 건물 문서 하나: 철거·멸실 신고와 건축물대장 말소. 날짜가 최근인 것부터 50건까지 싣고, 수는 모두 센다.
-- 둘은 다른 사실이라 저마다의 이름과 날짜로 적는다. 같은 장소에 연면적이 같은 신고와 말소가 3년 안에 있으면 한 건물로 보아 한 줄에 적되,
-- 신고 하나에 말소 하나씩만 맺는다. 3년: 연면적이 같은 가장 가까운 신고의 98%가 이 안에 있고, 그 밖은 우연히 겹치는 만큼이다(2026-12 판).
WITH written AS (
  -- 같은 줄은 원본 글자로 가린다. 빈칸이 다른 두 줄은 두 건이다.
  SELECT
    *,
    row_number() OVER (PARTITION BY place_id ORDER BY one::VARCHAR) AS report,
    nullif(round(try_cast(trim(total_floor_area_m2, ' ') AS DOUBLE), 2), 0) AS area,
    try_strptime(greatest(
      coalesce(trim(demolition_loss_date, ' '), ''),
      coalesce(trim(demolition_end_date, ' '), ''),
      coalesce(trim(demolition_start_date, ' '), '')
    ), '%Y%m%d')::DATE AS day
  FROM (SELECT DISTINCT * FROM reports) one
),
ledgers AS (
  -- 폐쇄는 대장만 새로 만든 것일 수 있고 일부말소는 뜻이 적힌 곳이 없어, 건물이 없어졌다는 말소만 읽는다.
  SELECT
    * EXCLUDE (tot_area, closure_kind_name),
    trim(closure_kind_name, ' ') AS closure_kind_name,
    tot_area AS ledger_area,
    nullif(round(try_cast(trim(tot_area, ' ') AS DOUBLE), 2), 0) AS area,
    try_strptime(trim(closure_date, ' '), '%Y%m%d')::DATE AS day
  FROM closed
  WHERE trim(closure_kind_name, ' ') = '말소'
),
gone AS (
  -- 사용승인일과 연면적이 같은 건물이 지금 대장에 있으면 없어진 건물이 아니다.
  SELECT * FROM ledgers
  WHERE NOT EXISTS (
    FROM standing
    WHERE standing.place_id = ledgers.place_id
      AND round(standing.floor_area_m2, 2) = ledgers.area
      AND trim(standing.approval_date_raw, ' ') = nullif(trim(ledgers.use_apr_day, ' '), '')
  )
),
events AS (
  SELECT place_id, area, day, report, NULL AS mgmt_key FROM written WHERE area IS NOT NULL AND day IS NOT NULL
  UNION ALL
  SELECT place_id, area, day, NULL, mgmt_key FROM gone WHERE area IS NOT NULL AND day IS NOT NULL
),
apart AS (
  SELECT *, coalesce(day > lag(day) OVER (PARTITION BY place_id, area ORDER BY day) + INTERVAL 3 YEAR, false) AS starts
  FROM events
),
spells AS (
  SELECT *, count(*) FILTER (WHERE starts) OVER (PARTITION BY place_id, area ORDER BY day) AS spell FROM apart
),
numbered AS (
  SELECT *, row_number() OVER (
    PARTITION BY place_id, area, spell, report IS NULL ORDER BY day, report, mgmt_key
  ) AS place
  FROM spells
),
dated AS (
  SELECT r.place_id, r.report, l.mgmt_key
  FROM numbered r JOIN numbered l USING (place_id, area, spell, place)
  WHERE r.report IS NOT NULL AND l.mgmt_key IS NOT NULL
),
-- 날짜가 없는 신고는 멀다고 볼 근거가 없으니, 짝이 남은 말소와 맺는다.
undated AS (
  SELECT r.place_id, r.report, l.mgmt_key
  FROM (
    SELECT place_id, area, report, row_number() OVER (PARTITION BY place_id, area ORDER BY report) AS place
    FROM written WHERE area IS NOT NULL AND day IS NULL
  ) r
  JOIN (
    SELECT place_id, area, mgmt_key, row_number() OVER (PARTITION BY place_id, area ORDER BY day, mgmt_key) AS place
    FROM gone ANTI JOIN dated USING (place_id, mgmt_key) WHERE area IS NOT NULL
  ) l USING (place_id, area, place)
),
paired AS (FROM dated UNION ALL FROM undated),
buildings AS (
  SELECT
    coalesce(w.place_id, g.place_id) AS place_id,
    w.demolition_kind_name,
    w.demolition_start_date,
    w.demolition_end_date,
    w.demolition_loss_date,
    coalesce(w.total_floor_area_m2, g.ledger_area) AS total_floor_area_m2,
    w.building_count,
    coalesce(w.main_purpose_name, g.main_purps_cd_nm) AS main_purpose_name,
    coalesce(w.structure_name, g.strct_cd_nm) AS structure_name,
    g.closure_kind_name AS register_closure_kind_name,
    g.closure_date AS register_closure_date,
    g.use_apr_day AS use_approval_date,
    w.report,
    g.mgmt_key
  FROM (SELECT * FROM written LEFT JOIN paired USING (place_id, report)) w
  FULL JOIN gone g ON g.place_id = w.place_id AND g.mgmt_key = w.mgmt_key
),
ranked AS (
  -- 날짜는 YYYYMMDD 글자라 글자 차례가 날짜 차례다. 나머지 칸은 차례가 늘 같게 한다.
  SELECT *, row_number() OVER (
    PARTITION BY place_id
    ORDER BY
      greatest(
        coalesce(trim(demolition_loss_date, ' '), ''),
        coalesce(trim(demolition_end_date, ' '), ''),
        coalesce(trim(demolition_start_date, ' '), ''),
        coalesce(trim(register_closure_date, ' '), '')
      ) DESC,
      demolition_kind_name NULLS FIRST,
      demolition_start_date NULLS FIRST,
      demolition_end_date NULLS FIRST,
      demolition_loss_date NULLS FIRST,
      total_floor_area_m2 NULLS FIRST,
      building_count NULLS FIRST,
      main_purpose_name NULLS FIRST,
      structure_name NULLS FIRST,
      mgmt_key NULLS FIRST
  ) AS place
  FROM buildings
)
SELECT
  place_id,
  to_json({'records': list({
    'demolition_kind_name': nullif(trim(demolition_kind_name, ' '), ''),
    'demolition_start_date': nullif(trim(demolition_start_date, ' '), ''),
    'demolition_end_date': nullif(trim(demolition_end_date, ' '), ''),
    'demolition_loss_date': nullif(trim(demolition_loss_date, ' '), ''),
    'total_floor_area_m2': nullif(trim(total_floor_area_m2, ' '), ''),
    'building_count': nullif(trim(building_count, ' '), ''),
    'main_purpose_name': nullif(trim(main_purpose_name, ' '), ''),
    'structure_name': nullif(trim(structure_name, ' '), ''),
    'register_closure_kind_name': nullif(register_closure_kind_name, ''),
    'register_closure_date': nullif(trim(register_closure_date, ' '), ''),
    'use_approval_date': nullif(trim(use_approval_date, ' '), '')
  } ORDER BY place) FILTER (WHERE place <= 50)})::VARCHAR AS demolitions_json,
  count(*) AS demolition_total
FROM ranked
GROUP BY place_id
