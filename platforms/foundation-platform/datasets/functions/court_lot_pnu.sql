-- 목록의 물건이 적은 법정동 코드(원천 계약이 자릿수를 적은 네 칸)와 대표 지번을 이은 열아홉 자리 필지 번호. 한 칸이라도 제
-- 자릿수의 숫자가 아니거나 지번이 줄글이면 NULL 이다.
CREATE OR REPLACE TEMP MACRO court_lot_pnu(item) AS
  list_reduce(
    list_transform(
      list_zip([item.daepyoSidoCd, item.daepyoSiguCd, item.daepyoDongCd, item.daepyoRdCd],
               json_extract_string(@court@, '$.pnu_resolution.from_code.legal_dong_code_widths[*]')),
      lambda part: CASE WHEN regexp_full_match(onbid_or_blank(part[1]), '\p{Nd}{' || part[2] || '}') THEN onbid_or_blank(part[1]) END),
    lambda code, part: code || part)
  || list_transform(
    [regexp_extract(regexp_replace(coalesce(py_text(item.daepyoLotno), ''), '[' || py_ws() || ']+', '', 'g'),
                    place_lot_re(), ['mountain', 'main', 'sub'])],
    lambda lot: CASE WHEN lot.main <> '' AND place_int(lot.main) <= 9999 AND coalesce(place_int(nullif(lot.sub, '')), 0) <= 9999
                     THEN CASE WHEN lot.mountain = '산' THEN '2' ELSE '1' END || lpad(CAST(place_int(lot.main) AS VARCHAR), 4, '0')
                          || lpad(CAST(coalesce(place_int(nullif(lot.sub, '')), 0) AS VARCHAR), 4, '0') END
  )[1];
