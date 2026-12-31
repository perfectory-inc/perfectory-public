-- 법원경매의 소수. 수이거나 숫자로 된 글이고, 수를 쓴 글이 아니면 NULL 이다. `text` 는 원천이 적은 글이다.
CREATE OR REPLACE TEMP MACRO court_decimal(v) AS {'value': list_transform(
  [CASE WHEN json_type(v) IN ('VARCHAR', 'BIGINT', 'UBIGINT', 'DOUBLE', 'HUGEINT')
        THEN lower(onbid_ascii_digits(trim(py_str(v), py_ws()))) END],
  lambda t: CASE
    WHEN regexp_full_match(t, '[+-]?(([0-9](_?[0-9])*)(\.([0-9](_?[0-9])*)?)?|\.[0-9](_?[0-9])*)(e[+-]?[0-9](_?[0-9])*)?')
      THEN TRY_CAST(replace(t, '_', '') AS DOUBLE)
    WHEN regexp_full_match(t, '[+-]?(inf|infinity|nan)') THEN TRY_CAST(t AS DOUBLE)
  END
)[1], 'text': py_text(v)};
