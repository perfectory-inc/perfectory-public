-- 부속지번이 적힌 대장마다 그 건물이 선 땅 전부를, 그 땅 하나하나에 한 줄씩 낸다. 함께 선 땅 하나의 넓이가 바뀌면 나머지 땅의 줄도 바뀐다.
WITH written AS (
  SELECT
    mgmt_key AS register_pk, register_kind_name, pnu AS site_pnu, 'site' AS role, pnu,
    [coalesce(trim(part), '') FOR part IN [san_gubun, bonbeon, bubeon, sigungu_cd, bjdong_cd]] AS parts
  FROM sub_parcels
  UNION ALL
  SELECT
    mgmt_key, register_kind_name, pnu, 'attached', sub_pnu,
    [coalesce(trim(part), '') FOR part IN [sub_san_gubun, sub_bonbeon, sub_bubeon, sub_sigungu_cd, sub_bjdong_cd]]
  FROM sub_parcels
),
here AS MATERIALIZED (
  FROM door SEMI JOIN written USING (pnu)
),
near AS MATERIALIZED (
  -- 그 땅들의 번호 모두. 원천은 땅을 옛 번호로 적고 있기도 하다.
  FROM door SEMI JOIN here USING (place_id)
),
lot AS (
  -- 대지 하나에 여러 줄이 오고, 한 땅이 두 번호로 오기도 한다. 번호를 못 만드는 땅은 적힌 그대로 하나다.
  SELECT DISTINCT
    register_pk,
    coalesce(stood.place_id, site_pnu, '') AS site,
    role,
    coalesce(here.place_id, known.place_id) AS place_id,
    coalesce(here.shown_pnu, written.pnu) AS pnu,
    CASE WHEN written.pnu IS NULL THEN parts END AS parts,
    here.place_id IS NOT NULL AS live,
    known.place_id IS NOT NULL AS ended
  FROM written
  LEFT JOIN here AS stood ON stood.pnu = site_pnu
  LEFT JOIN here ON here.pnu = written.pnu
  LEFT JOIN known ON known.pnu = written.pnu
  -- 자기 대지를 부속지번으로 적은 줄은 다른 땅이 아니다.
  WHERE role = 'site' OR written.pnu IS NULL OR coalesce(here.place_id, written.pnu) <> coalesce(stood.place_id, site_pnu, '')
),
merged AS (
  -- "12-3, 산 4번과 합병": 그 땅이 있는 동의 지번들이다. 다르게 적힌 문장은 아무 땅도 말하지 않는다.
  SELECT DISTINCT
    near.place_id,
    left(near.pnu, 10) || CASE WHEN form.mountain = '산' THEN '2' ELSE '1' END || lpad(form.main, 4, '0') || lpad(form.sub, 4, '0') AS pnu
  FROM (
    SELECT place_id, regexp_extract(trim(jibun), '^(산)? ?([0-9]{1,4})(-([0-9]{1,4}))?$', ['mountain', 'main', 'dash', 'sub']) AS form
    FROM (
      SELECT place_id, unnest(string_split(regexp_extract(trim(reason), '^(.+?) ?번과 합병$', 1), ',')) AS jibun
      FROM transfers JOIN near USING (pnu)
      WHERE reason_code = '30'
    )
  )
  JOIN near USING (place_id)
  WHERE form.main <> ''
),
swallowed AS (
  SELECT DISTINCT register_pk, site, merged.pnu
  FROM lot JOIN merged USING (place_id)
  WHERE live
),
area AS (
  -- 토지(임야)대장 갈래의 넓이와 같다. 두 번호로 적힌 땅은 보이는 번호의 줄을 읽는다.
  SELECT place_id, coalesce(one_value(of_ledger), one_value(of_characteristic)) AS area_m2
  FROM (
    SELECT place_id, nullif(area_m2, 0) AS of_ledger, NULL AS of_characteristic
    FROM ledgers JOIN near USING (pnu)
    QUALIFY rank() OVER (PARTITION BY place_id ORDER BY pnu = shown_pnu DESC, pnu DESC) = 1
    UNION ALL
    SELECT place_id, NULL, nullif(area_m2, 0)
    FROM characteristics JOIN near USING (pnu)
    QUALIFY rank() OVER (PARTITION BY place_id ORDER BY pnu = shown_pnu DESC, pnu DESC) = 1
  )
  GROUP BY place_id
),
judged AS (
  SELECT
    lot.*,
    -- 필지고유번호의 뒤 아홉 자리: 대지면 1, 산이면 2, 그리고 본번과 부번. 블록으로 적힌 땅에는 지번이 없다.
    CASE
      WHEN pnu IS NOT NULL THEN pnu[11:]
      WHEN regexp_full_match(parts[1], '[01]') AND regexp_full_match(parts[2], '[0-9]{1,4}') AND regexp_full_match(parts[3], '[0-9]{0,4}')
        THEN parts[1]::INTEGER + 1 || lpad(parts[2], 4, '0') || lpad(parts[3], 4, '0')
    END AS lot_no,
    CASE
      WHEN live THEN 'live'
      -- 합쳐진 땅은 이미 함께 선 다른 땅의 일부다.
      WHEN ended OR swallowed.pnu IS NOT NULL THEN 'gone'
      ELSE 'unknown'
    END AS state,
    CASE WHEN live THEN area_m2 END AS area_m2
  FROM lot
  LEFT JOIN area USING (place_id)
  LEFT JOIN swallowed USING (register_pk, site, pnu)
),
register AS (
  SELECT
    register_pk,
    site,
    list({
      'place_id': place_id,
      'pnu': pnu,
      'jibun': CASE WHEN lot_no[1] = '2' THEN '산 ' ELSE '' END || lot_no[2:5]::INTEGER
        || CASE WHEN lot_no[6:] <> '0000' THEN '-' || lot_no[6:]::INTEGER ELSE '' END,
      'role': role,
      'state': state,
      'area_m2': area_m2
    } ORDER BY role DESC, pnu NULLS LAST)[:100] AS lots,
    count(*) AS lot_total,
    sum(area_m2::DECIMAL(18, 3))::DOUBLE AS area_m2,
    CASE
      WHEN bool_or(pnu IS NULL) THEN 'lot_without_pnu'
      WHEN bool_or(state = 'unknown') THEN 'lot_unknown'
      WHEN bool_or(state = 'live' AND area_m2 IS NULL) THEN 'lot_without_area'
    END AS reason
  FROM judged
  GROUP BY register_pk, site
  HAVING bool_or(role = 'attached')
),
kind AS (
  SELECT mgmt_key AS register_pk, min(register_kind_name) AS register_kind_name FROM sub_parcels GROUP BY mgmt_key
),
recap AS (
  SELECT
    mgmt_key AS register_pk,
    one_value(nullif(number_of(plot_area_m2), 0)) AS plot,
    if_disagrees('register_plot_area_m2', nullif(number_of(plot_area_m2), 0)) AS disagrees,
    min(if_unread('register_plot_area_m2', plot_area_m2, number_of(plot_area_m2))) AS unread
  FROM recaps
  GROUP BY mgmt_key
)
SELECT
  lot.pnu,
  register_pk,
  register_kind_name,
  lots,
  lot_total,
  CASE WHEN reason IS NULL THEN register.area_m2 END AS land_area_m2,
  reason AS land_area_unknown_reason,
  plot AS register_plot_area_m2,
  disagrees,
  unread
FROM register
JOIN lot USING (register_pk, site)
JOIN kind USING (register_pk)
LEFT JOIN recap USING (register_pk)
WHERE live
