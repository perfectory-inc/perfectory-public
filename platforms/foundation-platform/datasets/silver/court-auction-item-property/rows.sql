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
)
SELECT court_office_code, case_no, property_seq,
  court_whole(json_extract(item, '$.dspslObjctSeq')).value AS object_seq,
  py_text(json_extract(item, '$.auctnLstDvsCd')) AS list_kind_code,
  py_text(json_extract(item, '$.rletDvsDts')) AS realty_kind,
  py_text(json_extract(item, '$.pjbBuldList')) AS building_structure,
  py_text(json_extract(item, '$.objctArDts')) AS area_raw,
  py_text(json_extract(item, '$.ldcgDts')) AS land_category,
  court_whole(json_extract(item, '$.aeeEvlAmt')) AS appraisal_amount_krw,
  py_text(json_extract(item, '$.lclDspslGdsLstUsgCd')) AS usage_lcls_code,
  py_text(json_extract(item, '$.mclDspslGdsLstUsgCd')) AS usage_mcls_code,
  py_text(json_extract(item, '$.sclDspslGdsLstUsgCd')) AS usage_scls_code,
  court_dong_code(item) AS legal_dong_code,
  py_text(json_extract(item, '$.rprsLtnoAddr')) AS lot_raw,
  py_text(json_extract(item, '$.pnuNoCtt')) AS source_pnu_raw,
  py_text(json_extract(item, '$.bldNm')) AS building_name,
  py_text(json_extract(item, '$.bldDtlDts')) AS building_unit_raw,
  py_text(json_extract(item, '$.userPrintSt')) AS print_address_raw,
  court_decimal(json_extract(item, '$.stXcrd')) AS x_raw,
  court_decimal(json_extract(item, '$.stYcrd')) AS y_raw,
  court_blank_zero(court_decimal(json_extract(item, '$.dspslStkNmrtVal'))) AS share_numerator,
  court_blank_zero(court_decimal(json_extract(item, '$.dspslStkDnmnVal'))) AS share_denominator,
  py_text(json_extract(item, '$.rgstRdngYn')) AS register_read_yn,
  line_number AS source_line_number
FROM (SELECT court_office_code, case_no, property_seq, line_number, unnest(court_items(json_extract(data, '$.gdsDspslObjctLst')), max_depth := 2) FROM latest)
WHERE object_seq IS NOT NULL
QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, property_seq, object_seq ORDER BY n) = 1
