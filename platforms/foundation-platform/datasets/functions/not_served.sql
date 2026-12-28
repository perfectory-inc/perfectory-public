-- 앞문이 내지 않는 파일인가. 문서에 실으면 눌러도 열리지 않는다. 앞문의 목록에는 파일 이름인 해시를 한 번 더 SHA-256 한 앞 열두 글자가 있다.
CREATE OR REPLACE TEMP MACRO not_served(file) AS
  left(sha256(file), 12) IN (SELECT unnest(CAST(@unserved_files@ -> '$.files' AS VARCHAR[])));
