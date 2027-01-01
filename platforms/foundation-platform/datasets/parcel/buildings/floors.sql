-- 층에는 필지 번호가 없어 표제부의 필지에 붙인다. 표제부가 없는 층은 어느 문서에도 없다.
-- 적힌 이름은 층 하나의 이름일 때만 읽는다. 그 밖의 말("1층(증축)", "다락")은 적힌 그대로 둔다.
WITH named AS (
  SELECT
    *,
    nullif(trim(floor_label_raw), '') AS floor_name,
    CASE
      WHEN floor_kind IN ('above_ground', 'basement', 'rooftop')
        THEN regexp_extract(
          regexp_replace(floor_label_raw, '\s', '', 'g'),
          '^(지하|지상|옥탑|지|옥|B)?([0-9]{1,5})?층?$',
          ['kind', 'number']
        )
    END AS said
  FROM register_floors
),
read AS (
  SELECT
    *,
    CASE
      WHEN said.kind IN ('지하', '지', 'B') THEN 'basement'
      WHEN said.kind IN ('옥탑', '옥') THEN 'rooftop'
      WHEN said.kind = '지상' OR said.number <> '' THEN 'above_ground'
    END AS said_kind,
    nullif(try_cast(said.number AS INTEGER), 0) AS said_number
  FROM named
),
-- 이름과 번호가 다른 층을 말하면 번호를 비우고 이름만 적힌 대로 낸다: 건물의 층수와 견주면 이름이 맞는 줄이 6,638, 번호가 맞는 줄이 2,823이다.
weighed AS (
  SELECT
    *,
    coalesce(said_kind <> floor_kind OR said_number <> floor_number, FALSE) AS is_disputed,
    CASE WHEN NOT is_disputed THEN coalesce(floor_number, said_number) END AS number
  FROM read
)
SELECT
  titles.pnu,
  mgm_bldrgst_pk AS register_pk,
  floor_row_id,
  floor_kind,
  number AS floor_number,
  CASE floor_kind WHEN 'above_ground' THEN number WHEN 'basement' THEN -number END AS floor_index,
  CASE WHEN NOT is_disputed THEN floor_label(floor_kind, number) END AS floor_label,
  floor_name,
  is_disputed,
  usage_name_raw,
  area_m2
FROM weighed JOIN titles USING (mgm_bldrgst_pk)
