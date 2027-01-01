WITH histories AS (
  SELECT
    place_id,
    title_pk,
    catalog_id('building_unit', mgm_bldrgst_pk) AS id,
    CASE
      WHEN count(*) > count(DISTINCT base_date)
        OR bool_or(price_won IS NULL OR price_won < 0 OR NOT regexp_full_match(base_date, '[0-9]{8}'))
        THEN error('공동주택 공시가격: 한 호의 기준일이 겹치거나 값이 잘못됐다')
      ELSE list({'base_date': base_date, 'price_won': price_won} ORDER BY base_date DESC)
    END AS official_price_history
  FROM prices GROUP BY place_id, title_pk, mgm_bldrgst_pk
)
SELECT
  place_id,
  -- 근거를 갖고 붙은 건물이 없는 호는 그 필지의 빈 번호 아래에 모인다.
  coalesce(catalog_id('building', title_pk), '00000000-0000-0000-0000-000000000000') AS building_id,
  CAST(to_json(list({'id': id, 'official_price_history': official_price_history} ORDER BY id)) AS VARCHAR) AS units_json
FROM histories
GROUP BY place_id, title_pk
