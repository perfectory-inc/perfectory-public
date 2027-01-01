-- 한 땅의 줄들이 말한 값. 서로 다르게 말하면 어느 쪽도 고르지 않고 비운다.
CREATE OR REPLACE TEMP MACRO one_value(said) AS CASE WHEN min(said) = max(said) THEN min(said) END;
