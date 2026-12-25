-- 온비드의 지번 PNU. 11번째 자리를 건축물대장처럼 적어(0 대지, 1 산) 표준 자리로 바꾼다. 바꾼 것이 PNU 가 아니면 NULL 이다.
CREATE OR REPLACE TEMP MACRO onbid_pnu(v) AS list_filter(
  [left(onbid_or_blank(v), 10)
   || CAST(json_extract(@onbid@, '$.pnu.provider_ledger_kind_digits') AS MAP(VARCHAR, VARCHAR))[substr(onbid_or_blank(v), 11, 1)]
   || substr(onbid_or_blank(v), 12)],
  lambda pnu: is_pnu(pnu)
)[1];
