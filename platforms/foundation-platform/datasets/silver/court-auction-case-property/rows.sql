WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no, court_data(read_outcome, body) AS data
  FROM answers
), latest AS (
  SELECT * FROM answers_read
  WHERE py_truthy(data)
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no ORDER BY line_number DESC) = 1
)
SELECT court_office_code, case_no,
  court_whole(json_extract(item, '$.dspslObjctSeq')).value AS object_seq,
  py_text(json_extract(item, '$.auctnLstDvsCd')) AS list_kind_code,
  py_text(json_extract(item, '$.auctnLstNm')) AS list_kind_name,
  py_text(json_extract(item, '$.ultmtDvsCd')) AS closure_kind_code,
  py_text(json_extract(item, '$.ultmtNm')) AS closure_kind_name,
  court_dong_code(item) AS legal_dong_code,
  py_text(json_extract(item, '$.rprsLtnoAddr')) AS lot_raw,
  py_text(json_extract(item, '$.bldNm')) AS building_name,
  py_text(json_extract(item, '$.bldDtlDts')) AS building_unit_raw,
  py_text(json_extract(item, '$.userSt')) AS print_address_raw,
  py_text(json_extract(item, '$.rgstRcrdYn')) AS register_record_yn,
  line_number AS source_line_number
FROM (SELECT court_office_code, case_no, line_number, unnest(court_items(json_extract(data, '$.dlt_rletCsDspslObjctLst')), max_depth := 2) FROM latest)
WHERE object_seq IS NOT NULL
QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, object_seq ORDER BY n) = 1
