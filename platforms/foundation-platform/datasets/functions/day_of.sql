-- 글자로 적힌 날을, 원천이 적은 만큼만: 2021-03-01, 2021-03, 2021. 모르는 달과 날을 원천은 00 으로 적거나 뺀다.
-- 날이 아닌 글은 비운다.
CREATE OR REPLACE TEMP MACRO day_of(written) AS list_transform(
  [regexp_extract(trim(written), '^([12][0-9]{3})(?:[-./]?([0-9]{2}))?(?:[-./]?([0-9]{2}))?$', ['year', 'month', 'day'])],
  lambda said: CASE
    WHEN said.year = '' THEN NULL
    WHEN said.month IN ('', '00') THEN said.year
    WHEN said.month > '12' THEN NULL
    WHEN said.day IN ('', '00') THEN said.year || '-' || said.month
    WHEN try_strptime(said.year || said.month || said.day, '%Y%m%d') IS NOT NULL
      THEN said.year || '-' || said.month || '-' || said.day
  END
)[1];
