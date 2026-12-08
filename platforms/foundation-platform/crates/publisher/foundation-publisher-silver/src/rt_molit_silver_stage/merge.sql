-- A month's rows from its two sources' staged rows (root ADR-0349 addendum, W121g, coordinator 2026-12-08: record
-- linkage with survivorship): {first} and {second}, each a source's newest object staged as `rt_deals_<i>`, {first}
-- the source whose attributes win (the contract's identity.attribute_precedence). Both name a transaction alike
-- (names.sql), so a row_key both hold is one transaction.
--
-- A transaction either holds is a row; its attributes are {first}'s where {first} holds it, else {second}'s. Its
-- mutable columns (the contract's csv.mutable_columns: 해제사유발생일 → cancel_date, 등기일자 → registration_date,
-- and cancelled, which cancel_date decides) are those of the source collected last among those that hold it:
-- {second}'s when {second_later} and it holds the row and means another day, with its fields of those headers
-- patched into provider_fields_json; else the attribute source's, kept as it writes them.
CREATE OR REPLACE TEMP TABLE {out} AS
WITH first AS (SELECT * FROM {first}),
second AS (SELECT * FROM {second}),
attributed AS (
  SELECT * FROM first
  UNION ALL BY NAME
  SELECT * FROM second WHERE row_key NOT IN (SELECT row_key FROM first)
),
later AS (
  SELECT row_key, cancel_date, registration_date, provider_fields_json FROM second WHERE {second_later}
),
merged AS (
  SELECT a.*, l.row_key IS NOT NULL
           AND (l.cancel_date IS DISTINCT FROM a.cancel_date OR l.registration_date IS DISTINCT FROM a.registration_date)
           AS foundation_later_differs,
         l.cancel_date AS foundation_later_cancel_date,
         l.registration_date AS foundation_later_registration_date,
         l.provider_fields_json AS foundation_later_fields
  FROM attributed a LEFT JOIN later l USING (row_key)
)
SELECT * EXCLUDE (foundation_later_differs, foundation_later_cancel_date, foundation_later_registration_date,
                  foundation_later_fields)
       REPLACE (
         CASE WHEN foundation_later_differs THEN foundation_later_cancel_date ELSE cancel_date END AS cancel_date,
         CASE WHEN foundation_later_differs THEN foundation_later_registration_date ELSE registration_date END
           AS registration_date,
         CASE WHEN foundation_later_differs THEN foundation_later_cancel_date IS NOT NULL ELSE cancelled END AS cancelled,
         CASE WHEN foundation_later_differs
              THEN CAST(json_merge_patch(provider_fields_json, {mutable_fields}) AS VARCHAR)
              ELSE provider_fields_json END AS provider_fields_json)
FROM merged;
