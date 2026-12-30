-- 장소마다 경매 문서 하나. 진행 중인 목록은 하나도 빼지 않고 매각기일이 이른 것부터(큰 문서는 싣는 레인이 쪽으로 나눈다),
-- 매각결과는 새로운 것부터 50건까지 싣고 모두 센다.
-- 물건과 사건은 저마다 한 번만 싣고 목록이 번호로 가리킨다. 호실마다 파는 사건은 같은 상세가 호실 수만큼 되풀이된다.
WITH named AS (
  SELECT
    *,
    row_number() OVER (PARTITION BY place_id, court_office_code, case_no, property_seq ORDER BY sale_date, item_seq) = 1
      AS first_item,
    row_number() OVER (PARTITION BY place_id, court_office_code, case_no ORDER BY sale_date, property_seq, item_seq) = 1
      AS first_case
  FROM rounds
),
round_lists AS (
  SELECT
    place_id,
    string_agg(entry_json, ',' ORDER BY sale_date, court_office_code, case_no, property_seq, item_seq) AS entries,
    string_agg(item_json, ',' ORDER BY court_office_code, case_no, property_seq) FILTER (WHERE first_item) AS items,
    string_agg(case_json, ',' ORDER BY court_office_code, case_no) FILTER (WHERE first_case) AS cases
  FROM named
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
  homes_hidden(personal_numbers_hidden('{"rounds":[' || coalesce(round_lists.entries, '')
  || '],"items":[' || coalesce(round_lists.items, '')
  || '],"cases":[' || coalesce(round_lists.cases, '')
  || '],"sale_results":[' || coalesce(sale_lists.entries, '')
  || '],"sale_result_total":' || coalesce(total, 0)
  || ',"source_datasets":["courtauction.go.kr"],"source_attribution":"대한민국법원 법원경매정보"}')) AS court_auction_json
FROM round_lists FULL JOIN sale_lists USING (place_id)
