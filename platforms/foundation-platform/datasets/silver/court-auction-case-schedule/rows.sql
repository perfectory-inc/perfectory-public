WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no, court_data(read_outcome, body) AS data
  FROM answers
), latest AS (
  SELECT * FROM answers_read
  WHERE py_truthy(data)
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY line_number DESC) = 1
), held AS (
  SELECT court_office_code, case_no, line_number,
    court_whole(json_extract(item, '$.dspslGdsSeq')).value AS property_seq,
    onbid_ymd(json_extract(item, '$.dxdyYmd')).value AS schedule_date,
    py_text(json_extract(item, '$.auctnDxdyKndCd')) AS schedule_kind_code,
    py_text(json_extract(item, '$.dxdyHm')) AS schedule_time_raw,
    py_text(json_extract(item, '$.dxdyPlcNm')) AS schedule_place,
    py_text(json_extract(item, '$.auctnDxdyRsltCd')) AS result_code
  FROM (SELECT court_office_code, case_no, line_number, unnest(court_items(json_extract(data, '$.dlt_rletCsGdsDtsDxdyInf')), max_depth := 2) FROM latest)
  WHERE result_code IS NOT NULL AND schedule_kind_code IS NOT NULL
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, property_seq, schedule_date, schedule_kind_code ORDER BY n DESC) = 1
), properties AS (
  -- 물건의 줄은 목적물마다 되풀이된다. 01 은 매각기일이다.
  SELECT court_office_code, case_no, line_number, '01' AS schedule_kind_code,
    court_whole(json_extract(item, '$.dspslGdsSeq')).value AS property_seq,
    onbid_ymd(json_extract(item, '$.dspslDxdyYmd')).value AS schedule_date,
    py_text(json_extract(item, '$.fstDspslHm')) AS schedule_time_raw,
    court_blank_zero(court_whole(json_extract(item, '$.fstPbancLwsDspslPrc'))) AS minimum_bid_price_krw,
    court_whole(json_extract(item, '$.prchDposRate')) AS deposit_rate_percent,
    court_blank_zero(court_whole(json_extract(item, '$.dspslAmt'))) AS sale_amount_krw
  FROM (SELECT court_office_code, case_no, line_number, unnest(court_items(json_extract(data, '$.dlt_dspslGdsDspslObjctLst')), max_depth := 2) FROM latest)
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, property_seq ORDER BY n) = 1
)
SELECT court_office_code, case_no, property_seq, 'held' AS list, schedule_date, schedule_kind_code,
  held.schedule_time_raw, schedule_place, result_code,
  NULL AS minimum_bid_price_krw, NULL AS deposit_rate_percent, sale_amount_krw,
  held.line_number AS source_line_number
FROM held LEFT JOIN properties USING (court_office_code, case_no, property_seq, schedule_date, schedule_kind_code)
WHERE property_seq IS NOT NULL AND schedule_date IS NOT NULL
UNION ALL
-- 매각이 끝나면 새 날이 정해지기 전에 다음 값이 먼저 적힌다. 결과가 적힌 날의 줄에서는 값을 읽지 않는다.
SELECT court_office_code, case_no, property_seq, 'coming' AS list, schedule_date, schedule_kind_code,
  schedule_time_raw, NULL, NULL, minimum_bid_price_krw, deposit_rate_percent, NULL, line_number
FROM properties ANTI JOIN held USING (court_office_code, case_no, property_seq, schedule_date, schedule_kind_code)
WHERE property_seq IS NOT NULL AND schedule_date IS NOT NULL
