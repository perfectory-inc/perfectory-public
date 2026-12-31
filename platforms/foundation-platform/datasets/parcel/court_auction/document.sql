-- 땅마다 하나: 진행 중인 사건(사건 안에 물건, 물건 안에 회차)을 매각기일이 이른 것부터 모두, 지난 매각결과를 새로운 것부터 50건까지와 그 전체 수.
WITH items AS (
  SELECT
    place_id,
    court_office_code,
    case_no,
    property_seq,
    min(sale_date) AS first_day,
    struct_insert(any_value(item), rounds := list(round ORDER BY sale_date, item_seq)) AS item,
    any_value(court_case) AS court_case
  FROM rounds
  GROUP BY ALL
),
cases AS (
  SELECT
    place_id,
    court_office_code,
    case_no,
    min(first_day) AS soonest,
    struct_insert(any_value(court_case), items := list(item ORDER BY first_day, property_seq)) AS court_case
  FROM items
  GROUP BY ALL
),
running AS (
  SELECT place_id, list(court_case ORDER BY soonest, court_office_code, case_no) AS cases FROM cases GROUP BY place_id
),
sold AS (
  SELECT place_id, list(sale ORDER BY nth) FILTER (WHERE nth <= 50) AS sales, count(*) AS total
  FROM (
    SELECT
      *,
      row_number() OVER (
        PARTITION BY place_id ORDER BY sale_date DESC NULLS LAST, court_office_code, case_no, property_seq, item_seq
      ) AS nth
    FROM sale_results
  )
  GROUP BY place_id
)
SELECT
  place_id,
  CAST(homes_hidden(personal_numbers_hidden(CAST(to_json(coalesce(cases, [])) AS VARCHAR))) AS JSON) AS cases,
  CAST(homes_hidden(personal_numbers_hidden(CAST(to_json(coalesce(sales, [])) AS VARCHAR))) AS JSON) AS sale_results,
  coalesce(total, 0) AS sale_result_total
FROM running FULL JOIN sold USING (place_id)
