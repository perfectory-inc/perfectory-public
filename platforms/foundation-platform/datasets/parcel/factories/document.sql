-- 땅마다 등록공장 하나: 회사 이름 차례로 쉰 곳까지 싣고, 수는 모두 센다.
WITH factory AS (
  -- 다듬은 뒤 같은 줄은 공장 하나다. 원천은 순번만 다른 같은 공장을 여러 번 적는다.
  SELECT
    place_id,
    nullif(trim(company_name), '') AS company_name,
    nullif(trim(complex_name), '') AS complex_name,
    nullif(trim(products), '') AS products,
    -- 같은 공장이 다른 까닭으로도 이 땅에 놓였으면 그 까닭이 이긴다.
    bool_and(pnu_basis IS NOT DISTINCT FROM 'road_address_representative') AS representative_lot
  FROM factories
  GROUP BY ALL
),
ranked AS (
  SELECT *, row_number() OVER (PARTITION BY place_id ORDER BY company_name, complex_name, products) AS nth
  FROM factory
)
SELECT
  place_id,
  list({
    'company_name': company_name,
    'complex_name': complex_name,
    'products': products,
    'representative_lot': representative_lot
  } ORDER BY nth) FILTER (WHERE nth <= 50) AS records,
  count(*) AS total
FROM ranked
GROUP BY place_id
