-- 목적물의 법정동 코드 열 자리: 원천 계약이 적은 네 칸을 이은 것. 한 칸이라도 제 자릿수의 숫자가 아니면 NULL 이다.
CREATE OR REPLACE TEMP MACRO court_dong_code(item) AS list_reduce(
  list_transform(
    list_zip(
      json_extract_string(@court@, '$.collection.pnu_assembly.legal_dong_code_fields[*]'),
      json_extract_string(@court@, '$.pnu_resolution.from_code.legal_dong_code_widths[*]')
    ),
    lambda part: CASE WHEN regexp_full_match(onbid_or_blank(json_extract(item, '$.' || part[1])), '\p{Nd}{' || part[2] || '}')
                      THEN onbid_or_blank(json_extract(item, '$.' || part[1])) END
  ),
  lambda code, part: code || part
);
