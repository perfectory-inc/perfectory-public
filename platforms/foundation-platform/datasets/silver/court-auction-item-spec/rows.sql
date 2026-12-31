WITH answers_read AS (
  SELECT line_number, py_text(json_extract(request, '$.*.cortOfcCd')[1]) AS court_office_code,
         py_text(json_extract(request, '$.*.csNo')[1]) AS case_no,
         court_whole(json_extract(request, '$.*.dspslGdsSeq')[1]).value AS property_seq,
         json_extract(court_data(read_outcome, body), '$.dma_result') AS data
  FROM answers
), latest AS (
  SELECT * FROM answers_read
  WHERE py_truthy(json_extract(data, '$.dspslGdsDxdyInfo')) AND json_type(data, '$.dspslGdsDxdyInfo') = 'OBJECT'
  QUALIFY row_number() OVER (PARTITION BY court_office_code, case_no, property_seq ORDER BY line_number DESC) = 1
)
SELECT court_office_code, case_no, property_seq,
  py_text(json_extract(spec, '$.auctnGdsUsgCd')) AS item_usage_code,
  py_text(json_extract(spec, '$.auctnGdsStatCd')) AS item_status_code,
  py_text(json_extract(spec, '$.auctnDxdyGdsStatCd')) AS schedule_item_status_code,
  py_text(json_extract(spec, '$.realMulKind')) AS real_item_kind,
  court_whole(json_extract(spec, '$.aeeEvlAmt')) AS appraisal_amount_krw,
  court_whole(json_extract(spec, '$.fstPbancLwsDspslPrc')) AS minimum_bid_price_krw,
  court_whole(json_extract(spec, '$.flbdNcnt')) AS failed_bid_count,
  py_text(json_extract(spec, '$.bidDvsCd')) AS bid_kind_code,
  onbid_ymd(json_extract(spec, '$.dspslDxdyYmd')) AS sale_date,
  py_text(json_extract(spec, '$.fstDspslHm')) AS sale_time_raw,
  py_text(json_extract(spec, '$.dspslPlcNm')) AS sale_place,
  onbid_ymd(json_extract(spec, '$.bidBgngYmd')) AS bid_start_date,
  onbid_ymd(json_extract(spec, '$.bidEndYmd')) AS bid_end_date,
  onbid_ymd(json_extract(spec, '$.dspslDcsnDxdyYmd')) AS sale_decision_date,
  py_text(json_extract(spec, '$.dspslDcsnHm')) AS sale_decision_time_raw,
  py_text(json_extract(spec, '$.dspslDcsnPlcNm')) AS sale_decision_place,
  court_whole(json_extract(spec, '$.prchDposRate')) AS deposit_rate_percent,
  onbid_ymd(json_extract(spec, '$.gdsSpcfcWrtYmd')) AS spec_written_date,
  py_text(json_extract(spec, '$.ndstrcRghCtt')) AS assumed_rights,
  py_text(json_extract(spec, '$.sprfcExstcDts')) AS superficies,
  py_text(json_extract(spec, '$.gdsSpcfcRmk')) AS spec_remarks,
  py_text(json_extract(spec, '$.tprtyRnkHypthcStngDts')) AS first_rank_setting,
  py_text(json_extract(spec, '$.dspslGdsRmk')) AS item_remarks,
  py_text(json_extract(spec, '$.dspslGdsSpcfcEcdocId')) AS spec_document_id,
  line_number AS source_line_number
FROM (SELECT *, json_extract(data, '$.dspslGdsDxdyInfo') AS spec FROM latest)
