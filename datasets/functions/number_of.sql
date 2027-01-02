-- 글자로 적힌 수. 수가 아닌 글은 비운다.
CREATE OR REPLACE TEMP MACRO number_of(written) AS
  CASE WHEN regexp_full_match(trim(written), '-?[0-9]*[.]?[0-9]+') THEN CAST(trim(written) AS DOUBLE) END;
