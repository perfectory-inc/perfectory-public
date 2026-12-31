WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no, court_data(read_outcome, body) AS data
  FROM answers
), latest AS (
  SELECT *, json_extract(data, '$.dma_ordTsCurstExmnMngInf') AS info, court_whole(json_extract(data, '$.dma_ordTsCurstExmnMngInf.ordTsCnt')).value AS round_seq FROM answers_read
  WHERE round_seq IS NOT NULL AND json_type(info) = 'OBJECT'
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, round_seq ORDER BY line_number DESC) = 1
)
SELECT court_office_code, case_no, round_seq,
  court_whole(json_extract(item, '$.objctSeq')).value AS object_seq,
  court_whole(json_extract(item, '$.dspslObjctSeq')) AS sale_object_seq,
  py_text(json_extract(item, '$.auctnLstDvsCd')) AS list_kind_code,
  py_text(json_extract(item, '$.auctnPossRltnCd')) AS possession_code,
  py_text(json_extract(item, '$.gdsPossCtt')) AS possession_text,
  py_text(json_extract(item, '$.rletLstRmk')) AS remarks,
  court_whole(json_extract(item, '$.lesCnt')) AS lease_count,
  py_text(json_extract(item, '$.ldcgDts')) AS land_category,
  py_text(json_extract(item, '$.objctArDts')) AS area_raw,
  py_text(json_extract(item, '$.rprsLtnoAddr')) AS lot_raw,
  py_text(json_extract(item, '$.bldNm')) AS building_name,
  py_text(json_extract(item, '$.bldDtlDts')) AS building_unit_raw,
  py_text(json_extract(item, '$.printSt')) AS print_address_raw,
  line_number AS source_line_number
FROM (SELECT court_office_code, case_no, round_seq, line_number, unnest(court_items(json_extract(data, '$.dlt_ordTsCurstExmnRletLst')), max_depth := 2) FROM latest)
WHERE object_seq IS NOT NULL
QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, round_seq, object_seq ORDER BY n) = 1
