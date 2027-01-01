-- 땅마다 개별공시지가: 가장 새 해의 값과 해마다의 값. 0 은 원천이 값 없는 해에 적는 숫자다.
WITH month AS (
  SELECT
    place_id,
    prices.pnu,
    prices.pnu = parcels.pnu AS of_now,
    base_year::INTEGER AS base_year,
    base_month::INTEGER AS base_month,
    one_value(nullif(number_of(price_per_m2), 0)) AS price,
    one_value(nullif(trim(announced_date), '')) AS announced,
    if_disagrees('history.price_per_m2', nullif(number_of(price_per_m2), 0)) AS disagrees,
    min(if_unread('history.price_per_m2', price_per_m2, number_of(price_per_m2))) AS unread
  FROM prices JOIN parcels USING (place_id)
  GROUP BY ALL
),
year AS (
  -- 다시 매긴 해는 나중 달의 값이고, 옛 번호와 지금 번호에 다 있는 해는 지금 번호의 값이다. 그 값을 읽지 못한 해는 앞 달의 값으로 메우지 않는다.
  SELECT
    place_id,
    base_year,
    max({'base_month': base_month, 'of_now': of_now, 'pnu': pnu, 'price': price, 'announced': announced, 'disagrees': disagrees, 'unread': unread}) AS told
  FROM month
  WHERE price IS NOT NULL OR disagrees IS NOT NULL OR unread IS NOT NULL
  GROUP BY place_id, base_year
),
price AS (
  -- 값이 있는 해만 해마다의 값에 든다. 가장 새 값은 값이 있는 가장 새 해의 것이고, 어느 해인지 함께 낸다.
  SELECT
    place_id,
    max({'base_year': base_year, 'told': told}) FILTER (WHERE told.price IS NOT NULL) AS newest,
    list({'base_year': base_year, 'price_per_m2': told.price::BIGINT} ORDER BY base_year DESC)
      FILTER (WHERE told.price IS NOT NULL) AS history,
    list(told.disagrees) AS disagrees,
    list(told.unread) AS unread
  FROM year
  GROUP BY place_id
),
area AS (
  -- 토지(임야)대장 갈래의 넓이와 같다.
  SELECT place_id, coalesce(one_value(of_ledger), one_value(of_characteristic)) AS area_m2
  FROM (
    SELECT place_id, nullif(area_m2, 0) AS of_ledger, NULL AS of_characteristic FROM ledgers
    UNION ALL
    SELECT place_id, NULL, nullif(area_m2, 0) FROM characteristics
  )
  GROUP BY place_id
)
SELECT
  place_id,
  newest.told.price::BIGINT AS price_per_m2,
  round(newest.told.price::BIGINT * area_m2::DECIMAL(18, 3))::BIGINT AS total_krw,
  newest.base_year,
  newest.told.base_month,
  day_of(newest.told.announced) AS announced_date,
  history,
  disagrees,
  list_append(unread, if_unread('announced_date', newest.told.announced, day_of(newest.told.announced))) AS unread
FROM price LEFT JOIN area USING (place_id)
