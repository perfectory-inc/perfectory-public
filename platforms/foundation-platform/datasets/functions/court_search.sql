-- 법원경매 목록 한 쪽의 답에서 물건들과 전체 건수. 200 이 아니거나 본문이 JSON 이 아닌 줄은 NULL 이다. 쪽 하나가 165KB 라 본문은
-- 읽는 칸만 적어 한 번만 푼다.
CREATE OR REPLACE TEMP MACRO court_search(http_status, body) AS list_transform(
  [CASE WHEN TRY_CAST(http_status AS DOUBLE) = 200 AND json_type(http_status) <> 'VARCHAR' THEN json_extract_string(body, '$') END],
  lambda answer: CASE WHEN json_valid(answer) THEN json_transform(answer, '{
    "data": {"dlt_srchResult": [{"boCd": "JSON", "saNo": "JSON", "maemulSer": "JSON", "mokmulSer": "JSON", "srnSaNo": "JSON",
      "jiwonNm": "JSON", "jpDeptNm": "JSON", "gamevalAmt": "JSON", "minmaePrice": "JSON", "maeGiil": "JSON",
      "notifyMinmaePrice1": "JSON", "maemulUtilCd": "JSON", "ipchalGbncd": "JSON", "ipgiganFday": "JSON", "ipgiganTday": "JSON", "mulBigo": "JSON",
      "maeHh1": "JSON", "maegyuljGiil": "JSON", "maePlace": "JSON", "yuchalCnt": "JSON", "maeAmt": "JSON",
      "jinstatCd": "JSON", "mulStatcd": "JSON", "mulJinYn": "JSON", "lclsUtilCd": "JSON", "mclsUtilCd": "JSON",
      "sclsUtilCd": "JSON", "hjguSido": "JSON", "hjguSigu": "JSON", "hjguDong": "JSON", "hjguRd": "JSON",
      "daepyoSidoCd": "JSON", "daepyoSiguCd": "JSON", "daepyoDongCd": "JSON", "daepyoRdCd": "JSON", "daepyoLotno": "JSON",
      "rdNm": "JSON", "buldNo": "JSON", "buldNm": "JSON", "printSt": "JSON", "wgs84Xcordi": "JSON", "wgs84Ycordi": "JSON"}],
             "dma_pageInfo": {"totalCnt": "JSON"}}}') END
)[1].data;
