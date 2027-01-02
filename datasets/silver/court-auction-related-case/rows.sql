WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no, court_data(read_outcome, body) AS data
  FROM answers
), latest AS (
  SELECT * FROM answers_read
  WHERE py_truthy(data)
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY line_number DESC) = 1
), listed AS (
  SELECT court_office_code, case_no, 1 AS part, line_number, unnest(court_items(json_extract(data, '$.dlt_rletReltCsLst')), max_depth := 2) FROM latest
  UNION ALL
  SELECT court_office_code, case_no, 2 AS part, line_number, unnest(court_items(json_extract(data, '$.dlt_dpcnMrgTrnscsCsRlet')), max_depth := 2) FROM latest
)
SELECT court_office_code, case_no,
  row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY part, n) AS related_seq,
  CASE part WHEN 1 THEN 'related' ELSE 'merged' END AS list,
  -- 두 목록은 법원 코드의 칸 이름이 다르고, 관계의 이름은 관련 사건에만 있다.
  py_text(CASE part WHEN 1 THEN json_extract(item, '$.reltCsCortOfcCd') ELSE json_extract(item, '$.reltCortOfcCd') END) AS related_court_office_code,
  py_text(json_extract(item, '$.reltCsNo')) AS related_case_no,
  py_text(json_extract(item, '$.userReltCsNo')) AS related_user_case_no,
  py_text(json_extract(item, '$.reltCsDvsCd')) AS relation_kind_code,
  CASE part WHEN 1 THEN py_text(json_extract(item, '$.reltCsDvsNm')) END AS relation_kind_name,
  py_text(json_extract(item, '$.cortOfcNm')) AS related_court_name,
  line_number AS source_line_number
FROM listed
