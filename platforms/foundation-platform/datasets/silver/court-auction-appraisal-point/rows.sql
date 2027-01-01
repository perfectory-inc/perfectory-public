-- 요항은 사건의 것이라 물건마다 같은 것이 온다.
WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no,
         json_extract(court_data(read_outcome, body), '$.dma_result') AS data
  FROM answers
)
SELECT court_office_code, case_no, n AS point_seq,
  py_text(json_extract(item, '$.aeeWevlMnpntTbltDvsCd')) AS table_code,
  py_text(json_extract(item, '$.aeeWevlMnpntItmCd')) AS item_code,
  court_whole(json_extract(item, '$.aeeWevlMnpntDtlSeq')) AS detail_seq,
  py_text(json_extract(item, '$.aeeWevlMnpntCtt')) AS content,
  line_number AS source_line_number
FROM (SELECT court_office_code, case_no, line_number, unnest(court_items(json_extract(data, '$.aeeWevlMnpntLst')), max_depth := 2) FROM answers_read)
