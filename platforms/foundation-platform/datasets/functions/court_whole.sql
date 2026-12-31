-- 법원경매의 정수: 숫자로 된 글(쉼표와 전각 숫자도 받는다)과 0 이 아닌 정수. 빈 칸을 수 0 으로 주는 칸이 있어 수 0 은 NULL 이고,
-- 글 '0' 은 0 이다. `text` 는 원천이 적은 글이다.
CREATE OR REPLACE TEMP MACRO court_whole(v) AS {'value':
  CASE WHEN regexp_full_match(onbid_ascii_digits(replace(onbid_or_blank(v), ',', '')), '-?[0-9]+')
       THEN TRY_CAST(onbid_ascii_digits(replace(onbid_or_blank(v), ',', '')) AS BIGINT) END,
  'text': nullif(onbid_or_blank(v), '')};
