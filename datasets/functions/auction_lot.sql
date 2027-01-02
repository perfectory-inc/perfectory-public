-- 경매와 공매의 한 줄이 놓인 땅의 번호: 적재가 찾은 것이고, 못 찾았으면 사이트가 적은 것이다. 문서를 짓는 SQL 과 닫을 땅을 찾는 셈이 같이 부른다.
CREATE OR REPLACE TEMP MACRO auction_lot(found, written) AS
  coalesce(found, CASE WHEN is_pnu(written) THEN written END);
