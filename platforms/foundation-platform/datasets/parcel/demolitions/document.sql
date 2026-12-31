-- 땅마다 없어진 건물 하나: 철거·멸실 신고와 건축물대장 말소. 날이 최근인 것부터 쉰 건까지 싣고, 수는 모두 센다.
-- 둘은 다른 사실이라 저마다의 이름과 날로 적는다. 한 땅에 연면적이 같은 신고와 말소가 3년 안에 있으면 한 건물로 보아 한 줄에 적되,
-- 신고 하나에 말소 하나씩만 맺는다. 3년: 연면적이 같은 가장 가까운 신고의 98%가 이 안에 있고, 그 밖은 우연히 겹치는 만큼이다(2026-12 판).
WITH report AS (
  -- 같은 줄은 원본 글자로 가린다. 빈칸이 다른 두 줄은 두 건이다.
  SELECT
    *,
    row_number() OVER (PARTITION BY place_id ORDER BY one::VARCHAR) AS report,
    round(nullif(number_of(total_floor_area_m2), 0), 2) AS area,
    try_strptime(greatest(trim(demolition_loss_date), trim(demolition_end_date), trim(demolition_start_date)), '%Y%m%d')::DATE AS day
  FROM (SELECT DISTINCT * FROM reports) one
),
gone AS (
  -- 폐쇄는 대장만 새로 만든 것일 수 있고 일부말소는 뜻이 적힌 곳이 없어, 건물이 없어졌다는 말소만 읽는다.
  SELECT
    *,
    round(nullif(number_of(tot_area), 0), 2) AS area,
    try_strptime(trim(closure_date), '%Y%m%d')::DATE AS day
  FROM closed
  WHERE trim(closure_kind_name) = '말소'
    -- 사용승인일과 연면적이 같은 건물이 지금 대장에 있으면 없어진 건물이 아니다.
    AND NOT EXISTS (
      FROM standing
      WHERE standing.place_id = closed.place_id
        AND round(standing.floor_area_m2, 2) = round(nullif(number_of(closed.tot_area), 0), 2)
        AND trim(standing.approval_date_raw) = nullif(trim(closed.use_apr_day), '')
    )
),
event AS (
  SELECT place_id, area, day, report, NULL AS mgmt_key FROM report WHERE area IS NOT NULL AND day IS NOT NULL
  UNION ALL
  SELECT place_id, area, day, NULL, mgmt_key FROM gone WHERE area IS NOT NULL AND day IS NOT NULL
),
apart AS (
  SELECT *, coalesce(day > lag(day) OVER (PARTITION BY place_id, area ORDER BY day) + INTERVAL 3 YEAR, false) AS starts
  FROM event
),
spell AS (
  SELECT *, count(*) FILTER (WHERE starts) OVER (PARTITION BY place_id, area ORDER BY day) AS spell FROM apart
),
numbered AS (
  SELECT *, row_number() OVER (
    PARTITION BY place_id, area, spell, report IS NULL ORDER BY day, report, mgmt_key
  ) AS nth
  FROM spell
),
dated AS (
  SELECT r.place_id, r.report, l.mgmt_key
  FROM numbered r JOIN numbered l USING (place_id, area, spell, nth)
  WHERE r.report IS NOT NULL AND l.mgmt_key IS NOT NULL
),
undated AS (
  -- 날이 없는 신고는 멀다고 볼 근거가 없으니, 짝이 남은 말소와 맺는다.
  SELECT r.place_id, r.report, l.mgmt_key
  FROM (
    SELECT place_id, area, report, row_number() OVER (PARTITION BY place_id, area ORDER BY report) AS nth
    FROM report WHERE area IS NOT NULL AND day IS NULL
  ) r
  JOIN (
    SELECT place_id, area, mgmt_key, row_number() OVER (PARTITION BY place_id, area ORDER BY day, mgmt_key) AS nth
    FROM gone ANTI JOIN dated USING (place_id, mgmt_key) WHERE area IS NOT NULL
  ) l USING (place_id, area, nth)
),
paired AS (FROM dated UNION ALL FROM undated),
building AS (
  SELECT
    coalesce(r.place_id, g.place_id) AS place_id,
    r.report,
    g.mgmt_key,
    {
      'demolition_kind_name': nullif(trim(r.demolition_kind_name), ''),
      'demolition_start_date': day_of(r.demolition_start_date),
      'demolition_end_date': day_of(r.demolition_end_date),
      'demolition_loss_date': day_of(r.demolition_loss_date),
      'total_floor_area_m2': coalesce(nullif(number_of(r.total_floor_area_m2), 0), nullif(number_of(g.tot_area), 0)),
      'building_count': try_cast(number_of(r.building_count) AS BIGINT),
      'main_purpose_name': coalesce(nullif(trim(r.main_purpose_name), ''), nullif(trim(g.main_purps_cd_nm), '')),
      'structure_name': coalesce(nullif(trim(r.structure_name), ''), nullif(trim(g.strct_cd_nm), '')),
      'register_closure_kind_name': trim(g.closure_kind_name),
      'register_closure_date': day_of(g.closure_date),
      'use_approval_date': day_of(g.use_apr_day)
    } AS building,
    [
      if_unread('records.demolition_start_date', r.demolition_start_date, day_of(r.demolition_start_date)),
      if_unread('records.demolition_end_date', r.demolition_end_date, day_of(r.demolition_end_date)),
      if_unread('records.demolition_loss_date', r.demolition_loss_date, day_of(r.demolition_loss_date)),
      if_unread(
        'records.total_floor_area_m2',
        coalesce(r.total_floor_area_m2, g.tot_area),
        coalesce(number_of(r.total_floor_area_m2), number_of(g.tot_area))
      ),
      if_unread('records.building_count', r.building_count, number_of(r.building_count)),
      if_unread('records.register_closure_date', g.closure_date, day_of(g.closure_date)),
      if_unread('records.use_approval_date', g.use_apr_day, day_of(g.use_apr_day))
    ] AS unread
  FROM (FROM report LEFT JOIN paired USING (place_id, report)) r
  FULL JOIN gone g ON g.place_id = r.place_id AND g.mgmt_key = r.mgmt_key
),
ranked AS (
  SELECT *, row_number() OVER (
    PARTITION BY place_id
    ORDER BY
      greatest(
        building.demolition_loss_date,
        building.demolition_end_date,
        building.demolition_start_date,
        building.register_closure_date
      ) DESC NULLS LAST,
      building,
      report,
      mgmt_key
  ) AS nth
  FROM building
)
SELECT
  place_id,
  list(building ORDER BY nth) FILTER (WHERE nth <= 50) AS records,
  count(*) AS total,
  list_distinct(flatten(list(unread))) AS unread
FROM ranked
GROUP BY place_id
