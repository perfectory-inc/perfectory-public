-- 장소마다 경매 문서 하나. 진행 중인 물건은 하나도 빼지 않고 매각기일이 이른 것부터(큰 문서는 싣는 레인이 쪽으로 나눈다),
-- 매각결과는 새로운 것부터 50건까지 싣고 모두 센다.
WITH round_lists AS (
  SELECT
    place_id,
    string_agg(entry_json, ',' ORDER BY sale_date, court_office_code, case_no, property_seq, item_seq) AS entries
  FROM rounds
  GROUP BY place_id
),
placed_sales AS (
  SELECT
    *,
    row_number() OVER (
      PARTITION BY place_id ORDER BY sale_date DESC NULLS LAST, court_office_code, case_no, property_seq, item_seq
    ) AS place
  FROM sale_results
),
sale_lists AS (
  SELECT
    place_id,
    count(*) AS total,
    string_agg(entry_json, ',' ORDER BY place) FILTER (WHERE place <= 50) AS entries
  FROM placed_sales
  GROUP BY place_id
)
SELECT
  place_id,
  '{"rounds":[' || coalesce(round_lists.entries, '')
  || '],"sale_results":[' || coalesce(sale_lists.entries, '')
  || '],"sale_result_total":' || coalesce(total, 0)
  || ',"source_datasets":["courtauction.go.kr"],"source_attribution":"대한민국법원 법원경매정보"}' AS court_auction_json
FROM round_lists FULL JOIN sale_lists USING (place_id)
