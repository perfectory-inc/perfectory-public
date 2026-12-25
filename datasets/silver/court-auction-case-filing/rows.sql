WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no, court_data(read_outcome, body) AS data
  FROM answers
), latest AS (
  SELECT * FROM answers_read
  WHERE py_truthy(data)
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY line_number DESC) = 1
)
SELECT court_office_code, case_no, n AS filing_seq,
  onbid_ymd(json_extract(item, '$.ofdocRcptYmd')) AS received_date,
  parts.role AS filer_role, parts.kind AS document_kind, parts.action AS action,
  py_text(json_extract(item, '$.rcptRslt')) AS result,
  line_number AS source_line_number
FROM (
  SELECT *, court_filing(json_extract(item, '$.rcptDts')) AS parts
  FROM (SELECT court_office_code, case_no, line_number, unnest(court_items(json_extract(data, '$.dlt_ofdocDtsLst')), max_depth := 2) FROM latest)
)
