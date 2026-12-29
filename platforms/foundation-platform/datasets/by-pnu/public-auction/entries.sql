-- 회차마다 한 줄: 온비드가 적은 필지 번호와, 문서에 실릴 조각 셋(회차, 그 물건, 그 공고).
-- 문서의 칸은 이름 순이다(사진과 물건 묶음의 겉만 빼고). 차례를 바꾸면 내용이 같은 문서도 지문이 달라져 모두 다시 쓰인다.
-- 온비드가 목록에 올려 둔 회차를 모두 싣는다. 입찰 마감이 없는 회차는 열렸는지 알 수 없어 뺀다.
-- 적재가 필지를 찾지 못한 회차는 온비드가 적은 번호로 싣는다. 지금 싣지 않는 물건은 여기서 빠진다.
WITH closed_items AS (SELECT cltr_mng_no FROM closings WHERE kind = 'case' AND cltr_mng_no IS NOT NULL),
closed_files AS (SELECT file_hash FROM closings WHERE file_hash IS NOT NULL),
rounds AS (
  SELECT * REPLACE (coalesce(pnu, CASE WHEN is_pnu(ltno_pnu_raw) THEN ltno_pnu_raw END) AS pnu)
  FROM items ANTI JOIN closed_items USING (cltr_mng_no)
  WHERE bid_ends_at IS NOT NULL
),
-- 목록 사진은 축소본이고 원본은 따로 받아 둔 같은 순번의 파일이다. 어느 종류가 어느 축소본의 원본인지는 원천 계약이 정한다.
original_kinds AS (
  SELECT
    document ->> ('$.media.fields.originals.' || field || '.media_kind') AS original_kind,
    document ->> ('$.media.fields.list.' || field) AS thumbnail_kind
  FROM (SELECT document, unnest(json_keys(document, '$.media.fields.originals')) AS field FROM onbid)
),
-- 서류는 검사 표가 보여 주는 파일로 적은 것만 부르고(내도 되는 쪽만 모은 파일), 나머지는 이름과 형식만 남긴다. 형식이 없는 줄은 처음부터 파일이 없다. 어느 종류가 서류인지는 원천 계약이 정하고, 다른 종류로 온 PDF 도 서류다. 서류든 사진이든 지금 싣지 않는 파일은 부르지 않는다.
-- 마지막 검사와 같은 규칙으로 받은 답만 본다. 규칙이 오르면 다시 검사하지 않은 서류는 문서에서 빠지니, 검사를 끝까지 돌린 뒤에 짓는다.
shown_papers AS (
  SELECT sha256, {'sha256': shown_sha256, 'size_bytes': CAST(shown_size_bytes AS BIGINT)} AS shown FROM paper_checks
  WHERE checker_version = (SELECT arg_max(checker_version, checked_at_utc) FROM paper_checks)
    AND shown_sha256 IS NOT NULL AND shown_sha256 NOT IN (FROM closed_files)
),
paper_kinds AS (
  SELECT document ->> ('$.media.fields.list.' || field) AS paper_kind
  FROM (SELECT document, unnest(from_json(document -> '$.media.fields.papers', '["VARCHAR"]')) AS field FROM onbid)
),
files AS (
  SELECT photos.* REPLACE (coalesce(shown.sha256, photos.sha256) AS sha256, coalesce(shown.size_bytes, photos.size_bytes) AS size_bytes)
  FROM photos LEFT JOIN shown_papers ON shown_papers.sha256 = photos.sha256
  WHERE (NOT not_served(photos.sha256, media_format) AND media_kind NOT IN (SELECT paper_kind FROM paper_kinds) AND photos.sha256 NOT IN (FROM closed_files)) OR shown IS NOT NULL
),
originals AS (
  SELECT
    cltr_mng_no,
    thumbnail_kind AS media_kind,
    sequence,
    arg_max({'sha256': sha256, 'media_format': media_format, 'size_bytes': size_bytes}, ingested_at_utc) AS original
  FROM files JOIN original_kinds ON media_kind = original_kind
  GROUP BY ALL
),
-- DuckDB 는 lambda 안에서 다른 표를 읽지 못해 줄마다 열 파일을 먼저 모은다.
detail_papers AS (
  SELECT cltr_mng_no, map_from_entries(list((sha256, shown))) AS papers
  FROM (
    SELECT DISTINCT cltr_mng_no, unnest(from_json(CASE WHEN starts_with(trim(apsl_evl_clg_list_json), '{') THEN '[' || apsl_evl_clg_list_json || ']' ELSE apsl_evl_clg_list_json END, '[{"sha256": "VARCHAR"}]')).sha256 AS sha256
    FROM details
  ) JOIN shown_papers USING (sha256)
  GROUP BY cltr_mng_no
),
item_photos AS (
  SELECT
    cltr_mng_no,
    list({
      'sha256': sha256,
      'media_kind': media_kind,
      'sequence': sequence,
      'title': title,
      'media_format': media_format,
      'size_bytes': size_bytes,
      'original': original
    } ORDER BY media_kind, sequence NULLS FIRST, sha256) AS photos
  FROM files LEFT JOIN originals USING (cltr_mng_no, media_kind, sequence)
  WHERE media_kind IN ('photo', 'appraisal')
  GROUP BY cltr_mng_no
),
item_media AS (
  SELECT
    cltr_mng_no,
    list({'media_format': media_format, 'media_kind': media_kind, 'sequence': sequence, 'sha256': sha256, 'size_bytes': size_bytes} ORDER BY media_kind NULLS FIRST, sequence NULLS FIRST, sha256) AS media
  FROM files
  WHERE media_kind NOT IN ('photo', 'appraisal') AND media_kind NOT IN (SELECT original_kind FROM original_kinds)
  GROUP BY cltr_mng_no
),
item_history AS (
  SELECT cltr_mng_no, list({
    'afsb_rtrcn_rsn_cont': results.afsb_rtrcn_rsn_cont,
    'apsl_prc_ctrs_scfb_prc_rto': results.apsl_prc_ctrs_scfb_prc_rto,
    'invalid_bidder_count': results.invalid_bidder_count,
    'lowest_bid_price_krw': results.lowest_bid_price_krw,
    'lowst_bid_ctrs_scfb_prc_rto': results.lowst_bid_ctrs_scfb_prc_rto,
    'opened_at': strftime(make_timestamp(epoch_us(results.opened_at)), '%Y-%m-%dT%H:%M:%SZ'),
    'pbct_cdtn_no': results.pbct_cdtn_no,
    'pbct_nsq': results.pbct_nsq,
    'pbct_stat_cd': results.pbct_stat_cd,
    'pbct_stat_nm': results.pbct_stat_nm,
    'rtrcn_rsn_cont': results.rtrcn_rsn_cont,
    'valid_bidder_count': results.valid_bidder_count,
    'winning_bid_amount_krw': results.winning_bid_amount_krw
  } ORDER BY results.opened_at NULLS FIRST, results.pbct_cdtn_no NULLS FIRST) AS history
  FROM results
  GROUP BY cltr_mng_no
),
item_details AS (
  SELECT cltr_mng_no, {
    'apsl_evl_clg_list': coalesce(list_transform(
      from_json(CASE WHEN starts_with(trim(details.apsl_evl_clg_list_json), '{') THEN '[' || details.apsl_evl_clg_list_json || ']' ELSE details.apsl_evl_clg_list_json END,
        '[{"apslEvlOrgNm": "VARCHAR", "apslApprNm": "VARCHAR", "apslEvlYmd": "VARCHAR", "apslEvlAmt": "VARCHAR", "sha256": "VARCHAR", "media_format": "VARCHAR", "size_bytes": "VARCHAR"}]'),
      lambda entry: {
        'apsl_appr_nm': person_name(entry."apslApprNm"),
        'apsl_evl_amt': entry."apslEvlAmt",
        'apsl_evl_org_nm': entry."apslEvlOrgNm",
        'apsl_evl_ymd': entry."apslEvlYmd",
        'media_format': entry."media_format",
        'sha256': papers[entry."sha256"].sha256,
        'size_bytes': CAST(papers[entry."sha256"].size_bytes AS VARCHAR)
      }), []),
    'batc_bid_cltr_clg_list': coalesce(list_transform(
      list_filter(from_json(CASE WHEN starts_with(trim(details.batc_bid_cltr_clg_list_json), '{') THEN '[' || details.batc_bid_cltr_clg_list_json || ']' ELSE details.batc_bid_cltr_clg_list_json END,
        '[{"dspsMthodCd": "VARCHAR", "dspsMthodNm": "VARCHAR", "cltrUsgLclsCtgrId": "VARCHAR", "cltrUsgMclsCtgrId": "VARCHAR", "cltrUsgSclsCtgrId": "VARCHAR", "cltrUsgLclsCtgrNm": "VARCHAR", "cltrUsgMclsCtgrNm": "VARCHAR", "cltrUsgSclsCtgrNm": "VARCHAR", "onbidCltrNm": "VARCHAR", "usbdNft": "VARCHAR", "landSqms": "VARCHAR", "bldSqms": "VARCHAR", "apslEvlAmt": "VARCHAR", "cltrMngNo": "VARCHAR", "prptDivCd": "VARCHAR", "prptDivNm": "VARCHAR"}]'), lambda entry: list_contains(closed_numbers, entry."cltrMngNo") IS NOT TRUE),
      lambda entry: {
        'apsl_evl_amt': entry."apslEvlAmt",
        'bld_sqms': entry."bldSqms",
        'cltr_mng_no': entry."cltrMngNo",
        'cltr_usg_lcls_ctgr_id': entry."cltrUsgLclsCtgrId",
        'cltr_usg_lcls_ctgr_nm': entry."cltrUsgLclsCtgrNm",
        'cltr_usg_mcls_ctgr_id': entry."cltrUsgMclsCtgrId",
        'cltr_usg_mcls_ctgr_nm': entry."cltrUsgMclsCtgrNm",
        'cltr_usg_scls_ctgr_id': entry."cltrUsgSclsCtgrId",
        'cltr_usg_scls_ctgr_nm': entry."cltrUsgSclsCtgrNm",
        'dsps_mthod_cd': entry."dspsMthodCd",
        'dsps_mthod_nm': entry."dspsMthodNm",
        'land_sqms': entry."landSqms",
        'onbid_cltr_nm': entry."onbidCltrNm",
        'prpt_div_cd': entry."prptDivCd",
        'prpt_div_nm': entry."prptDivNm",
        'usbd_nft': entry."usbdNft"
      }), []),
    'cltr_etc_cont': details.cltr_etc_cont,
    'cltr_radr': details.cltr_radr,
    'crtn_lst_clg_list': coalesce(list_transform(
      from_json(CASE WHEN starts_with(trim(details.crtn_lst_clg_list_json), '{') THEN '[' || details.crtn_lst_clg_list_json || ']' ELSE details.crtn_lst_clg_list_json END,
        '[{"crtnYmd": "VARCHAR", "crtnItemCont": "VARCHAR", "bfmdfLstCont": "VARCHAR", "afmdfLstCont": "VARCHAR"}]'),
      lambda entry: {
        'afmdf_lst_cont': entry."afmdfLstCont",
        'bfmdf_lst_cont': entry."bfmdfLstCont",
        'crtn_item_cont': entry."crtnItemCont",
        'crtn_ymd': entry."crtnYmd"
      }), []),
    'dspl_vld_cont': details.dspl_vld_cont,
    'dtbt_rqr_mtrs_list': coalesce(list_transform(
      from_json(CASE WHEN starts_with(trim(details.dtbt_rqr_mtrs_list_json), '{') THEN '[' || details.dtbt_rqr_mtrs_list_json || ']' ELSE details.dtbt_rqr_mtrs_list_json END,
        '[{"acpmPrptBondDclFlnm": "VARCHAR", "rgtRelCdNm": "VARCHAR", "stngYmd": "VARCHAR", "bondDclrStngAmt": "VARCHAR", "dtbtRqrYn": "VARCHAR", "dtbtRqrYmd": "VARCHAR", "dtbtRqrAmt": "VARCHAR", "ersrPsblYn": "VARCHAR", "etcCont": "VARCHAR"}]'),
      lambda entry: {
        'acpm_prpt_bond_dcl_flnm': person_name(entry."acpmPrptBondDclFlnm"),
        'bond_dclr_stng_amt': entry."bondDclrStngAmt",
        'dtbt_rqr_amt': entry."dtbtRqrAmt",
        'dtbt_rqr_ymd': entry."dtbtRqrYmd",
        'dtbt_rqr_yn': entry."dtbtRqrYn",
        'ersr_psbl_yn': entry."ersrPsblYn",
        'etc_cont': entry."etcCont",
        'rgt_rel_cd_nm': entry."rgtRelCdNm",
        'stng_ymd': entry."stngYmd"
      }), []),
    'frst_pbanc_ymd': details.frst_pbanc_ymd,
    'icdl_cdtn_cont': details.icdl_cdtn_cont,
    'leas_inf_list': coalesce(list_transform(
      from_json(CASE WHEN starts_with(trim(details.leas_inf_list_json), '{') THEN '[' || details.leas_inf_list_json || ']' ELSE details.leas_inf_list_json END,
        '[{"cltrInprNm": "VARCHAR", "irstDivNm": "VARCHAR", "bidGrteeAmt": "VARCHAR", "mthrAmt": "VARCHAR", "convGrteeAmt": "VARCHAR", "cfmtnYmd": "VARCHAR", "mvinYmd": "VARCHAR"}]'),
      lambda entry: {
        'bid_grtee_amt': entry."bidGrteeAmt",
        'cfmtn_ymd': entry."cfmtnYmd",
        'cltr_inpr_nm': person_name(entry."cltrInprNm"),
        'conv_grtee_amt': entry."convGrteeAmt",
        'irst_div_nm': entry."irstDivNm",
        'mthr_amt': entry."mthrAmt",
        'mvin_ymd': entry."mvinYmd"
      }), []),
    'loc_vnty_pscd_cont': details.loc_vnty_pscd_cont,
    'ocpy_rel_list': coalesce(list_transform(
      from_json(CASE WHEN starts_with(trim(details.ocpy_rel_list_json), '{') THEN '[' || details.ocpy_rel_list_json || ']' ELSE details.ocpy_rel_list_json END,
        '[{"acpmPrptOcpyIrpsFlnm": "VARCHAR", "ocpyRelCdNm": "VARCHAR", "ctrtYmd": "VARCHAR", "mvinYmd": "VARCHAR", "cfmtnYmd": "VARCHAR", "acpmGrteeAmt": "VARCHAR", "rntAmt": "VARCHAR", "lsdPartCont": "VARCHAR"}]'),
      lambda entry: {
        'acpm_grtee_amt': entry."acpmGrteeAmt",
        'acpm_prpt_ocpy_irps_flnm': person_name(entry."acpmPrptOcpyIrpsFlnm"),
        'cfmtn_ymd': entry."cfmtnYmd",
        'ctrt_ymd': entry."ctrtYmd",
        'lsd_part_cont': entry."lsdPartCont",
        'mvin_ymd': entry."mvinYmd",
        'ocpy_rel_cd_nm': entry."ocpyRelCdNm",
        'rnt_amt': entry."rntAmt"
      }), []),
    'paps_inf': coalesce(list_transform(
      from_json(CASE WHEN starts_with(trim(details.paps_inf_json), '{') THEN '[' || details.paps_inf_json || ']' ELSE details.paps_inf_json END,
        '[{"dlgtOrgNm": "VARCHAR", "mngNo": "VARCHAR", "pbancYmd": "VARCHAR", "dtbtRqrEdtmYmd": "VARCHAR", "pbctTdps": "VARCHAR", "zadr": "VARCHAR", "alcCont": "VARCHAR", "pbctEspc": "VARCHAR", "bidPerd": "VARCHAR", "opbdYmd": "VARCHAR", "dodispDudt": "VARCHAR", "ersrExclRgtCont": "VARCHAR", "sttyEbrVldCont": "VARCHAR", "pytnMtrsCont": "VARCHAR", "prcvYmd": "VARCHAR", "etcSmryCont": "VARCHAR", "szrPrptIndctCont": "VARCHAR"}]'),
      lambda entry: {
        'alc_cont': entry."alcCont",
        'bid_perd': entry."bidPerd",
        'dlgt_org_nm': entry."dlgtOrgNm",
        'dodisp_dudt': entry."dodispDudt",
        'dtbt_rqr_edtm_ymd': entry."dtbtRqrEdtmYmd",
        'ersr_excl_rgt_cont': entry."ersrExclRgtCont",
        'etc_smry_cont': entry."etcSmryCont",
        'mng_no': entry."mngNo",
        'opbd_ymd': entry."opbdYmd",
        'pbanc_ymd': entry."pbancYmd",
        'pbct_espc': entry."pbctEspc",
        'pbct_tdps': entry."pbctTdps",
        'prcv_ymd': entry."prcvYmd",
        'pytn_mtrs_cont': entry."pytnMtrsCont",
        'stty_ebr_vld_cont': entry."sttyEbrVldCont",
        'szr_prpt_indct_cont': entry."szrPrptIndctCont",
        'zadr': entry."zadr"
      }), []),
    'purr_qlfc_cont': details.purr_qlfc_cont,
    'pytn_mtrs_cont': details.pytn_mtrs_cont,
    'rgst_prmr_inf_list': coalesce(list_transform(
      from_json(CASE WHEN starts_with(trim(details.rgst_prmr_inf_list_json), '{') THEN '[' || details.rgst_prmr_inf_list_json || ']' ELSE details.rgst_prmr_inf_list_json END,
        '[{"cltrInprNm": "VARCHAR", "inprStngAmt": "VARCHAR", "irstDivNm": "VARCHAR", "rgstYmd": "VARCHAR"}]'),
      lambda entry: {
        'cltr_inpr_nm': person_name(entry."cltrInprNm"),
        'inpr_stng_amt': entry."inprStngAmt",
        'irst_div_nm': entry."irstDivNm",
        'rgst_ymd': entry."rgstYmd"
      }), []),
    'sqms_list': coalesce(list_transform(
      from_json(CASE WHEN starts_with(trim(details.sqms_list_json), '{') THEN '[' || details.sqms_list_json || ']' ELSE details.sqms_list_json END,
        '[{"clandCont": "VARCHAR", "sqmsCont": "VARCHAR", "pursAlcCont": "VARCHAR", "dtlCltrNm": "VARCHAR"}]'),
      lambda entry: {
        'cland_cont': entry."clandCont",
        'dtl_cltr_nm': entry."dtlCltrNm",
        'purs_alc_cont': entry."pursAlcCont",
        'sqms_cont': entry."sqmsCont"
      }), []),
    'utlz_pscd_cont': details.utlz_pscd_cont,
    'zadr_nm': details.zadr_nm
  } AS detail
  FROM details LEFT JOIN detail_papers USING (cltr_mng_no)
  CROSS JOIN (SELECT list(cltr_mng_no) AS closed_numbers FROM closed_items)
),
item_bid_infos AS (
  SELECT cltr_mng_no, {
    'bid_prc_asmc_calcw_cont': bid_infos.bid_prc_asmc_calcw_cont,
    'bid_psbl_cltr_qnty': bid_infos.bid_psbl_cltr_qnty,
    'bid_ptct_aply_dcmt_cont': bid_infos.bid_ptct_aply_dcmt_cont,
    'bid_ptct_aply_term_nm': bid_infos.bid_ptct_aply_term_nm,
    'bid_ptct_aply_yn': bid_infos.bid_ptct_aply_yn,
    'bid_ptct_dcmt_sbmsn_mthod_nm': bid_infos.bid_ptct_dcmt_sbmsn_mthod_nm,
    'bid_rltn_dcmt_cont': bid_infos.bid_rltn_dcmt_cont,
    'bid_rltn_dcmt_sbmsn_mthod_nm': bid_infos.bid_rltn_dcmt_sbmsn_mthod_nm,
    'bid_rltn_dcmt_sbmsn_term_nm': bid_infos.bid_rltn_dcmt_sbmsn_term_nm,
    'bid_vld_crtr_cont': bid_infos.bid_vld_crtr_cont,
    'collb_dcmt_sbmsn_mthod_nm': bid_infos.collb_dcmt_sbmsn_mthod_nm,
    'collb_dcmt_sbmsn_term_nm': bid_infos.collb_dcmt_sbmsn_term_nm,
    'collb_mthod_dcmt_cont': bid_infos.collb_mthod_dcmt_cont,
    'crtr_amt': bid_infos.crtr_amt,
    'crtr_amt_bid_nm': bid_infos.crtr_amt_bid_nm,
    'crtr_rate': bid_infos.crtr_rate,
    'cseq_bid_inf_clg_list': coalesce(list_transform(
      from_json(CASE WHEN starts_with(trim(bid_infos.cseq_bid_inf_clg_list_json), '{') THEN '[' || bid_infos.cseq_bid_inf_clg_list_json || ']' ELSE bid_infos.cseq_bid_inf_clg_list_json END,
        '[{"bidMngNo": "VARCHAR", "pbctNsq": "VARCHAR", "pbctsn": "VARCHAR", "bidDivCd": "VARCHAR", "bidDivNm": "VARCHAR", "cltrBidBgngDt": "VARCHAR", "cltrBidEndDt": "VARCHAR", "cltrOpbdDt": "VARCHAR", "pbctOpbdPlcCont": "VARCHAR", "lowstBidPrcIndctCont": "VARCHAR", "cltrDodispDt": "VARCHAR"}]'),
      lambda entry: {
        'bid_div_cd': entry."bidDivCd",
        'bid_div_nm': entry."bidDivNm",
        'bid_mng_no': entry."bidMngNo",
        'cltr_bid_bgng_dt': entry."cltrBidBgngDt",
        'cltr_bid_end_dt': entry."cltrBidEndDt",
        'cltr_dodisp_dt': entry."cltrDodispDt",
        'cltr_opbd_dt': entry."cltrOpbdDt",
        'lowst_bid_prc_indct_cont': entry."lowstBidPrcIndctCont",
        'pbct_nsq': entry."pbctNsq",
        'pbct_opbd_plc_cont': entry."pbctOpbdPlcCont",
        'pbctsn': entry."pbctsn"
      }), []),
    'etc_lmt_cdtn_cont': bid_infos.etc_lmt_cdtn_cont,
    'evl_perd_cont': bid_infos.evl_perd_cont,
    'evl_ptdb_clg_cont': bid_infos.evl_ptdb_clg_cont,
    'min_esure_amt': bid_infos.min_esure_amt,
    'min_esure_rate': bid_infos.min_esure_rate,
    'nrnk_aply_psbl_yn': bid_infos.nrnk_aply_psbl_yn,
    'onbid_pbanc_nm': bid_infos.onbid_pbanc_nm,
    'opsn_cltr_bid_psbl_yn': bid_infos.opsn_cltr_bid_psbl_yn,
    'pbanc_mng_no': bid_infos.pbanc_mng_no,
    'pbct_tdps_cont': bid_infos.pbct_tdps_cont,
    'pcmt_pay_mtd_cont': bid_infos.pcmt_pay_mtd_cont,
    'pcmt_pay_term_cont': bid_infos.pcmt_pay_term_cont,
    'prcn_bid_clg_list': coalesce(list_transform(
      from_json(CASE WHEN starts_with(trim(bid_infos.prcn_bid_clg_list_json), '{') THEN '[' || bid_infos.prcn_bid_clg_list_json || ']' ELSE bid_infos.prcn_bid_clg_list_json END,
        '[{"pbctNsq": "VARCHAR", "pbctsn": "VARCHAR", "cltrOpbdDt": "VARCHAR", "pbctStatNm": "VARCHAR", "lowstBidPrcIndctCont": "VARCHAR", "scfbAmt": "VARCHAR", "apslPrcCtrsLowstBidRto": "VARCHAR", "frstCtrsLowstBidPrcRto": "VARCHAR"}]'),
      lambda entry: {
        'apsl_prc_ctrs_lowst_bid_rto': entry."apslPrcCtrsLowstBidRto",
        'cltr_opbd_dt': entry."cltrOpbdDt",
        'frst_ctrs_lowst_bid_prc_rto': entry."frstCtrsLowstBidPrcRto",
        'lowst_bid_prc_indct_cont': entry."lowstBidPrcIndctCont",
        'pbct_nsq': entry."pbctNsq",
        'pbct_stat_nm': entry."pbctStatNm",
        'pbctsn': entry."pbctsn",
        'scfb_amt': entry."scfbAmt"
      }), []),
    'prcn_nsq_bid_rslt_nm': bid_infos.prcn_nsq_bid_rslt_nm,
    'prcn_nsq_lowst_bid_prc': bid_infos.prcn_nsq_lowst_bid_prc,
    'prpsl_evl_item_clg_list': coalesce(list_transform(
      from_json(CASE WHEN starts_with(trim(bid_infos.prpsl_evl_item_clg_list_json), '{') THEN '[' || bid_infos.prpsl_evl_item_clg_list_json || ']' ELSE bid_infos.prpsl_evl_item_clg_list_json END,
        '[{"evlItemCont": "VARCHAR", "evlItemPtdbScr": "VARCHAR", "evlItemDescCont": "VARCHAR", "evlItemRmkCont": "VARCHAR"}]'),
      lambda entry: {
        'evl_item_cont': entry."evlItemCont",
        'evl_item_desc_cont': entry."evlItemDescCont",
        'evl_item_ptdb_scr': entry."evlItemPtdbScr",
        'evl_item_rmk_cont': entry."evlItemRmkCont"
      }), []),
    'ptct_cmsn': bid_infos.ptct_cmsn,
    'pytn_mtrs_cont': bid_infos.pytn_mtrs_cont,
    'qlfc_lmt_cdtn_cont': bid_infos.qlfc_lmt_cdtn_cont,
    'rgn_lmt_cdtn_cont': bid_infos.rgn_lmt_cdtn_cont,
    'rsnb_hghprc_cfct': bid_infos.rsnb_hghprc_cfct,
    'rsv_prc_chc_num': bid_infos.rsv_prc_chc_num,
    'rsv_prc_etmt_num': bid_infos.rsv_prc_etmt_num,
    'rsv_prc_rng_cont': bid_infos.rsv_prc_rng_cont,
    'smns_ip_dpcn_bid_blckt_yn': bid_infos.smns_ip_dpcn_bid_blckt_yn,
    'subt_bid_dcmt_cont': bid_infos.subt_bid_dcmt_cont,
    'subt_bid_dcmt_sbmsn_mthod_nm': bid_infos.subt_bid_dcmt_sbmsn_mthod_nm,
    'subt_bid_dcmt_sbmsn_term_nm': bid_infos.subt_bid_dcmt_sbmsn_term_nm,
    'tdps_sbtn_dcmt_cont': bid_infos.tdps_sbtn_dcmt_cont,
    'tdps_sbtn_dcmt_sbmsn_mthod_nm': bid_infos.tdps_sbtn_dcmt_sbmsn_mthod_nm,
    'tdps_sbtn_dcmt_sbmsn_term_nm': bid_infos.tdps_sbtn_dcmt_sbmsn_term_nm,
    'tdps_sbtn_dcmt_yn': bid_infos.tdps_sbtn_dcmt_yn,
    'tplm_crrt': bid_infos.tplm_crrt
  } AS bid_info
  FROM bid_infos
),
item_blocks AS (
  SELECT cltr_mng_no, to_json({
    'cltr_mng_no': cltr_mng_no,
    'detail': detail,
    'bid_info': bid_info,
    'history': coalesce(history, []),
    'media': coalesce(media, []),
    'photos': coalesce(photos, [])
  })::VARCHAR AS item_json
  FROM (SELECT DISTINCT cltr_mng_no FROM rounds)
  LEFT JOIN item_details USING (cltr_mng_no)
  LEFT JOIN item_bid_infos USING (cltr_mng_no)
  LEFT JOIN item_history USING (cltr_mng_no)
  LEFT JOIN item_media USING (cltr_mng_no)
  LEFT JOIN item_photos USING (cltr_mng_no)
),
-- 공고를 고칠 때마다 상세가 한 줄씩 는다. 목록이 가리키는 판을, 없으면 가장 늦게 받은 판을 쓴다.
announcement_detail AS (
  SELECT announcement_details.* REPLACE (html_plain(announcement_details.anncm_al_cont) AS anncm_al_cont)
  FROM announcement_details LEFT JOIN announcements AS listed USING (onbid_pbanc_no, pbct_no)
  QUALIFY row_number() OVER (
    PARTITION BY announcement_details.onbid_pbanc_no, announcement_details.pbct_no
    ORDER BY
      (announcement_details.pbanc_mng_no IS NOT DISTINCT FROM listed.pbanc_mng_no) DESC,
      announcement_details.source_snapshot_id DESC NULLS LAST,
      announcement_details.pbanc_mng_no DESC NULLS LAST
  ) = 1
),
announcement_papers AS (
  SELECT onbid_pbanc_no, pbct_no, map_from_entries(list((sha256, shown))) AS papers
  FROM (
    SELECT DISTINCT onbid_pbanc_no, pbct_no, unnest(from_json(CASE WHEN starts_with(trim(atch_file_list_json), '{') THEN '[' || atch_file_list_json || ']' ELSE atch_file_list_json END, '[{"sha256": "VARCHAR"}]')).sha256 AS sha256
    FROM announcement_detail
  ) JOIN shown_papers USING (sha256)
  GROUP BY onbid_pbanc_no, pbct_no
),
announcement_blocks AS (
  SELECT named_announcements.onbid_pbanc_no, named_announcements.pbct_no, to_json({
    'anncm_al_cont': CASE WHEN length(announcement_detail.anncm_al_cont) > 20000 THEN NULL ELSE announcement_detail.anncm_al_cont END,
    'anncm_al_cont_omitted': coalesce(length(announcement_detail.anncm_al_cont) > 20000, false),
    'atch_file_list': coalesce(list_transform(
      from_json(CASE WHEN starts_with(trim(announcement_detail.atch_file_list_json), '{') THEN '[' || announcement_detail.atch_file_list_json || ']' ELSE announcement_detail.atch_file_list_json END,
        '[{"btbdAtchFileNm": "VARCHAR", "sha256": "VARCHAR", "media_format": "VARCHAR", "size_bytes": "VARCHAR"}]'),
      lambda entry: {
        'media_format': entry."media_format",
        'paper_kind': onbid_paper_kind(entry."btbdAtchFileNm"),
        'sha256': papers[entry."sha256"].sha256,
        'size_bytes': CAST(papers[entry."sha256"].size_bytes AS VARCHAR)
      }), []),
    'bid_amt_rls_yn': announcement_detail.bid_amt_rls_yn,
    'bid_div_cd': coalesce(announcements.bid_div_cd, announcement_detail.bid_div_cd),
    'bid_div_nm': coalesce(announcements.bid_div_nm, announcement_detail.bid_div_nm),
    'bid_mthod_cd': announcement_detail.bid_mthod_cd,
    'bid_mthod_nm': announcement_detail.bid_mthod_nm,
    'cltr_bid_bgng_dt': strftime(make_timestamp(epoch_us(announcements.cltr_bid_bgng_dt)), '%Y-%m-%dT%H:%M:%SZ'),
    'cltr_bid_end_dt': strftime(make_timestamp(epoch_us(announcements.cltr_bid_end_dt)), '%Y-%m-%dT%H:%M:%SZ'),
    'cltr_opbd_dt': coalesce(strftime(make_timestamp(epoch_us(announcements.cltr_opbd_dt)), '%Y-%m-%dT%H:%M:%SZ'), strftime(make_timestamp(epoch_us(openings.cltr_opbd_dt)), '%Y-%m-%dT%H:%M:%SZ')),
    'cptn_mthod_cd': announcement_detail.cptn_mthod_cd,
    'cptn_mthod_nm': announcement_detail.cptn_mthod_nm,
    'dsps_mthod_cd': coalesce(announcements.dsps_mthod_cd, openings.dsps_mthod_cd, announcement_detail.dsps_mthod_cd),
    'dsps_mthod_nm': coalesce(announcements.dsps_mthod_nm, openings.dsps_mthod_nm, announcement_detail.dsps_mthod_nm),
    'exct_stat_cd': openings.exct_stat_cd,
    'exct_stat_nm': openings.exct_stat_nm,
    'onbid_pbanc_nm': coalesce(announcements.onbid_pbanc_nm, openings.onbid_pbanc_nm, announcement_detail.onbid_pbanc_nm),
    'onbid_pbanc_no': named_announcements.onbid_pbanc_no,
    'org_nm': coalesce(announcements.org_nm, openings.org_nm),
    'pbanc_kind_cd': coalesce(announcements.pbanc_kind_cd, openings.pbanc_kind_cd, announcement_detail.pbanc_kind_cd),
    'pbanc_kind_nm': coalesce(announcements.pbanc_kind_nm, openings.pbanc_kind_nm, announcement_detail.pbanc_kind_nm),
    'pbanc_mng_no': coalesce(announcements.pbanc_mng_no, openings.pbanc_mng_no, announcement_detail.pbanc_mng_no),
    'pbanc_nsq_nm': announcement_detail.pbanc_nsq_nm,
    'pbanc_org_nm': announcement_detail.pbanc_org_nm,
    'pbanc_ptct_qlfc_cont': announcement_detail.pbanc_ptct_qlfc_cont,
    'pbanc_rtrcn_rsn_cont': announcement_detail.pbanc_rtrcn_rsn_cont,
    'pbanc_ymd': coalesce(announcements.pbanc_ymd, openings.pbanc_ymd, announcement_detail.pbanc_ymd),
    'pbct_no': named_announcements.pbct_no,
    'pbct_nsq': coalesce(announcements.pbct_nsq, openings.pbct_nsq),
    'pbctsn': coalesce(announcements.pbctsn, openings.pbctsn),
    'prpt_div_cd': coalesce(announcements.prpt_div_cd, openings.prpt_div_cd, announcement_detail.prpt_div_cd),
    'prpt_div_nm': coalesce(announcements.prpt_div_nm, openings.prpt_div_nm, announcement_detail.prpt_div_nm),
    'ptct_cmsn': announcement_detail.ptct_cmsn,
    'rltn_pbanc_mng_no': announcement_detail.rltn_pbanc_mng_no,
    'rltn_pbanc_nm': announcement_detail.rltn_pbanc_nm,
    'rspb_sbr_nm': coalesce(announcements.rspb_sbr_nm, openings.rspb_sbr_nm),
    'totalamt_unpc_div_cd': announcement_detail.totalamt_unpc_div_cd,
    'totalamt_unpc_div_nm': announcement_detail.totalamt_unpc_div_nm
  })::VARCHAR AS announcement_json
  FROM (
    SELECT DISTINCT onbid_pbanc_no, pbct_no FROM rounds
    WHERE onbid_pbanc_no IS NOT NULL AND pbct_no IS NOT NULL
  ) AS named_announcements
  LEFT JOIN announcements USING (onbid_pbanc_no, pbct_no)
  LEFT JOIN openings USING (onbid_pbanc_no, pbct_no)
  LEFT JOIN announcement_detail USING (onbid_pbanc_no, pbct_no)
  LEFT JOIN announcement_papers USING (onbid_pbanc_no, pbct_no)
)
SELECT
  rounds.pnu,
  epoch_us(rounds.bid_ends_at) AS ends_us,
  rounds.cltr_mng_no,
  rounds.pbct_cdtn_no,
  rounds.onbid_pbanc_no,
  rounds.pbct_no,
  to_json({
    'appraisal_amount_krw': rounds.appraisal_amount_krw,
    'apsl_prc_ctrs_lowst_bid_rto': rounds.apsl_prc_ctrs_lowst_bid_rto,
    'batc_bid_yn': rounds.batc_bid_yn,
    'bid_begins_at': strftime(make_timestamp(epoch_us(rounds.bid_begins_at)), '%Y-%m-%dT%H:%M:%SZ'),
    'bid_div_cd': rounds.bid_div_cd,
    'bid_div_nm': rounds.bid_div_nm,
    'bid_ends_at': strftime(make_timestamp(epoch_us(rounds.bid_ends_at)), '%Y-%m-%dT%H:%M:%SZ'),
    'bid_mthod_cd': rounds.bid_mthod_cd,
    'bid_mthod_nm': rounds.bid_mthod_nm,
    'bid_prgn_nft': rounds.bid_prgn_nft,
    'building_area_m2': rounds.building_area_m2,
    'cltr_mng_no': rounds.cltr_mng_no,
    'collb_bid_psbl_yn': rounds.collb_bid_psbl_yn,
    'cptn_mthod_cd': rounds.cptn_mthod_cd,
    'cptn_mthod_nm': rounds.cptn_mthod_nm,
    'crtn_yn': rounds.crtn_yn,
    'dsps_mthod_cd': rounds.dsps_mthod_cd,
    'dsps_mthod_nm': rounds.dsps_mthod_nm,
    'dtbt_rqr_edtm_cont': rounds.dtbt_rqr_edtm_cont,
    'eltr_grpr_use_yn': rounds.eltr_grpr_use_yn,
    'evc_rsby_trgt_cont': rounds.evc_rsby_trgt_cont,
    'fee_rate': rounds.fee_rate,
    'first_bid_price_krw': rounds.first_bid_price_krw,
    'frst_ctrs_lowst_bid_prc_rto': rounds.frst_ctrs_lowst_bid_prc_rto,
    'item_name': rounds.item_name,
    'land_area_m2': rounds.land_area_m2,
    'location_emd_name': rounds.location_emd_name,
    'location_sido_name': rounds.location_sido_name,
    'location_sigungu_name': rounds.location_sigungu_name,
    'lowest_bid_price_krw': rounds.lowest_bid_price_krw,
    'lowest_bid_price_raw': rounds.lowest_bid_price_raw,
    'onbid_cltr_no': rounds.onbid_cltr_no,
    'onbid_pbanc_no': rounds.onbid_pbanc_no,
    'org_name': rounds.org_name,
    'pbct_cdtn_no': rounds.pbct_cdtn_no,
    'pbct_no': rounds.pbct_no,
    'pbct_nsq': rounds.pbct_nsq,
    'pbct_stat_cd': rounds.pbct_stat_cd,
    'pbct_stat_nm': rounds.pbct_stat_nm,
    'provider_modified_at': strftime(make_timestamp(epoch_us(rounds.provider_modified_at)), '%Y-%m-%dT%H:%M:%SZ'),
    'prpt_div_cd': rounds.prpt_div_cd,
    'prpt_div_nm': rounds.prpt_div_nm,
    'pvct_trgt_yn': rounds.pvct_trgt_yn,
    'rent_mthod_nm': rounds.rent_mthod_nm,
    'rent_perd_cont': rounds.rent_perd_cont,
    'rqst_org_nm': rounds.rqst_org_nm,
    'share_item_yn': rounds.share_item_yn,
    'subt_bid_psbl_yn': rounds.subt_bid_psbl_yn,
    'totalamt_unpc_div_cd': rounds.totalamt_unpc_div_cd,
    'totalamt_unpc_div_nm': rounds.totalamt_unpc_div_nm,
    'twtm_gthr_bid_psbl_yn': rounds.twtm_gthr_bid_psbl_yn,
    'usbd_nft': rounds.usbd_nft,
    'usg_lcls_ctgr_id': rounds.usg_lcls_ctgr_id,
    'usg_lcls_ctgr_name': rounds.cltr_usg_lcls_ctgr_nm,
    'usg_mcls_ctgr_id': rounds.usg_mcls_ctgr_id,
    'usg_mcls_ctgr_name': rounds.cltr_usg_mcls_ctgr_nm,
    'usg_scls_ctgr_id': rounds.usg_scls_ctgr_id,
    'usg_scls_ctgr_name': rounds.cltr_usg_scls_ctgr_nm
  })::VARCHAR AS entry_json,
  item_json,
  announcement_json
FROM rounds
LEFT JOIN item_blocks USING (cltr_mng_no)
LEFT JOIN announcement_blocks USING (onbid_pbanc_no, pbct_no)
