-- The readers `data_go_kr_onbid.READERS` and `valid_pnu` applied to each provider field, as DuckDB
-- macros over the JSON value. They follow what that Python did, quirks included, so
-- the rows a Spark load wrote are the rows this writes (python_values.sql runs first).
-- Parameter: {pnu_dialect} (`WHEN '<provider digit>' THEN '<standard digit>'`, one per entry of the
-- source contract's pnu.provider_ledger_kind_digits). The whole, decimal, time and list readers are the dataset folders'
-- (datasets/functions/onbid_*.sql).

-- onbid_pnu: the provider's ltnoPnu with its 11th digit read through the hub dialect, kept only when
-- the result is a PNU (is_pnu, pnu.contract.json); None otherwise.
CREATE OR REPLACE MACRO onbid_pnu_digit(t) AS CASE substr(t, 11, 1) {pnu_dialect} END;
CREATE OR REPLACE MACRO onbid_pnu_standard(t) AS left(t, 10) || onbid_pnu_digit(t) || substr(t, 12);
CREATE OR REPLACE MACRO onbid_pnu(v) AS
  CASE WHEN is_pnu(onbid_pnu_standard(onbid_or_blank(v))) THEN onbid_pnu_standard(onbid_or_blank(v)) END;
