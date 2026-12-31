-- 건물마다 그 안의 호실과 기준일마다의 공시가격. 0 은 원천이 안 적은 값이다.
WITH notice AS (
  SELECT
    place_id,
    register_pk,
    unit_pk,
    day_of(base_date) AS base_day,
    coalesce(day_of(notice_date), '') AS notice_day,
    one_value(nullif(number_of(price_won), 0)) AS price,
    if_disagrees('units.official_price_history.price_won', nullif(number_of(price_won), 0)) AS disagrees,
    min(if_unread('units.official_price_history.price_won', price_won, number_of(price_won))) AS unread,
    min(if_unread('units.official_price_history.base_date', base_date, base_day)) AS undated
  FROM prices
  GROUP BY ALL
),
day AS (
  -- 다시 공시한 기준일은 가장 늦은 공시의 값이다. 그 값을 읽지 못했거나 한 공시의 값이 둘이면 앞 공시의 값으로 메우지 않는다.
  SELECT
    place_id,
    register_pk,
    unit_pk,
    base_day,
    max({'notice_day': notice_day, 'price': price, 'disagrees': disagrees, 'unread': unread}) AS told,
    min(undated) AS undated
  FROM notice
  WHERE price IS NOT NULL OR disagrees IS NOT NULL OR unread IS NOT NULL
  GROUP BY ALL
),
unit AS (
  SELECT
    place_id,
    register_pk,
    catalog_id('building_unit', unit_pk) AS id,
    list({'base_date': base_day, 'price_won': told.price::BIGINT} ORDER BY base_day DESC)
      FILTER (WHERE base_day IS NOT NULL AND told.price IS NOT NULL) AS history,
    min(told.disagrees) AS disagrees,
    min(told.unread) AS unread,
    min(undated) AS undated
  FROM day
  GROUP BY ALL
)
SELECT
  place_id,
  coalesce(unit.register_pk, '') AS member,
  -- 값이 하나도 안 남은 건물은 문서가 없다.
  CASE WHEN count(history) > 0 THEN unit.register_pk END AS register_pk,
  list({'id': id, 'official_price_history': history} ORDER BY id) FILTER (WHERE history IS NOT NULL) AS units,
  [min(disagrees)] AS disagrees,
  [min(unread), min(undated)] AS unread
FROM unit
GROUP BY place_id, unit.register_pk
