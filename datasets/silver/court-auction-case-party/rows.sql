WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no, court_data(read_outcome, body) AS data
  FROM answers
), latest AS (
  SELECT * FROM answers_read
  WHERE py_truthy(data)
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY line_number DESC) = 1
)
SELECT court_office_code, case_no, n AS party_seq,
  py_text(json_extract(item, '$.auctnIntrpsDvsCd')) AS party_kind_code,
  py_text(json_extract(item, '$.auctnIntrpsDvsNm')) AS party_kind_name,
  py_text(json_extract(item, '$.intrpsNm')) AS party_name,
  line_number AS source_line_number
FROM (SELECT court_office_code, case_no, line_number, unnest(court_items(json_extract(data, '$.dlt_rletCsIntrpsLst')), max_depth := 2) FROM latest)
