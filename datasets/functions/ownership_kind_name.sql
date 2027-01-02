-- 소유구분의 이름. 토지소유는 이름에 쉼표가 든 셋을 쉼표 없이 내준다: 토지(임야)대장이 적는 이름으로 맞춘다.
CREATE OR REPLACE TEMP MACRO ownership_kind_name(code, name) AS CASE code
  WHEN '00' THEN '일본인, 창씨명등'
  WHEN '03' THEN '외국인, 외국공공기관'
  WHEN '04' THEN '시, 도유지'
  ELSE name
END;
