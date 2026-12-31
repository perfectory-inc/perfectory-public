-- 쪽을 넘기는 사이에 목록이 밀리면 같은 물건이 두 번 온다. 뒤에 온 답이 새 답이다.
-- minmaePrice 는 마지막으로 치른 기일의 최저가이고, 다음 기일의 것은 notifyMinmaePrice1 이다.
SELECT * EXCLUDE (item, n, line_number) REPLACE (court_whole(item.notifyMinmaePrice1) AS minimum_bid_price_krw),
  court_lot_pnu(item) AS source_code_pnu_raw,
  py_text(item.maemulUtilCd) AS item_usage_code,
  py_text(item.ipchalGbncd) AS bid_kind_code,
  onbid_ymd(item.ipgiganFday) AS bid_start_date,
  onbid_ymd(item.ipgiganTday) AS bid_end_date,
  py_text(item.mulBigo) AS item_remarks,
  line_number AS source_line_number
FROM (
  SELECT line_number, n, item, unnest(court_search_item(item))
  FROM (SELECT line_number, unnest(page.dlt_srchResult) AS item, generate_subscripts(page.dlt_srchResult, 1) AS n
        FROM (SELECT line_number, court_search(http_status, body) AS page FROM answers))
)
QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, property_seq, item_seq ORDER BY line_number DESC, n DESC) = 1
