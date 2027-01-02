-- 층의 이름. 대장의 층구분과 층번호로만 짓고, 둘이 어느 층인지 말하지 않으면 비운다.
CREATE OR REPLACE TEMP MACRO floor_label(kind, number) AS CASE kind
  WHEN 'rooftop' THEN '옥탑'
  WHEN 'all_floors' THEN '각층'
  WHEN 'basement' THEN '지하 ' || number || '층'
  WHEN 'unknown' THEN NULL
  ELSE number || '층'
END;
