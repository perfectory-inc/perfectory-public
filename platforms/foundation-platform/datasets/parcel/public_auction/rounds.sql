-- 회차마다 한 줄: 놓인 땅의 번호와, 값에 실릴 조각 셋(회차, 그 물건, 그 공고).
-- 입찰 마감이 없는 회차는 열렸는지 알 수 없어 뺀다. 지금 싣지 않는 물건은 여기서 빠진다.
WITH closed_items AS (SELECT cltr_mng_no FROM closings WHERE kind = 'case' AND cltr_mng_no IS NOT NULL),
closed_files AS (SELECT file_hash FROM closings WHERE file_hash IS NOT NULL),
listed AS (
  SELECT * REPLACE (auction_lot(pnu, ltno_pnu_raw) AS pnu)
  FROM items ANTI JOIN closed_items USING (cltr_mng_no)
  WHERE bid_ends_at IS NOT NULL
),
-- 서류는 검사 표가 보여 주는 파일로 적은 것만 부른다(감정평가서는 내도 되는 쪽만 모은 파일). 사진 목록에 온 PDF 도 서류다.
-- 앞문이 내지 않는 파일과 지금 싣지 않는 파일은 서류든 사진이든 부르지 않는다.
shown_papers AS (
  SELECT sha256, shown_sha256, CAST(shown_size_bytes AS BIGINT) AS shown_size_bytes FROM paper_checks
  WHERE shown_sha256 IS NOT NULL AND NOT not_served(shown_sha256) AND shown_sha256 NOT IN (FROM closed_files)
),
paper_kinds AS (
  SELECT document ->> ('$.media.fields.list.' || field) AS paper_kind
  FROM (SELECT document, unnest(from_json(document -> '$.media.fields.papers', '["VARCHAR"]')) AS field FROM onbid)
),
files AS (
  SELECT photos.* REPLACE (coalesce(shown_sha256, photos.sha256) AS sha256, coalesce(shown_size_bytes, size_bytes) AS size_bytes)
  FROM photos LEFT JOIN shown_papers ON shown_papers.sha256 = photos.sha256
  WHERE (media_format <> 'pdf' AND media_kind NOT IN (FROM paper_kinds) AND NOT not_served(photos.sha256) AND photos.sha256 NOT IN (FROM closed_files))
    OR shown_sha256 IS NOT NULL
),
-- 목록 사진은 축소본이고 원본은 따로 받아 둔 같은 순번의 파일이다. 어느 종류가 어느 축소본의 원본인지는 원천 계약이 정한다.
original_kinds AS (
  SELECT
    document ->> ('$.media.fields.originals.' || field || '.media_kind') AS original_kind,
    document ->> ('$.media.fields.list.' || field) AS thumbnail_kind
  FROM (SELECT document, unnest(json_keys(document, '$.media.fields.originals')) AS field FROM onbid)
),
originals AS (
  SELECT cltr_mng_no, thumbnail_kind AS media_kind, sequence,
    first({'sha256': sha256, 'media_format': media_format} ORDER BY ingested_at_utc DESC, sha256) AS original
  FROM files JOIN original_kinds ON media_kind = original_kind
  GROUP BY ALL
),
item_photos AS (
  SELECT cltr_mng_no, list({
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
  SELECT cltr_mng_no, list({
    'sha256': sha256,
    'media_kind': media_kind,
    'sequence': sequence,
    'media_format': media_format
  } ORDER BY media_kind, sequence NULLS FIRST, sha256) AS media
  FROM files
  WHERE media_kind NOT IN ('photo', 'appraisal') AND media_kind NOT IN (SELECT original_kind FROM original_kinds)
  GROUP BY cltr_mng_no
),
item_history AS (
  SELECT cltr_mng_no, list({
    'pbct_nsq': pbct_nsq,
    'pbct_stat_nm': pbct_stat_nm,
    'opened_at': strftime(make_timestamp(epoch_us(opened_at)), '%Y-%m-%dT%H:%M:%SZ'),
    'lowest_bid_price_krw': nullif(lowest_bid_price_krw, 0),
    'winning_bid_amount_krw': nullif(winning_bid_amount_krw, 0),
    'valid_bidder_count': valid_bidder_count,
    'invalid_bidder_count': invalid_bidder_count,
    'apsl_prc_ctrs_scfb_prc_rto': nullif(apsl_prc_ctrs_scfb_prc_rto, 0),
    'lowst_bid_ctrs_scfb_prc_rto': nullif(lowst_bid_ctrs_scfb_prc_rto, 0),
    'rtrcn_rsn_cont': rtrcn_rsn_cont,
    'afsb_rtrcn_rsn_cont': afsb_rtrcn_rsn_cont
  } ORDER BY opened_at NULLS FIRST, pbct_cdtn_no) AS history
  FROM results
  GROUP BY cltr_mng_no
),
item_appraisals AS (
  SELECT cltr_mng_no, list({
    'apsl_evl_org_nm': entry.apslEvlOrgNm,
    'apsl_appr_nm': person_name(entry.apslApprNm),
    'apsl_evl_ymd': entry.apslEvlYmd,
    'apsl_evl_amt': entry.apslEvlAmt,
    'sha256': shown_sha256,
    'media_format': entry.media_format
  } ORDER BY nth) AS appraisals
  FROM (
    SELECT cltr_mng_no, unnest(entries) AS entry, generate_subscripts(entries, 1) AS nth
    FROM (
      SELECT cltr_mng_no, onbid_list(apsl_evl_clg_list_json,
        '[{"apslEvlOrgNm": "VARCHAR", "apslApprNm": "VARCHAR", "apslEvlYmd": "VARCHAR", "apslEvlAmt": "VARCHAR", "sha256": "VARCHAR", "media_format": "VARCHAR"}]') AS entries
      FROM details
    )
  )
  LEFT JOIN shown_papers ON shown_papers.sha256 = entry.sha256
  GROUP BY cltr_mng_no
),
item_details AS (
  SELECT cltr_mng_no, {
    'zadr_nm': zadr_nm,
    'cltr_radr': cltr_radr,
    'loc_vnty_pscd_cont': loc_vnty_pscd_cont,
    'utlz_pscd_cont': utlz_pscd_cont,
    'icdl_cdtn_cont': icdl_cdtn_cont,
    'pytn_mtrs_cont': pytn_mtrs_cont,
    'dspl_vld_cont': dspl_vld_cont,
    'purr_qlfc_cont': purr_qlfc_cont,
    'cltr_etc_cont': cltr_etc_cont,
    'frst_pbanc_ymd': frst_pbanc_ymd,
    'sqms_list': list_transform(onbid_list(sqms_list_json,
        '[{"clandCont": "VARCHAR", "sqmsCont": "VARCHAR", "pursAlcCont": "VARCHAR", "dtlCltrNm": "VARCHAR"}]'),
      lambda entry: {
        'cland_cont': entry.clandCont,
        'sqms_cont': entry.sqmsCont,
        'purs_alc_cont': entry.pursAlcCont,
        'dtl_cltr_nm': entry.dtlCltrNm
      }),
    'apsl_evl_clg_list': coalesce(appraisals, []),
    'leas_inf_list': list_transform(onbid_list(leas_inf_list_json,
        '[{"cltrInprNm": "VARCHAR", "irstDivNm": "VARCHAR", "bidGrteeAmt": "VARCHAR", "mthrAmt": "VARCHAR", "convGrteeAmt": "VARCHAR", "cfmtnYmd": "VARCHAR", "mvinYmd": "VARCHAR"}]'),
      lambda entry: {
        'cltr_inpr_nm': person_name(entry.cltrInprNm),
        'irst_div_nm': entry.irstDivNm,
        'bid_grtee_amt': entry.bidGrteeAmt,
        'mthr_amt': entry.mthrAmt,
        'conv_grtee_amt': entry.convGrteeAmt,
        'cfmtn_ymd': entry.cfmtnYmd,
        'mvin_ymd': entry.mvinYmd
      }),
    'rgst_prmr_inf_list': list_transform(onbid_list(rgst_prmr_inf_list_json,
        '[{"cltrInprNm": "VARCHAR", "irstDivNm": "VARCHAR", "rgstYmd": "VARCHAR", "inprStngAmt": "VARCHAR"}]'),
      lambda entry: {
        'cltr_inpr_nm': person_name(entry.cltrInprNm),
        'irst_div_nm': entry.irstDivNm,
        'rgst_ymd': entry.rgstYmd,
        'inpr_stng_amt': entry.inprStngAmt
      }),
    'dtbt_rqr_mtrs_list': list_transform(onbid_list(dtbt_rqr_mtrs_list_json,
        '[{"acpmPrptBondDclFlnm": "VARCHAR", "rgtRelCdNm": "VARCHAR", "stngYmd": "VARCHAR", "bondDclrStngAmt": "VARCHAR", "dtbtRqrYn": "VARCHAR", "dtbtRqrYmd": "VARCHAR", "dtbtRqrAmt": "VARCHAR", "ersrPsblYn": "VARCHAR", "etcCont": "VARCHAR"}]'),
      lambda entry: {
        'acpm_prpt_bond_dcl_flnm': person_name(entry.acpmPrptBondDclFlnm),
        'rgt_rel_cd_nm': entry.rgtRelCdNm,
        'stng_ymd': entry.stngYmd,
        'bond_dclr_stng_amt': entry.bondDclrStngAmt,
        'dtbt_rqr_yn': entry.dtbtRqrYn,
        'dtbt_rqr_ymd': entry.dtbtRqrYmd,
        'dtbt_rqr_amt': entry.dtbtRqrAmt,
        'ersr_psbl_yn': entry.ersrPsblYn,
        'etc_cont': entry.etcCont
      }),
    'ocpy_rel_list': list_transform(onbid_list(ocpy_rel_list_json,
        '[{"acpmPrptOcpyIrpsFlnm": "VARCHAR", "ocpyRelCdNm": "VARCHAR", "ctrtYmd": "VARCHAR", "mvinYmd": "VARCHAR", "cfmtnYmd": "VARCHAR", "acpmGrteeAmt": "VARCHAR", "rntAmt": "VARCHAR", "lsdPartCont": "VARCHAR"}]'),
      lambda entry: {
        'acpm_prpt_ocpy_irps_flnm': person_name(entry.acpmPrptOcpyIrpsFlnm),
        'ocpy_rel_cd_nm': entry.ocpyRelCdNm,
        'ctrt_ymd': entry.ctrtYmd,
        'mvin_ymd': entry.mvinYmd,
        'cfmtn_ymd': entry.cfmtnYmd,
        'acpm_grtee_amt': entry.acpmGrteeAmt,
        'rnt_amt': entry.rntAmt,
        'lsd_part_cont': entry.lsdPartCont
      }),
    'paps_inf': list_transform(onbid_list(paps_inf_json,
        '[{"dlgtOrgNm": "VARCHAR", "mngNo": "VARCHAR", "pbancYmd": "VARCHAR", "dtbtRqrEdtmYmd": "VARCHAR", "pbctTdps": "VARCHAR", "zadr": "VARCHAR", "alcCont": "VARCHAR", "pbctEspc": "VARCHAR", "bidPerd": "VARCHAR", "opbdYmd": "VARCHAR", "dodispDudt": "VARCHAR", "ersrExclRgtCont": "VARCHAR", "sttyEbrVldCont": "VARCHAR", "pytnMtrsCont": "VARCHAR", "prcvYmd": "VARCHAR", "etcSmryCont": "VARCHAR", "szrPrptIndctCont": "VARCHAR"}]'),
      lambda entry: {
        'dlgt_org_nm': entry.dlgtOrgNm,
        'mng_no': entry.mngNo,
        'pbanc_ymd': entry.pbancYmd,
        'dtbt_rqr_edtm_ymd': entry.dtbtRqrEdtmYmd,
        'pbct_tdps': entry.pbctTdps,
        'zadr': entry.zadr,
        'alc_cont': entry.alcCont,
        'pbct_espc': entry.pbctEspc,
        'bid_perd': entry.bidPerd,
        'opbd_ymd': entry.opbdYmd,
        'dodisp_dudt': entry.dodispDudt,
        'ersr_excl_rgt_cont': entry.ersrExclRgtCont,
        'stty_ebr_vld_cont': entry.sttyEbrVldCont,
        'pytn_mtrs_cont': entry.pytnMtrsCont,
        'prcv_ymd': entry.prcvYmd,
        'etc_smry_cont': entry.etcSmryCont,
        'szr_prpt_indct_cont': entry.szrPrptIndctCont
      }),
    'batc_bid_cltr_clg_list': list_transform(list_filter(onbid_list(batc_bid_cltr_clg_list_json,
        '[{"cltrMngNo": "VARCHAR", "onbidCltrNm": "VARCHAR", "prptDivNm": "VARCHAR", "dspsMthodNm": "VARCHAR", "cltrUsgSclsCtgrNm": "VARCHAR", "usbdNft": "VARCHAR", "apslEvlAmt": "VARCHAR", "landSqms": "VARCHAR", "bldSqms": "VARCHAR"}]'),
      lambda entry: list_contains(closed_numbers, entry.cltrMngNo) IS NOT TRUE),
      lambda entry: {
        'cltr_mng_no': entry.cltrMngNo,
        'onbid_cltr_nm': entry.onbidCltrNm,
        'prpt_div_nm': entry.prptDivNm,
        'dsps_mthod_nm': entry.dspsMthodNm,
        'cltr_usg_scls_ctgr_nm': entry.cltrUsgSclsCtgrNm,
        'usbd_nft': entry.usbdNft,
        'apsl_evl_amt': entry.apslEvlAmt,
        'land_sqms': entry.landSqms,
        'bld_sqms': entry.bldSqms
      }),
    'crtn_lst_clg_list': list_transform(onbid_list(crtn_lst_clg_list_json,
        '[{"crtnYmd": "VARCHAR", "crtnItemCont": "VARCHAR", "bfmdfLstCont": "VARCHAR", "afmdfLstCont": "VARCHAR"}]'),
      lambda entry: {
        'crtn_ymd': entry.crtnYmd,
        'crtn_item_cont': entry.crtnItemCont,
        'bfmdf_lst_cont': entry.bfmdfLstCont,
        'afmdf_lst_cont': entry.afmdfLstCont
      })
  } AS detail
  FROM details LEFT JOIN item_appraisals USING (cltr_mng_no)
  CROSS JOIN (SELECT list(cltr_mng_no) AS closed_numbers FROM closed_items)
),
item_bid_infos AS (
  SELECT cltr_mng_no, {
    'pbct_tdps_cont': pbct_tdps_cont,
    'pcmt_pay_mtd_cont': pcmt_pay_mtd_cont,
    'pcmt_pay_term_cont': pcmt_pay_term_cont,
    'bid_vld_crtr_cont': bid_vld_crtr_cont,
    'qlfc_lmt_cdtn_cont': qlfc_lmt_cdtn_cont,
    'rgn_lmt_cdtn_cont': rgn_lmt_cdtn_cont,
    'etc_lmt_cdtn_cont': etc_lmt_cdtn_cont,
    'ptct_cmsn': ptct_cmsn,
    'bid_rltn_dcmt_cont': bid_rltn_dcmt_cont,
    'bid_rltn_dcmt_sbmsn_term_nm': bid_rltn_dcmt_sbmsn_term_nm,
    'bid_rltn_dcmt_sbmsn_mthod_nm': bid_rltn_dcmt_sbmsn_mthod_nm,
    'nrnk_aply_psbl_yn': nrnk_aply_psbl_yn,
    'tdps_sbtn_dcmt_yn': tdps_sbtn_dcmt_yn,
    'tdps_sbtn_dcmt_cont': tdps_sbtn_dcmt_cont,
    'tdps_sbtn_dcmt_sbmsn_term_nm': tdps_sbtn_dcmt_sbmsn_term_nm,
    'tdps_sbtn_dcmt_sbmsn_mthod_nm': tdps_sbtn_dcmt_sbmsn_mthod_nm,
    'bid_ptct_aply_yn': bid_ptct_aply_yn,
    'bid_ptct_aply_dcmt_cont': bid_ptct_aply_dcmt_cont,
    'bid_ptct_aply_term_nm': bid_ptct_aply_term_nm,
    'bid_ptct_dcmt_sbmsn_mthod_nm': bid_ptct_dcmt_sbmsn_mthod_nm,
    'collb_mthod_dcmt_cont': collb_mthod_dcmt_cont,
    'collb_dcmt_sbmsn_mthod_nm': collb_dcmt_sbmsn_mthod_nm,
    'collb_dcmt_sbmsn_term_nm': collb_dcmt_sbmsn_term_nm,
    'subt_bid_dcmt_cont': subt_bid_dcmt_cont,
    'subt_bid_dcmt_sbmsn_mthod_nm': subt_bid_dcmt_sbmsn_mthod_nm,
    'subt_bid_dcmt_sbmsn_term_nm': subt_bid_dcmt_sbmsn_term_nm,
    'smns_ip_dpcn_bid_blckt_yn': smns_ip_dpcn_bid_blckt_yn,
    'opsn_cltr_bid_psbl_yn': opsn_cltr_bid_psbl_yn,
    'bid_psbl_cltr_qnty': bid_psbl_cltr_qnty,
    'prcn_nsq_bid_rslt_nm': prcn_nsq_bid_rslt_nm,
    'prcn_nsq_lowst_bid_prc': nullif(prcn_nsq_lowst_bid_prc, 0),
    'pytn_mtrs_cont': pytn_mtrs_cont,
    'evl_ptdb_clg_cont': evl_ptdb_clg_cont,
    'evl_perd_cont': evl_perd_cont,
    'bid_prc_asmc_calcw_cont': bid_prc_asmc_calcw_cont,
    'crtr_amt_bid_nm': crtr_amt_bid_nm,
    'min_esure_amt': nullif(min_esure_amt, 0),
    'min_esure_rate': nullif(min_esure_rate, 0),
    'crtr_amt': nullif(crtr_amt, 0),
    'crtr_rate': nullif(crtr_rate, 0),
    'rsv_prc_rng_cont': rsv_prc_rng_cont,
    'rsv_prc_chc_num': rsv_prc_chc_num,
    'rsv_prc_etmt_num': rsv_prc_etmt_num,
    'tplm_crrt': nullif(tplm_crrt, 0),
    'rsnb_hghprc_cfct': nullif(rsnb_hghprc_cfct, 0),
    'prpsl_evl_item_clg_list': list_transform(onbid_list(prpsl_evl_item_clg_list_json,
        '[{"evlItemCont": "VARCHAR", "evlItemPtdbScr": "VARCHAR", "evlItemDescCont": "VARCHAR", "evlItemRmkCont": "VARCHAR"}]'),
      lambda entry: {
        'evl_item_cont': entry.evlItemCont,
        'evl_item_ptdb_scr': entry.evlItemPtdbScr,
        'evl_item_desc_cont': entry.evlItemDescCont,
        'evl_item_rmk_cont': entry.evlItemRmkCont
      }),
    'prcn_bid_clg_list': list_transform(onbid_list(prcn_bid_clg_list_json,
        '[{"pbctNsq": "VARCHAR", "cltrOpbdDt": "VARCHAR", "pbctStatNm": "VARCHAR", "lowstBidPrcIndctCont": "VARCHAR", "scfbAmt": "VARCHAR", "apslPrcCtrsLowstBidRto": "VARCHAR", "frstCtrsLowstBidPrcRto": "VARCHAR"}]'),
      lambda entry: {
        'pbct_nsq': entry.pbctNsq,
        'cltr_opbd_dt': entry.cltrOpbdDt,
        'pbct_stat_nm': entry.pbctStatNm,
        'lowst_bid_prc_indct_cont': entry.lowstBidPrcIndctCont,
        'scfb_amt': entry.scfbAmt,
        'apsl_prc_ctrs_lowst_bid_rto': entry.apslPrcCtrsLowstBidRto,
        'frst_ctrs_lowst_bid_prc_rto': entry.frstCtrsLowstBidPrcRto
      }),
    'cseq_bid_inf_clg_list': list_transform(onbid_list(cseq_bid_inf_clg_list_json,
        '[{"pbctNsq": "VARCHAR", "bidDivNm": "VARCHAR", "cltrBidBgngDt": "VARCHAR", "cltrBidEndDt": "VARCHAR", "cltrOpbdDt": "VARCHAR", "pbctOpbdPlcCont": "VARCHAR", "lowstBidPrcIndctCont": "VARCHAR", "cltrDodispDt": "VARCHAR"}]'),
      lambda entry: {
        'pbct_nsq': entry.pbctNsq,
        'bid_div_nm': entry.bidDivNm,
        'cltr_bid_bgng_dt': entry.cltrBidBgngDt,
        'cltr_bid_end_dt': entry.cltrBidEndDt,
        'cltr_opbd_dt': entry.cltrOpbdDt,
        'pbct_opbd_plc_cont': entry.pbctOpbdPlcCont,
        'lowst_bid_prc_indct_cont': entry.lowstBidPrcIndctCont,
        'cltr_dodisp_dt': entry.cltrDodispDt
      })
  } AS bid_info
  FROM bid_infos
),
item_blocks AS (
  SELECT cltr_mng_no, {
    'cltr_mng_no': cltr_mng_no,
    'detail': detail,
    'bid_info': bid_info,
    'history': coalesce(history, []),
    'photos': coalesce(photos, []),
    'media': coalesce(media, [])
  } AS item
  FROM (SELECT DISTINCT cltr_mng_no FROM listed)
  LEFT JOIN item_details USING (cltr_mng_no)
  LEFT JOIN item_bid_infos USING (cltr_mng_no)
  LEFT JOIN item_history USING (cltr_mng_no)
  LEFT JOIN item_photos USING (cltr_mng_no)
  LEFT JOIN item_media USING (cltr_mng_no)
),
-- 공고 목록과 개찰 목록은 공고의 공매번호마다 한 줄이다.
openings_named AS (
  SELECT
    onbid_pbanc_no,
    pbct_no,
    strftime(make_timestamp(epoch_us(coalesce(announcements.cltr_opbd_dt, openings.cltr_opbd_dt))), '%Y-%m-%dT%H:%M:%SZ') AS opens_at,
    exct_stat_nm,
    coalesce(announcements.pbanc_mng_no, openings.pbanc_mng_no) AS pbanc_mng_no,
    coalesce(announcements.onbid_pbanc_nm, openings.onbid_pbanc_nm) AS onbid_pbanc_nm,
    coalesce(announcements.pbanc_kind_nm, openings.pbanc_kind_nm) AS pbanc_kind_nm,
    coalesce(announcements.pbanc_ymd, openings.pbanc_ymd) AS pbanc_ymd,
    coalesce(announcements.org_nm, openings.org_nm) AS org_nm,
    coalesce(announcements.rspb_sbr_nm, openings.rspb_sbr_nm) AS rspb_sbr_nm
  FROM announcements FULL JOIN openings USING (onbid_pbanc_no, pbct_no)
),
-- 공고를 고칠 때마다 상세가 한 줄씩 는다. 목록이 가리키는 판을, 없으면 가장 늦게 받은 판을 쓴다.
notices AS (
  SELECT announcement_details.* REPLACE (html_plain(anncm_al_cont) AS anncm_al_cont)
  FROM announcement_details
  LEFT JOIN (SELECT DISTINCT onbid_pbanc_no, pbanc_mng_no, true AS pointed FROM openings_named) USING (onbid_pbanc_no, pbanc_mng_no)
  QUALIFY rank() OVER (
    PARTITION BY onbid_pbanc_no
    ORDER BY pointed NULLS LAST, CASE WHEN pointed IS NULL THEN source_snapshot_id END DESC NULLS LAST
  ) = 1
),
attachments AS (
  SELECT onbid_pbanc_no, list({
    'paper_kind': onbid_paper_kind(entry.btbdAtchFileNm),
    'sha256': shown_sha256,
    'media_format': entry.media_format
  } ORDER BY nth) AS attached
  FROM (
    -- 공매번호마다 같은 파일이 다시 온다.
    SELECT onbid_pbanc_no, entry, min(nth) AS nth
    FROM (
      SELECT onbid_pbanc_no, unnest(entries) AS entry, generate_subscripts(entries, 1) AS nth
      FROM (
        SELECT onbid_pbanc_no, onbid_list(atch_file_list_json,
          '[{"btbdAtchFileNm": "VARCHAR", "sha256": "VARCHAR", "media_format": "VARCHAR"}]') AS entries
        FROM notices
      )
    )
    GROUP BY ALL
  )
  LEFT JOIN shown_papers ON shown_papers.sha256 = entry.sha256
  GROUP BY onbid_pbanc_no
),
-- 공매번호마다 공고를 말한 줄: 목록의 말을, 없으면 상세의 말을 쓴다.
announced AS (
  SELECT
    onbid_pbanc_no,
    coalesce(openings_named.pbanc_mng_no, notices.pbanc_mng_no) AS pbanc_mng_no,
    coalesce(openings_named.onbid_pbanc_nm, notices.onbid_pbanc_nm) AS onbid_pbanc_nm,
    coalesce(openings_named.pbanc_kind_nm, notices.pbanc_kind_nm) AS pbanc_kind_nm,
    coalesce(openings_named.pbanc_ymd, notices.pbanc_ymd) AS pbanc_ymd,
    org_nm,
    rspb_sbr_nm,
    pbanc_nsq_nm,
    pbanc_org_nm,
    bid_amt_rls_yn,
    pbanc_ptct_qlfc_cont,
    ptct_cmsn,
    pbanc_rtrcn_rsn_cont,
    rltn_pbanc_mng_no,
    rltn_pbanc_nm,
    anncm_al_cont
  FROM openings_named FULL JOIN notices USING (onbid_pbanc_no, pbct_no)
),
-- 공고의 칸은 공고에 한 번만 싣는다. 공매번호마다 다르게 적힌 칸은 비운다.
announcement_blocks AS (
  SELECT
    onbid_pbanc_no,
    {
      'onbid_pbanc_no': onbid_pbanc_no,
      'pbanc_mng_no': one_value(pbanc_mng_no),
      'onbid_pbanc_nm': one_value(onbid_pbanc_nm),
      'pbanc_kind_nm': one_value(pbanc_kind_nm),
      'pbanc_ymd': one_value(pbanc_ymd),
      'pbanc_nsq_nm': one_value(pbanc_nsq_nm),
      'org_nm': one_value(org_nm),
      'pbanc_org_nm': one_value(pbanc_org_nm),
      'rspb_sbr_nm': one_value(rspb_sbr_nm),
      'bid_amt_rls_yn': one_value(bid_amt_rls_yn),
      'pbanc_ptct_qlfc_cont': one_value(pbanc_ptct_qlfc_cont),
      'ptct_cmsn': one_value(ptct_cmsn),
      'pbanc_rtrcn_rsn_cont': one_value(pbanc_rtrcn_rsn_cont),
      'rltn_pbanc_mng_no': one_value(rltn_pbanc_mng_no),
      'rltn_pbanc_nm': one_value(rltn_pbanc_nm),
      'anncm_al_cont': CASE WHEN length(one_value(anncm_al_cont)) <= 20000 THEN one_value(anncm_al_cont) END,
      'anncm_al_cont_omitted': coalesce(length(one_value(anncm_al_cont)) > 20000, false),
      'atch_file_list': coalesce(any_value(attached), [])
    } AS announcement,
    [
      if_disagrees('announcements.pbanc_mng_no', pbanc_mng_no),
      if_disagrees('announcements.onbid_pbanc_nm', onbid_pbanc_nm),
      if_disagrees('announcements.pbanc_kind_nm', pbanc_kind_nm),
      if_disagrees('announcements.pbanc_ymd', pbanc_ymd),
      if_disagrees('announcements.pbanc_nsq_nm', pbanc_nsq_nm),
      if_disagrees('announcements.org_nm', org_nm),
      if_disagrees('announcements.pbanc_org_nm', pbanc_org_nm),
      if_disagrees('announcements.rspb_sbr_nm', rspb_sbr_nm),
      if_disagrees('announcements.bid_amt_rls_yn', bid_amt_rls_yn),
      if_disagrees('announcements.pbanc_ptct_qlfc_cont', pbanc_ptct_qlfc_cont),
      if_disagrees('announcements.ptct_cmsn', ptct_cmsn),
      if_disagrees('announcements.pbanc_rtrcn_rsn_cont', pbanc_rtrcn_rsn_cont),
      if_disagrees('announcements.rltn_pbanc_mng_no', rltn_pbanc_mng_no),
      if_disagrees('announcements.rltn_pbanc_nm', rltn_pbanc_nm),
      if_disagrees('announcements.anncm_al_cont', anncm_al_cont)
    ] AS disagrees
  FROM (SELECT DISTINCT onbid_pbanc_no FROM listed)
  LEFT JOIN announced USING (onbid_pbanc_no)
  LEFT JOIN attachments USING (onbid_pbanc_no)
  GROUP BY onbid_pbanc_no
)
SELECT
  listed.pnu,
  listed.onbid_pbanc_no,
  listed.cltr_mng_no,
  listed.pbct_cdtn_no,
  listed.bid_ends_at,
  {
    'pbct_no': listed.pbct_no,
    'pbct_nsq': listed.pbct_nsq,
    'item_name': item_name,
    'bid_begins_at': strftime(make_timestamp(epoch_us(bid_begins_at)), '%Y-%m-%dT%H:%M:%SZ'),
    'bid_ends_at': strftime(make_timestamp(epoch_us(bid_ends_at)), '%Y-%m-%dT%H:%M:%SZ'),
    'cltr_opbd_dt': opens_at,
    'exct_stat_nm': exct_stat_nm,
    'pbct_stat_nm': pbct_stat_nm,
    'settled': coalesce(last_opened >= bid_ends_at, false),
    'appraisal_amount_krw': nullif(appraisal_amount_krw, 0),
    'first_bid_price_krw': nullif(first_bid_price_krw, 0),
    'lowest_bid_price_krw': nullif(lowest_bid_price_krw, 0),
    'apsl_prc_ctrs_lowst_bid_rto': nullif(apsl_prc_ctrs_lowst_bid_rto, 0),
    'frst_ctrs_lowst_bid_prc_rto': nullif(frst_ctrs_lowst_bid_prc_rto, 0),
    'fee_rate': nullif(fee_rate, 0),
    'totalamt_unpc_div_nm': totalamt_unpc_div_nm,
    'usbd_nft': usbd_nft,
    'bid_prgn_nft': bid_prgn_nft,
    'land_area_m2': nullif(land_area_m2, 0),
    'building_area_m2': nullif(building_area_m2, 0),
    'usg_lcls_ctgr_name': cltr_usg_lcls_ctgr_nm,
    'usg_mcls_ctgr_name': cltr_usg_mcls_ctgr_nm,
    'usg_scls_ctgr_name': cltr_usg_scls_ctgr_nm,
    'prpt_div_nm': prpt_div_nm,
    'dsps_mthod_nm': dsps_mthod_nm,
    'cptn_mthod_nm': cptn_mthod_nm,
    'bid_mthod_nm': bid_mthod_nm,
    'bid_div_nm': bid_div_nm,
    'org_name': org_name,
    'rqst_org_nm': rqst_org_nm,
    'dtbt_rqr_edtm_cont': dtbt_rqr_edtm_cont,
    'evc_rsby_trgt_cont': evc_rsby_trgt_cont,
    'rent_mthod_nm': rent_mthod_nm,
    'rent_perd_cont': rent_perd_cont,
    'share_item_yn': share_item_yn,
    'pvct_trgt_yn': pvct_trgt_yn,
    'batc_bid_yn': batc_bid_yn,
    'crtn_yn': crtn_yn,
    'eltr_grpr_use_yn': eltr_grpr_use_yn,
    'collb_bid_psbl_yn': collb_bid_psbl_yn,
    'subt_bid_psbl_yn': subt_bid_psbl_yn,
    'twtm_gthr_bid_psbl_yn': twtm_gthr_bid_psbl_yn
  } AS round,
  -- 물건과 공고는 한 땅에서 한 줄에만 싣는다. 공고문은 길고, 회차마다 같은 글이 되풀이된다.
  CASE WHEN has_item THEN item END AS item,
  CASE WHEN has_announcement THEN announcement END AS announcement,
  CASE WHEN has_announcement THEN disagrees END AS disagrees
FROM (
  SELECT
    *,
    row_number() OVER (PARTITION BY pnu, onbid_pbanc_no, cltr_mng_no ORDER BY pbct_cdtn_no) = 1 AS has_item,
    row_number() OVER (PARTITION BY pnu, onbid_pbanc_no ORDER BY cltr_mng_no, pbct_cdtn_no) = 1 AS has_announcement
  FROM listed
) AS listed
JOIN item_blocks USING (cltr_mng_no)
JOIN announcement_blocks ON announcement_blocks.onbid_pbanc_no IS NOT DISTINCT FROM listed.onbid_pbanc_no
LEFT JOIN openings_named ON openings_named.onbid_pbanc_no = listed.onbid_pbanc_no AND openings_named.pbct_no = listed.pbct_no
LEFT JOIN (SELECT cltr_mng_no, pbct_nsq, max(opened_at) AS last_opened FROM results GROUP BY ALL) AS told
  ON told.cltr_mng_no = listed.cltr_mng_no AND told.pbct_nsq IS NOT DISTINCT FROM listed.pbct_nsq
