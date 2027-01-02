-- 땅마다 에너지 하나: 가장 새 열두 달에 쓴 전기와 가스.
WITH reading AS (
  SELECT
    place_id,
    day_of(use_ym) AS use_ym,
    number_of(usage_amount) AS electricity,
    NULL AS gas,
    if_unread('months.electricity_usage', usage_amount, number_of(usage_amount)) AS unread
  FROM electricity
  UNION ALL
  SELECT
    place_id,
    day_of(use_ym),
    NULL,
    number_of(usage_amount),
    if_unread('months.gas_usage', usage_amount, number_of(usage_amount))
  FROM gas
),
month AS (
  -- 한 달의 줄들은 더한다. 못 읽은 줄이 있으면 더한 값도 모른다. 십진수로 더해야 줄의 차례와 상관없이 같은 값이다.
  SELECT
    place_id,
    use_ym,
    CASE WHEN count(*) FILTER (WHERE unread = 'months.electricity_usage') = 0
      THEN sum(electricity::DECIMAL(38, 3))::DOUBLE END AS electricity_usage,
    CASE WHEN count(*) FILTER (WHERE unread = 'months.gas_usage') = 0
      THEN sum(gas::DECIMAL(38, 3))::DOUBLE END AS gas_usage,
    list(unread) FILTER (WHERE unread IS NOT NULL) AS unread
  FROM reading
  WHERE use_ym IS NOT NULL
  GROUP BY place_id, use_ym
  QUALIFY row_number() OVER (PARTITION BY place_id ORDER BY use_ym DESC) <= 12
)
SELECT
  place_id,
  list({'use_ym': use_ym, 'electricity_usage': electricity_usage, 'gas_usage': gas_usage} ORDER BY use_ym DESC) AS months,
  max(use_ym) FILTER (WHERE gas_usage > 0) AS gas_last_used_month,
  flatten(list(unread) FILTER (WHERE unread IS NOT NULL)) AS unread
FROM month
GROUP BY place_id
