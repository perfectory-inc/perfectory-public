-- 공고 첨부가 어떤 서류인지를 원래 파일 이름에서 읽는다. 문서에는 이름 대신 이 종류만 싣는다. 앞의 줄이 먼저다.
CREATE OR REPLACE TEMP MACRO onbid_paper_kind(file_name) AS CASE
  WHEN regexp_matches(file_name, '감정|평가|감평') THEN 'appraisal'
  WHEN regexp_matches(file_name, '등기|공부') THEN 'register'
  WHEN regexp_matches(file_name, '계약|신탁') THEN 'contract'
  WHEN regexp_matches(file_name, '공고|입찰|안내|유의') THEN 'notice'
  WHEN regexp_matches(file_name, '위치|도면|사진|지적|현장') THEN 'map'
  WHEN regexp_matches(file_name, '대장|토지이용|현황') THEN 'ledger'
END;
