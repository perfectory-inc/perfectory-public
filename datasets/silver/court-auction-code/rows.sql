WITH codes AS (
  SELECT line_number, n,
    py_text(json_extract(item, '$.systmCd')) AS system_code,
    coalesce(py_text(json_extract(item, '$.intgCdOnrIdntId')), py_text(json_extract(item, '$.systmCd'))) AS owner_code,
    py_text(json_extract(item, '$.intgGrpCd')) AS group_code,
    py_text(json_extract(item, '$.intgCd')) AS code,
    py_text(json_extract(item, '$.intgCdNm')) AS name,
    py_text(json_extract(item, '$.intgCdOnrDvsCd')) AS owner_kind_code,
    py_text(json_extract(item, '$.intgInscrtMtjrCdLstCtt')) AS listed_codes_raw,
    py_text(json_extract(item, '$.fstmIntgCdAddCtt')) AS first_extra_raw,
    py_text(json_extract(item, '$.scntmIntgCdAddCtt')) AS second_extra_raw
  FROM (SELECT line_number, unnest(court_items(json_extract(court_data(read_outcome, body), '$.sccdLst')), max_depth := 2) FROM answers)
)
SELECT * EXCLUDE (line_number, n), line_number AS source_line_number
FROM codes
WHERE system_code IS NOT NULL AND group_code IS NOT NULL AND code IS NOT NULL
QUALIFY row_number() OVER (PARTITION BY system_code, owner_code, group_code, code ORDER BY line_number DESC, n DESC) = 1
