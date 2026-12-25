-- 온비드 물건 상세에서 사진을 뺀 나머지. 열쇠가 없는 줄은 싣지 않는다. 한 저장본이 같은 물건을 두 번 답하면 뒤에 온 답이 새 답이다.
SELECT
  py_text(item['cltrMngNo']) AS cltr_mng_no,
  onbid_whole(item['pbctCdtnNo']) AS pbct_cdtn_no,
  onbid_json_text(item['sqmsList']) AS sqms_list_json,
  onbid_json_text(item['apslEvlClgList']) AS apsl_evl_clg_list_json,
  onbid_json_text(item['leasInfList']) AS leas_inf_list_json,
  onbid_json_text(item['rgstPrmrInfList']) AS rgst_prmr_inf_list_json,
  onbid_json_text(item['dtbtRqrMtrsList']) AS dtbt_rqr_mtrs_list_json,
  onbid_json_text(item['ocpyRelList']) AS ocpy_rel_list_json,
  onbid_json_text(item['papsInf']) AS paps_inf_json,
  py_text(item['zadrNm']) AS zadr_nm,
  py_text(item['cltrRadr']) AS cltr_radr,
  py_text(item['locVntyPscdCont']) AS loc_vnty_pscd_cont,
  py_text(item['icdlCdtnCont']) AS icdl_cdtn_cont,
  py_text(item['utlzPscdCont']) AS utlz_pscd_cont,
  py_text(item['cltrEtcCont']) AS cltr_etc_cont,
  py_text(item['dsplVldCont']) AS dspl_vld_cont,
  py_text(item['purrQlfcCont']) AS purr_qlfc_cont,
  py_text(item['pytnMtrsCont']) AS pytn_mtrs_cont,
  onbid_ymd(item['frstPbancYmd']) AS frst_pbanc_ymd,
  onbid_json_text(item['batcBidCltrClgList']) AS batc_bid_cltr_clg_list_json,
  onbid_json_text(item['crtnLstClgList']) AS crtn_lst_clg_list_json,
  line_number AS source_line_number
FROM (SELECT line_number, unnest(onbid_items(onbid_answer(http_status, body)), max_depth := 2) FROM answers)
WHERE cltr_mng_no IS NOT NULL
QUALIFY row_number() OVER (PARTITION BY cltr_mng_no ORDER BY line_number DESC, ordinal DESC) = 1
