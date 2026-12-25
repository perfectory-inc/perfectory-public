-- 등록부 한 종의 줄 전체가 짓는 데 쓸 만한지 본다. 같은 열쇠의 줄이 둘이면 두 필지에 하나씩 놓일 수도 있어, 필지마다 짓는
-- 문서에서는 보이지 않는다.
CREATE OR REPLACE TEMP MACRO checked_register(register_name, register_key, parcel) AS CASE
  WHEN count(*) > count(DISTINCT nullif(trim(register_key, ' '), ''))
    THEN error(register_name || ': 등록부 열쇠가 없거나 겹친다')
  WHEN NOT bool_and(is_pnu(trim(parcel, ' '))) THEN error(register_name || ': 필지 번호의 모양이 틀렸다')
  ELSE TRUE
END;
