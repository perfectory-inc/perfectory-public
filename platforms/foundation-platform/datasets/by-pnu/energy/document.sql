-- 필지마다 에너지 문서 하나: 가장 새 열두 달의 전기와 가스 사용량.
WITH readings AS (
  -- 사용량은 글자로 온다. 숫자가 아닌 줄은 더하지 않고 따로 센다.
  SELECT place_id, use_ym, 'electricity' AS energy, usage_amount FROM electricity
  UNION ALL
  SELECT place_id, use_ym, 'gas' AS energy, usage_amount FROM gas
),
amounts AS (
  SELECT
    place_id,
    use_ym,
    energy,
    CASE WHEN regexp_matches(usage_amount, '^\s*-?[0-9]+(\.[0-9]+)?\s*$')
      THEN regexp_replace(usage_amount, '^\s+|\s+$', '', 'g')::DECIMAL(38, 3) END AS usage
  FROM readings
),
months AS (
  SELECT
    place_id,
    use_ym,
    sum(usage) FILTER (WHERE energy = 'electricity') AS electricity_usage,
    count(*) FILTER (WHERE energy = 'electricity') AS electricity_rows,
    sum(usage) FILTER (WHERE energy = 'gas') AS gas_usage,
    count(*) FILTER (WHERE energy = 'gas') AS gas_rows,
    count(*) FILTER (WHERE usage IS NULL) AS unread
  FROM amounts
  GROUP BY place_id, use_ym
  QUALIFY row_number() OVER (PARTITION BY place_id ORDER BY use_ym DESC NULLS LAST) <= 12
)
SELECT place_id, to_json({
  'months': list({
    'use_ym': use_ym,
    'electricity_usage': electricity_usage,
    'electricity_rows': electricity_rows,
    'gas_usage': gas_usage,
    'gas_rows': gas_rows
  } ORDER BY use_ym DESC NULLS LAST),
  'electricity_unit': 'kWh',
  'latest_use_ym': max(use_ym),
  'unparsed_usage_rows': sum(unread)::BIGINT
})::VARCHAR AS energy_json
FROM months
GROUP BY place_id
