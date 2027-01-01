-- 글에서 찾은 토막이 주민등록번호인가. 줄표가 없으면 다른 번호일 수 있어, 끝자리가 나머지를 검산할 때만 그렇다.
-- 법인등록번호도 열세 자리다: 앞 두 자리가 등기소(11~28), 다섯째와 여섯째가 법인의 종류이고, 끝자리의 검산이 다르다.
CREATE OR REPLACE TEMP MACRO resident_number(piece) AS
  list_transform([list_transform(regexp_extract_all(piece, '[0-9]'), lambda digit: CAST(digit AS INTEGER))], lambda digits:
    len(digits) = 13
    AND (
      regexp_matches(piece, '[~-]')
      OR (11 - list_sum(list_transform(range(1, 13), lambda nth: digits[nth] * (2 + (nth - 1) % 8))) % 11) % 10 = digits[13]
    )
    AND NOT (
      digits[1] * 10 + digits[2] BETWEEN 11 AND 28
      AND digits[5] * 10 + digits[6] IN (11, 12, 13, 14, 15, 21, 22, 31)
      AND (10 - list_sum(list_transform(range(1, 13), lambda nth: digits[nth] * (2 - nth % 2))) % 10) % 10 = digits[13]
    )
  )[1];
