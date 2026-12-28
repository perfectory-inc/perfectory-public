"""One question of production, asked once and deleted with this file (contract_check.ONCE): how many rows of the building
registers' titles hang on no lot, and why: what the row wrote, what became of its dong, whether the lot stands where the
dong's lots went, and of a number no lot holds, whether a lot of the map held it once and how the land ledger says it
ended. The door and its second look are door_comparison.py's; the answer is counts alone."""

import json

from foundation_dagster import door_comparison

NAME = "unplaced_titles"
TITLES = "silver.building_register_title"
SQL = """-- 어느 땅에도 못 붙은 표제부 줄과 까닭(표는 silver.building_register_title). 번호·주소·이름은 내지 않는다.
-- 문(gold.place_number, 그다음 같은 동의 다른 번호)이 찾는 줄은 attached 한 줄로만 센다.
WITH RECURSIVE titles AS MATERIALIZED (
  SELECT written, pnu, use, count(*) AS n FROM (
    SELECT TRY_CAST(pnu AS UBIGINT) AS pnu, CASE left(trim(purpose_code_raw), 2)
        WHEN '17' THEN 'factory' WHEN '18' THEN 'warehouse' ELSE 'other' END AS use, CASE
        WHEN regexp_full_match(pnu, '[0-9]{10}[1289][0-9]{8}') THEN
          CASE WHEN substr(pnu, 12, 4) = '0000' THEN 'lot zero' ELSE 'a number' END
        WHEN coalesce(trim(pnu), '') <> '' THEN 'malformed'
        WHEN substr(register_parcel_key, 11, 1) = '2' THEN 'a block'
        ELSE 'nothing' END AS written
    FROM (SELECT *, rank() OVER (PARTITION BY mgm_bldrgst_pk ORDER BY valid_from_utc DESC NULLS LAST, ingested_at_utc DESC NULLS LAST) AS foundation_current_rank FROM {source})
    WHERE foundation_current_rank = 1 AND (row_state IS NULL OR row_state <> 'removed'))
  GROUP BY ALL),
numbers AS MATERIALIZED (SELECT TRY_CAST(pnu AS UBIGINT) AS pnu, hash(place_id) AS place
  FROM (SELECT *, rank() OVER (PARTITION BY pnu ORDER BY version_seq DESC NULLS LAST) AS foundation_current_rank FROM lakehouse.gold.place_number)
  WHERE foundation_current_rank = 1 AND (row_state IS NULL OR row_state <> 'removed')),
registered AS MATERIALIZED (SELECT DISTINCT pnu // 1000000000 AS code FROM numbers),
codes AS MATERIALIZED (SELECT TRY_CAST(code AS UBIGINT) AS code, TRY_CAST(current_code AS UBIGINT) AS current_code, status, hops
  FROM lakehouse.silver.legal_dong_code_current),
former AS MATERIALIZED (SELECT code, current_code, hops FROM codes WHERE status = 'current' AND hops > 0
  QUALIFY count(*) OVER (PARTITION BY current_code ORDER BY hops) = hops),
dong AS (FROM former UNION ALL SELECT DISTINCT current_code, current_code, 0 FROM former),
known AS MATERIALIZED (SELECT code AS held, current_code, hops AS held_hops FROM dong WHERE code IN (FROM registered)),
other_codes AS MATERIALIZED (SELECT code, held FROM dong JOIN known USING (current_code)
  WHERE hops > held_hops OR code NOT IN (SELECT held FROM known)),
missed AS MATERIALIZED (SELECT written, pnu, use, n, pnu // 1000000000 AS code FROM titles ANTI JOIN numbers USING (pnu)
  WHERE written IN ('a number', 'lot zero')),
again AS (SELECT asked, count(DISTINCT place) AS places FROM (
    SELECT missed.pnu AS asked, held * 1000000000 + missed.pnu % 1000000000 AS pnu
    FROM missed JOIN other_codes ON other_codes.code = missed.code) JOIN numbers USING (pnu) GROUP BY asked),
lost AS MATERIALIZED (SELECT written, pnu, use, n, code, places FROM missed LEFT JOIN again ON asked = pnu
  WHERE places IS DISTINCT FROM 1),
moves AS MATERIALIZED (SELECT DISTINCT TRY_CAST(old_code AS UBIGINT) AS old_code, TRY_CAST(new_code AS UBIGINT) AS new_code
  FROM lakehouse.silver.legal_dong_code_change c
  WHERE kind = 'pair' AND coalesce(old_code, '') <> '' AND coalesce(new_code, '') <> '' AND old_code <> new_code
    AND (starts_with(coalesce(source, ''), 'steward:') OR NOT EXISTS (SELECT 1 FROM lakehouse.silver.legal_dong_code_change w
      WHERE w.kind = 'supersession' AND w.old_code = c.old_code AND w.new_code = c.new_code))),
onward(start, code) AS (SELECT DISTINCT code, code FROM lost
  UNION SELECT start, new_code FROM onward JOIN moves ON old_code = onward.code),
back(start, code) AS (SELECT DISTINCT code, code FROM lost WHERE code NOT IN (FROM registered)
  UNION SELECT start, old_code FROM back JOIN moves ON new_code = back.code),
elsewhere AS MATERIALIZED (SELECT pnu, w.code * 1000000000 + pnu % 1000000000 AS there
  FROM lost JOIN (FROM onward UNION FROM back) w ON w.start = lost.code WHERE written = 'a number'),
standing AS (SELECT elsewhere.pnu, count(DISTINCT place) AS lots FROM elsewhere JOIN numbers ON numbers.pnu = there GROUP BY 1),
ledger AS (SELECT DISTINCT elsewhere.pnu FROM elsewhere JOIN (SELECT TRY_CAST(pnu AS UBIGINT) AS there
    FROM (SELECT *, rank() OVER (PARTITION BY pnu ORDER BY source_snapshot_id DESC NULLS LAST, ingested_at_utc DESC NULLS LAST) AS foundation_current_rank
      FROM lakehouse.silver.land_forest_ledger WHERE TRY_CAST(pnu AS UBIGINT) IN (SELECT there FROM elsewhere))
    WHERE foundation_current_rank = 1 AND (row_state IS NULL OR row_state <> 'removed')) USING (there)),
listed AS (SELECT TRY_CAST(region_cd AS UBIGINT) AS code, bool_or(status = '존재') AS stands FROM lakehouse.silver.legal_dong_code
  WHERE snapshot_date = (SELECT max(snapshot_date) FROM lakehouse.silver.legal_dong_code) GROUP BY 1),
fates AS (SELECT asked.code, CASE
    WHEN former.code IS NOT NULL THEN 'renamed'
    WHEN codes.status = 'current' AND codes.hops > 0 THEN 'merged'
    WHEN codes.status IN ('split', 'cycle') THEN codes.status
    WHEN registered.code IS NOT NULL THEN 'stands'
    WHEN codes.code IS NOT NULL THEN 'newer than the map'
    WHEN stands THEN 'stands, no lot on the map'
    WHEN NOT stands THEN 'ended, successor unknown'
    ELSE 'unknown code' END AS dong
  FROM (SELECT DISTINCT code FROM lost) asked LEFT JOIN former USING (code) LEFT JOIN codes USING (code)
    LEFT JOIN registered USING (code) LEFT JOIN listed USING (code)),
judged AS MATERIALIZED (SELECT written, dong, CASE WHEN written = 'lot zero' THEN NULL
      WHEN places > 1 OR lots > 1 THEN 'two lots' WHEN lots = 1 THEN 'one lot'
      WHEN ledger.pnu IS NOT NULL THEN 'in the land ledger only' ELSE 'none' END AS lot, use, n, lost.pnu
  FROM lost JOIN fates USING (code) LEFT JOIN standing USING (pnu) LEFT JOIN ledger USING (pnu)),
-- 어느 필지도 갖지 않은 번호: 지도에 있던 적이 있는지, 토지대장의 마지막 사유가 무엇인지, 그 사유가 적은 필지가 지금 서 있는지.
missing AS MATERIALIZED (SELECT DISTINCT pnu FROM judged WHERE lot = 'none'),
mapped AS (SELECT DISTINCT pnu FROM (SELECT TRY_CAST(code AS UBIGINT) AS pnu FROM lakehouse.gold.place_id_bridge
    WHERE unit = 'parcel') SEMI JOIN missing USING (pnu)),
events AS (SELECT pnu, reason_code, trim(reason) AS reason,
    regexp_extract(trim(reason), '^(산)? ?([0-9]{1,4})(?:-([0-9]{1,4}))? ?번', ['hill', 'main', 'sub']) AS named
  FROM (SELECT * REPLACE (TRY_CAST(pnu AS UBIGINT) AS pnu) FROM lakehouse.silver.land_transfer_history
    WHERE row_state IS DISTINCT FROM 'removed') SEMI JOIN missing USING (pnu)
  QUALIFY row_number() OVER (PARTITION BY pnu
    ORDER BY moved_at DESC NULLS LAST, transfer_history_seq DESC, source_snapshot_id DESC) = 1),
past AS (SELECT missing.pnu, mapped.pnu IS NOT NULL AS once_on_the_map, coalesce(reason_code, 'no event') AS ended_by,
    regexp_replace(reason, '(산 ?)?-?[0-9]+(-[0-9]+)?', '', 'g') AS sentence,
    CASE WHEN named.main <> '' THEN there.pnu IS NOT NULL END AS the_lot_it_names_stands
  FROM missing LEFT JOIN mapped USING (pnu) LEFT JOIN events USING (pnu) LEFT JOIN numbers there
    ON there.pnu = missing.pnu // 1000000000 * 1000000000 + if(named.hill = '산', 200000000, 100000000)
      + coalesce(TRY_CAST(named.main AS UBIGINT), 0) * 10000 + coalesce(TRY_CAST(named.sub AS UBIGINT), 0))
SELECT written, dong, lot, once_on_the_map, ended_by, min(sentence) AS sentence, the_lot_it_names_stands, use,
  CAST(sum(n) AS BIGINT) AS rows, count(DISTINCT pnu) AS numbers
FROM (SELECT judged.*, past.* EXCLUDE (pnu) FROM judged LEFT JOIN past ON lot = 'none' AND past.pnu = judged.pnu
  UNION ALL BY NAME SELECT 'attached' AS written, use, n, pnu FROM titles
    WHERE written IN ('a number', 'lot zero') AND pnu NOT IN (SELECT pnu FROM lost)
  UNION ALL BY NAME SELECT written, use, n FROM titles WHERE written NOT IN ('a number', 'lot zero'))
GROUP BY written, dong, lot, once_on_the_map, ended_by, the_lot_it_names_stands, use ORDER BY ALL"""


def ask(read, log):
    for row in door_comparison.answered(read, NAME, TITLES, SQL):
        log(f"{NAME}: " + json.dumps(row, ensure_ascii=False))
