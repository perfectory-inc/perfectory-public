-- 쪽을 넘기는 사이에 목록이 밀리면 같은 물건이 두 번 온다. 뒤에 온 답이 새 답이다.
SELECT * EXCLUDE (item, n, line_number),
  court_lot_pnu(item) AS source_code_pnu_raw,
  line_number AS source_line_number
FROM (
  SELECT line_number, n, item, unnest(court_search_item(item))
  FROM (SELECT line_number, unnest(page.dlt_srchResult) AS item, generate_subscripts(page.dlt_srchResult, 1) AS n
        FROM (SELECT line_number, court_search(http_status, body) AS page FROM answers))
)
QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, property_seq, item_seq ORDER BY line_number DESC, n DESC) = 1
