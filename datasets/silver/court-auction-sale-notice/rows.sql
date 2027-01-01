WITH notices AS (
  SELECT
    py_text(json_extract(item, '$.cortOfcCd')) AS court_office_code,
    py_text(json_extract(item, '$.jdbnCd')) AS department_code,
    onbid_ymd(json_extract(item, '$.dspslDxdyYmd')).value AS sale_date,
    py_text(json_extract(item, '$.bidDvsCd')) AS bid_kind_code,
    item, line_number
  FROM (SELECT line_number, unnest(court_items(json_extract(court_data(read_outcome, body), '$.dlt_rletDspslPbancLst')), max_depth := 2) FROM answers)
  WHERE court_office_code IS NOT NULL AND department_code IS NOT NULL AND sale_date IS NOT NULL AND bid_kind_code IS NOT NULL
  QUALIFY row_number() OVER (PARTITION BY court_office_code, department_code, sale_date, bid_kind_code ORDER BY line_number DESC, n DESC) = 1
), details AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.jdbnCd')[1]) AS department_code,
         onbid_ymd(json_extract(request, '$.*.dspslDxdyYmd')[1]).value AS sale_date,
         py_text(json_extract(request, '$.*.bidDvsCd')[1]) AS bid_kind_code,
         court_whole(json_extract(data, '$.result.dspslPbanc.csCnt')) AS case_count
  FROM (SELECT *, court_data(read_outcome, body) AS data FROM answers, court
        WHERE json_extract_string(operation, '$') = json_extract_string(document, '$.sale_notices.detail_operation'))
  WHERE data IS NOT NULL
)
SELECT court_office_code, department_code, sale_date, bid_kind_code,
  py_text(json_extract(item, '$.cortAuctnJdbnNm')) AS department_name,
  py_text(json_extract(item, '$.jdbnTelno')) AS department_phone,
  py_text(json_extract(item, '$.dspslPlcNm')) AS sale_place,
  py_text(json_extract(item, '$.fstDspslHm')) AS first_time_raw,
  py_text(json_extract(item, '$.scndDspslHm')) AS second_time_raw,
  py_text(json_extract(item, '$.thrdDspslHm')) AS third_time_raw,
  py_text(json_extract(item, '$.fothDspslHm')) AS fourth_time_raw,
  onbid_ymd(json_extract(item, '$.bidBgngYmd')) AS bid_start_date,
  onbid_ymd(json_extract(item, '$.bidEndYmd')) AS bid_end_date,
  court_whole(json_extract(item, '$.corCnt')) AS correction_count,
  court_whole(json_extract(item, '$.canCnt')) AS cancellation_count,
  CASE WHEN d.line_number > n.line_number THEN d.case_count END AS case_count,
  n.line_number AS source_line_number
FROM notices n
-- 사건의 수는 공고를 목록에서 본 뒤에 물은 답만 말한다.
LEFT JOIN details d USING (court_office_code, department_code, sale_date, bid_kind_code)
QUALIFY row_number() OVER (PARTITION BY court_office_code, department_code, sale_date, bid_kind_code ORDER BY d.line_number > n.line_number DESC NULLS LAST, d.line_number DESC) = 1
