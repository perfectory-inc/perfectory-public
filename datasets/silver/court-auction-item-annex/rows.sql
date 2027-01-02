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
), grouped AS (
  -- 목록의 목록으로 온다.
  SELECT court_office_code, case_no, property_seq, line_number, unnest(json_extract(data, '$.gdsNotSugtBldLsstAll[*]')) AS listed,
         generate_subscripts(json_extract(data, '$.gdsNotSugtBldLsstAll[*]'), 1) AS place
  FROM latest
)
SELECT court_office_code, case_no, property_seq,
  court_whole(json_extract(item, '$.dspslObjctSeq')).value AS object_seq,
  row_number() OVER (PARTITION BY court_office_code, case_no, property_seq, object_seq ORDER BY place, n) AS annex_seq,
  py_text(json_extract(item, '$.etcUsgCtt')) AS usage_raw,
  py_text(json_extract(item, '$.bldStrcDts')) AS structure_raw,
  py_text(json_extract(item, '$.bldArDts')) AS area_raw,
  court_whole(json_extract(item, '$.evlAmt')) AS appraisal_amount_krw,
  py_text(json_extract(item, '$.sugtBsdsBldRmk')) AS remarks,
  line_number AS source_line_number
FROM (SELECT * EXCLUDE (listed), unnest(court_items(listed), max_depth := 2) FROM grouped)
WHERE object_seq IS NOT NULL
