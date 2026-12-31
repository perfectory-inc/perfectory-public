WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no,
         court_whole(json_extract(request, '$.*.dspslGdsSeq')[1]).value AS property_seq,
         json_extract(court_data(read_outcome, body), '$.dma_result') AS data
  FROM answers
), latest AS (
  SELECT * FROM answers_read
  WHERE json_type(data) = 'OBJECT'
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, property_seq ORDER BY line_number DESC) = 1
)
SELECT court_office_code, case_no, property_seq, n AS schedule_seq,
  onbid_ymd(json_extract(item, '$.dxdyYmd')) AS schedule_date,
  py_text(json_extract(item, '$.dxdyHm')) AS schedule_time_raw,
  py_text(json_extract(item, '$.auctnDxdyKndCd')) AS schedule_kind_code,
  py_text(json_extract(item, '$.dxdyPlcNm')) AS schedule_place,
  py_text(json_extract(item, '$.auctnDxdyRsltCd')) AS result_code,
  py_text(json_extract(item, '$.auctnDxdyGdsStatCd')) AS schedule_item_status_code,
  -- 값이 없는 기일은 0 으로 온다.
  court_blank_zero(court_whole(json_extract(item, '$.tsLwsDspslPrc'))) AS minimum_bid_price_krw,
  court_blank_zero(court_whole(json_extract(item, '$.dspslAmt'))) AS sale_amount_krw,
  onbid_ymd(json_extract(item, '$.bidBgngYmd')) AS bid_start_date,
  onbid_ymd(json_extract(item, '$.bidEndYmd')) AS bid_end_date,
  line_number AS source_line_number
FROM (SELECT court_office_code, case_no, property_seq, line_number, unnest(court_items(json_extract(data, '$.gdsDspslDxdyLst')), max_depth := 2) FROM latest)
