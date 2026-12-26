-- The relation lines of the land movement history: one row per current event
-- whose reason sentence names the other parcel of an official link, read from its fixed form.
--   10  "산 12-3번에서 등록전환"        registration_conversion_from: the 임야대장 lot it came from
--   11  "12-3번으로 등록전환되어 말소"    registration_conversion_to: the 토지대장 lot it became
--   43  "(산 )12-3에서 지번변경"         jibun_change_from: the number it had
-- The other parcel is in the same 법정동: its PNU is the row's 법정동 code, the ledger digit (2 for
-- 산, else 1) and the 본번·부번 padded to four digits. A sentence of another form, or a 본번 of 0
-- or a number past four digits, is `unparsed`: kept with its sentence, counted per reason code, never
-- guessed. Split and merge sentences are not read (their links are shelved).
-- Parameters, each named in braces where it is used: history (the history at its pin, in its
-- contract's columns), history_removal and removal (the history's and this table's removal
-- columns, each from its contract: silver_changes::removal_column), history_current (the history contract's current-row query over
-- `relation_history_keys`), build (the build id), snapshot (the history snapshot read), ingested
-- (the build's instant, epoch seconds).

-- Only the keys that hold a line are held: the history is 245 million rows of 147 million keys, and
-- 4.6 million rows hold a line (2026-12-15). Holding every row with its sentence (7 GB of text) ran
-- the lane's task out of memory on every run from 2026-12-10, and `silver.parcel_lineage` stayed
-- empty. The keys are read first in their narrow columns, then the versions of those keys; each
-- read streams the pinned table and holds only what it keeps.
CREATE OR REPLACE TEMP TABLE relation_keys AS
SELECT DISTINCT pnu, parcel_history_seq FROM {history}
WHERE reason_code IN ('10', '11', '43');

-- Every version of each key that holds a line in any version: the newest row is chosen among all
-- of them, so a line a later version replaced by another reason is not current.
CREATE OR REPLACE TEMP TABLE relation_history_keys AS
SELECT h.pnu, h.parcel_history_seq, transfer_history_seq, reason_code, reason, moved_at, source_snapshot_id,
       ingested_at_utc, {history_removal}
FROM {history} h SEMI JOIN relation_keys k
  ON h.pnu = k.pnu AND h.parcel_history_seq IS NOT DISTINCT FROM k.parcel_history_seq;

CREATE OR REPLACE TEMP TABLE relation_read AS
SELECT pnu, transfer_history_seq, reason_code, reason, moved_at,
       CASE reason_code
         WHEN '10' THEN 'registration_conversion_from'
         WHEN '11' THEN 'registration_conversion_to'
         ELSE 'jibun_change_from'
       END AS relation_kind,
       CASE reason_code
         WHEN '10' THEN regexp_extract(trim(reason), '^(산) ?([0-9]{1,4})(-([0-9]{1,4}))?번에서 등록전환$',
                                       ['mountain', 'main', 'dash', 'sub'])
         WHEN '11' THEN regexp_extract(trim(reason), '^()([0-9]{1,4})(-([0-9]{1,4}))?번으로 등록전환되어 말소$',
                                       ['mountain', 'main', 'dash', 'sub'])
         ELSE regexp_extract(trim(reason), '^(산)? ?([0-9]{1,4})(-([0-9]{1,4}))?에서 지번변경$',
                             ['mountain', 'main', 'dash', 'sub'])
       END AS form
FROM ({history_current})
WHERE reason_code IN ('10', '11', '43');

CREATE OR REPLACE TEMP TABLE relation_lines AS
WITH numbered AS (
  SELECT *, TRY_CAST(nullif(form.main, '') AS INTEGER) AS main_number,
         coalesce(TRY_CAST(nullif(form.sub, '') AS INTEGER), 0) AS sub_number,
         form.mountain = '산' AS mountain
  FROM relation_read
), judged AS (
  SELECT *, coalesce(main_number BETWEEN 1 AND 9999, false) AS parsed FROM numbered
)
SELECT pnu, transfer_history_seq, reason_code, relation_kind,
       CASE WHEN parsed THEN
         (CASE WHEN mountain THEN '산' ELSE '' END) || main_number::VARCHAR
         || (CASE WHEN sub_number > 0 THEN '-' || sub_number::VARCHAR ELSE '' END)
       END AS related_jibun,
       CASE WHEN parsed THEN
         left(pnu, 10) || (CASE WHEN mountain THEN '2' ELSE '1' END)
         || lpad(main_number::VARCHAR, 4, '0') || lpad(sub_number::VARCHAR, 4, '0')
       END AS related_pnu,
       CASE WHEN parsed THEN 'parsed' ELSE 'unparsed' END AS parse_status,
       reason, moved_at,
       '{build}' AS source_record_id,
       CAST(NULL AS BIGINT) AS source_line_number,
       '{snapshot}' AS source_snapshot_id,
       to_timestamp({ingested}) AS ingested_at_utc,
       CAST(NULL AS VARCHAR) AS {removal}
FROM judged;
