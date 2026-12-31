-- 진행 중인 물건의 목록을 끝까지 읽었으면 한 줄. 물어야 할 조건마다 여기까지 받은 수가 전체 건수에 닿아야 한다.
-- 빈 쪽은 끝이 아니다: 전체 건수를 적지 않은 답과 목록 중간의 빈 답도 비어 있다. 기일의 범위를 적지 않은 물음에는 원천이 날마다 밀리는 범위로 답하므로 세지 않는다. 물건이 하나도 없는 목록은 끝난
-- 목록이 아니라 잘못된 답이다.
WITH conditions AS (
  SELECT unnest(json_extract(document, '$.item_search.conditions[*]')) AS condition,
         '$.' || json_extract_string(document, '$.item_search.date_window.start_field') AS starts,
         '$.' || json_extract_string(document, '$.item_search.date_window.end_field') AS ends
  FROM court
), pages AS (
  SELECT line_number, json_extract(request, '$.*')[1] AS asked, coalesce(len(page.dlt_srchResult), 0) AS items,
         court_whole(page.dma_pageInfo.totalCnt).value AS total
  FROM (SELECT line_number, request, court_search(http_status, body) AS page FROM answers)
  WHERE page IS NOT NULL
), counted AS (
  SELECT condition, items, total, sum(items) OVER (PARTITION BY condition ORDER BY line_number) AS so_far
  FROM pages, conditions
  WHERE json_contains(asked, condition) AND py_truthy(json_extract(asked, starts)) AND py_truthy(json_extract(asked, ends))
)
SELECT bool_and(ended) AS whole
FROM (SELECT condition, coalesce(bool_or(so_far >= total), false) AS ended
      FROM conditions LEFT JOIN counted USING (condition) GROUP BY condition)
HAVING (SELECT sum(items) FROM pages) > 0
