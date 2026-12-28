-- 장소마다 경매 문서 하나. 진행 중인 물건은 매각기일이 이른 것부터 191KiB, 매각결과는 새로운 것부터 50건·64KiB 까지 싣고 모두 센다.
WITH sized_rounds AS (
  SELECT
    *,
    sum(length(entry_json) + 1) OVER (
      PARTITION BY place_id ORDER BY sale_date, court_office_code, case_no, property_seq, item_seq
      ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW
    ) AS size
  FROM rounds
),
round_lists AS (
  SELECT place_id, string_agg(entry_json, ',' ORDER BY sale_date, court_office_code, case_no, property_seq, item_seq)
    FILTER (WHERE size <= 195584) AS entries
  FROM sized_rounds
  GROUP BY place_id
),
sized_sales AS (
  SELECT *, sum(length(entry_json) + 1) OVER newest AS size, row_number() OVER newest AS place
  FROM sale_results
  WINDOW newest AS (
    PARTITION BY place_id ORDER BY sale_date DESC NULLS LAST, court_office_code, case_no, property_seq, item_seq
    ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW
  )
),
sale_lists AS (
  SELECT
    place_id,
    count(*) AS total,
    string_agg(entry_json, ',' ORDER BY sale_date DESC NULLS LAST, court_office_code, case_no, property_seq, item_seq)
      FILTER (WHERE size <= 65536 AND place <= 50) AS entries
  FROM sized_sales
  GROUP BY place_id
)
SELECT
  place_id,
  '{"rounds":[' || coalesce(round_lists.entries, '')
  || '],"sale_results":[' || coalesce(sale_lists.entries, '')
  || '],"sale_result_total":' || coalesce(total, 0)
  || ',"source_datasets":["courtauction.go.kr"],"source_attribution":"대한민국법원 법원경매정보"}' AS court_auction_json
FROM round_lists FULL JOIN sale_lists USING (place_id)
