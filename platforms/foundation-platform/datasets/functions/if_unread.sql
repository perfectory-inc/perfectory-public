-- 원천의 글을 읽지 못해 비운 칸의 이름. 빈칸과 0뿐인 글은 못 읽은 것이 아니라 원천이 안 적은 것이다.
CREATE OR REPLACE TEMP MACRO if_unread(field, written, value) AS
  CASE WHEN value IS NULL AND regexp_matches(written, '[^ 0.,/-]') THEN field END;
