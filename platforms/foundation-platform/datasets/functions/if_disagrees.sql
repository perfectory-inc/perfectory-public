-- 한 땅의 줄들이 서로 다르게 말해 비운 칸의 이름.
CREATE OR REPLACE TEMP MACRO if_disagrees(field, said) AS CASE WHEN min(said) <> max(said) THEN field END;
