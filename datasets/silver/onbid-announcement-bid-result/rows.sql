-- 온비드 공고의 개찰 결과 목록. 열쇠가 없는 줄은 싣지 않는다. 한 저장본이 같은 열쇠를 두 번 답하면 뒤에 온 답이 새 답이다.
SELECT
  onbid_whole(item['onbidPbancNo']).value AS onbid_pbanc_no,
  onbid_whole(item['pbctNo']).value AS pbct_no,
  py_text(item['pbancMngNo']) AS pbanc_mng_no,
  py_text(item['pbctNsq']) AS pbct_nsq,
  py_text(item['pbctsn']) AS pbctsn,
  py_text(item['pbancKindCd']) AS pbanc_kind_cd,
  py_text(item['pbancKindNm']) AS pbanc_kind_nm,
  py_text(item['prptDivCd']) AS prpt_div_cd,
  py_text(item['prptDivNm']) AS prpt_div_nm,
  py_text(item['dspsMthodCd']) AS dsps_mthod_cd,
  py_text(item['dspsMthodNm']) AS dsps_mthod_nm,
  py_text(item['onbidPbancNm']) AS onbid_pbanc_nm,
  py_text(item['orgNm']) AS org_nm,
  py_text(item['rspbSbrNm']) AS rspb_sbr_nm,
  onbid_ymd(item['pbancYmd']) AS pbanc_ymd,
  onbid_kst(item['cltrOpbdDt']) AS cltr_opbd_dt,
  py_text(item['exctStatCd']) AS exct_stat_cd,
  py_text(item['exctStatNm']) AS exct_stat_nm,
  line_number AS source_line_number
FROM (SELECT line_number, unnest(onbid_items(onbid_answer(http_status, body)), max_depth := 2) FROM answers)
WHERE onbid_pbanc_no IS NOT NULL AND pbct_no IS NOT NULL
QUALIFY row_number() OVER (PARTITION BY onbid_pbanc_no, pbct_no ORDER BY line_number DESC, ordinal DESC) = 1
