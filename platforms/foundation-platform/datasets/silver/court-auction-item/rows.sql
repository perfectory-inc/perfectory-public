-- minmaePrice 는 마지막으로 치른 기일의 최저가이고, 다음 기일의 것은 notifyMinmaePrice1 이다.
SELECT * EXCLUDE (item, line_number) REPLACE (court_whole(item.notifyMinmaePrice1) AS minimum_bid_price_krw),
  court_lot_pnu(item) AS source_code_pnu_raw,
  py_text(item.maemulUtilCd) AS item_usage_code,
  py_text(item.ipchalGbncd) AS bid_kind_code,
  onbid_ymd(item.ipgiganFday) AS bid_start_date,
  onbid_ymd(item.ipgiganTday) AS bid_end_date,
  py_text(item.mulBigo) AS item_remarks,
  line_number AS source_line_number
FROM (
  SELECT line_number, item, unnest(court_search_item(item))
  FROM (SELECT line_number, unnest(court_search(http_status, body).dlt_srchResult) AS item FROM answers)
)
