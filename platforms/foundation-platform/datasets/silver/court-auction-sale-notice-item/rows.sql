WITH details AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.jdbnCd')[1]) AS department_code,
         onbid_ymd(json_extract(request, '$.*.dspslDxdyYmd')[1]).value AS sale_date,
         py_text(json_extract(request, '$.*.bidDvsCd')[1]) AS bid_kind_code,
         json_extract(data, '$.result') AS result
  FROM (SELECT *, court_data(read_outcome, body) AS data FROM answers, court
        WHERE json_extract_string(operation, '$') = json_extract_string(document, '$.sale_notices.detail_operation'))
  WHERE data IS NOT NULL
), latest AS (
  SELECT * FROM details
  QUALIFY row_number() OVER (PARTITION BY court_office_code, department_code, sale_date, bid_kind_code ORDER BY line_number DESC) = 1
), items AS (
  SELECT court_office_code, department_code, sale_date, bid_kind_code, line_number, list, unnest(court_items(json_extract(result, path)), max_depth := 2)
  FROM latest, (VALUES ('sale', '$.dspslPbanc.pbancInfo.lst'), ('correction', '$.crrctPbancLst'), ('cancellation', '$.rtrcnPbancLst')) lists(list, path)
)
SELECT court_office_code, department_code, sale_date, bid_kind_code, list, n AS list_seq,
  -- 중복 사건은 다음 줄에 적는다.
  nullif(trim(split_part(court_plain(json_extract(item, '$.csNo')), chr(10), 1), py_ws()), '') AS user_case_no,
  py_text(json_extract(item, '$.dspslGdsCsNo')) AS sale_case_no,
  court_whole(json_extract(item, '$.dspslSeq')) AS property_seq,
  coalesce(py_text(json_extract(item, '$.usgNm')), py_text(json_extract(item, '$.dspslUsgNm'))) AS usage_name,
  court_amount(json_extract(item, '$.aeeEvlAmt')) AS appraisal_amount_krw,
  court_amount(json_extract(item, '$.lwsDspslPrc')) AS minimum_bid_price_krw,
  court_plain(json_extract(item, '$.dspslRmk')) AS remarks,
  court_plain(json_extract(item, '$.st')) AS property_text,
  court_plain(json_extract(item, '$.crrctCtt')) AS change_text,
  onbid_ymd(json_extract(item, '$.crrctPbancYmd')) AS change_date,
  py_text(json_extract(item, '$.rletPbancDvsCd')) AS notice_kind_code,
  line_number AS source_line_number
FROM items
