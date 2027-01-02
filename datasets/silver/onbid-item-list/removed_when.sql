-- 물건 목록을 끝까지 읽었으면 한 줄. 목록은 입찰이 열린 회차만 주므로, 끝까지 읽은 목록에 없는 회차는 닫힌 회차다. 물어야 할
-- 짝(처분 방식 코드, 수의계약 여부)마다 끝을 봐야 한다: 여기까지 받은 수가 전체 건수에 닿은 쪽, 또는 아무것도 받기 전에 온 자료
-- 없음. 빈 쪽과 목록 중간의 자료 없음은 끝이 아니다.
WITH asked AS (
  SELECT unnest(json_keys(document, '$.property_division_codes')) AS division,
         json_extract_string(document, '$.item_list.private_contract_flags[*]') AS flags,
         json_extract(document, '$.result_codes.ok') AS ok,
         json_extract(document, '$.result_codes.no_data') AS no_data
  FROM onbid
), pages AS (
  SELECT line_number, json_extract_string(request, '$.prptDivCd') AS division,
         json_extract_string(request, '$.pvctTrgtYn') AS flag, unnest(onbid_answer(http_status, body))
  FROM answers
), counted AS (
  SELECT *, CASE json_type(item) WHEN 'OBJECT' THEN 1 WHEN 'ARRAY' THEN json_array_length(item) ELSE 0 END AS items
  FROM pages
), ended AS (
  SELECT DISTINCT division, flag
  FROM (
    SELECT c.*, a.no_data,
           coalesce(sum(items) FILTER (WHERE code = ok) OVER (PARTITION BY c.division, flag ORDER BY line_number), 0) AS so_far
    FROM counted c JOIN (SELECT DISTINCT ok, no_data FROM asked) a ON c.code IN (a.ok, a.no_data)
  )
  WHERE CASE WHEN code = no_data THEN so_far = 0 ELSE so_far >= onbid_whole(total_count).value END
)
SELECT true AS whole
FROM (SELECT division, unnest(flags) AS flag FROM asked WHERE NOT starts_with(division, '$'))
LEFT JOIN (SELECT *, true AS seen FROM ended) USING (division, flag)
HAVING bool_and(coalesce(seen, false))
