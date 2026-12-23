-- 필지마다 등록공장 문서 하나: 회사 이름 차례로 50곳까지 싣고, 수는 모두 센다.
WITH cleaned AS (
  -- 빈칸만 있는 값은 없는 값이다. 다듬은 뒤 같은 줄은 공장 하나다(원천은 순번만 다른 같은 공장을 여러 번 적는다).
  SELECT DISTINCT
    pnu,
    nullif(trim(company_name, ' '), '') AS company_name,
    nullif(trim(complex_name, ' '), '') AS complex_name,
    nullif(trim(products, ' '), '') AS products
  FROM factories
),
ranked AS (
  SELECT *, row_number() OVER (
    PARTITION BY pnu ORDER BY company_name NULLS LAST, complex_name NULLS LAST, products NULLS LAST
  ) AS place
  FROM cleaned
)
SELECT
  pnu,
  to_json({'records': list({
    'company_name': company_name,
    'complex_name': complex_name,
    'products': products
  } ORDER BY place) FILTER (WHERE place <= 50)})::VARCHAR AS factories_json,
  count(*) AS factory_total
FROM ranked
GROUP BY pnu
