-- 기관이 공개한 사람 이름을 적힌 그대로. 경매와 공매 문서의 이름 칸은 모두 여기를 지난다: 여기서 NULL 을 내면 함께 빠진다.
CREATE OR REPLACE TEMP MACRO person_name(said) AS nullif(trim(said), '');
