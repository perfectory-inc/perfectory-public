-- 값이 없으면 0 을 적는 칸에서 읽은 것. 그 0 은 안 적은 것이다.
CREATE OR REPLACE TEMP MACRO court_blank_zero(cell) AS CASE WHEN cell.value = 0 THEN NULL ELSE cell END;
