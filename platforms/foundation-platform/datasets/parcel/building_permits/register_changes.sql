-- 대장이 다시 적힌 건물마다, 앞에 적힌 것과 달라진 칸. 한쪽이 빈 칸은 바뀐 것인지 알 수 없어 견주지 않는다.
WITH rewritten AS (
  -- 표에는 달마다 바뀐 대장만 쌓인다. 처음 받은 달 뒤에 적힌 적이 없는 대장은 견줄 것이 없다.
  SELECT DISTINCT mgm_bldrgst_pk FROM titles WHERE valid_from_utc > (SELECT min(valid_from_utc) FROM titles)
),
monthly AS (
  -- 한 달을 두 번 받았으면 나중에 받은 것이다.
  SELECT
    mgm_bldrgst_pk AS register_pk,
    valid_from_utc AS month,
    pnu,
    stated_floor_area(
      floor_area_m2, building_area_m2, coalesce(ground_floor_count, 0) + coalesce(basement_floor_count, 0)
    ) AS floor_area_m2,
    nullif(trim(purpose_name_raw), '') AS purpose_name,
    nullif(trim(structure_name_raw), '') AS structure_name,
    nullif(ground_floor_count, 0) AS stories,
    basement_floor_count AS below_ground_floors
  FROM titles SEMI JOIN rewritten USING (mgm_bldrgst_pk)
  QUALIFY row_number() OVER (PARTITION BY mgm_bldrgst_pk, valid_from_utc ORDER BY ingested_at_utc DESC) = 1
    AND row_state IS DISTINCT FROM 'removed'
),
beside AS (
  SELECT
    register_pk,
    month,
    last_value(pnu) OVER (
      PARTITION BY register_pk ORDER BY month ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING
    ) AS pnu,
    floor_area_m2,
    {
      'floor_area_m2': floor_area_m2,
      'purpose_name': purpose_name,
      'structure_name': structure_name,
      'stories': stories,
      'below_ground_floors': below_ground_floors
    } AS said,
    {
      'floor_area_m2': lag(floor_area_m2 IGNORE NULLS) OVER earlier,
      'purpose_name': lag(purpose_name IGNORE NULLS) OVER earlier,
      'structure_name': lag(structure_name IGNORE NULLS) OVER earlier,
      'stories': lag(stories IGNORE NULLS) OVER earlier,
      'below_ground_floors': lag(below_ground_floors IGNORE NULLS) OVER earlier
    } AS was
  FROM monthly
  WINDOW earlier AS (PARTITION BY register_pk ORDER BY month)
),
changed AS (
  SELECT
    pnu,
    register_pk,
    strftime(make_timestamp(epoch_us(month)), '%Y-%m') AS changed_in,
    {
      'floor_area_m2': CASE WHEN abs(said.floor_area_m2 - was.floor_area_m2) > 0.05 THEN was.floor_area_m2 END,
      'purpose_name': CASE WHEN said.purpose_name <> was.purpose_name THEN was.purpose_name END,
      'structure_name': CASE WHEN said.structure_name <> was.structure_name THEN was.structure_name END,
      'stories': CASE WHEN said.stories <> was.stories THEN was.stories END,
      'below_ground_floors': CASE
        WHEN said.below_ground_floors <> was.below_ground_floors THEN was.below_ground_floors
      END
    } AS before,
    said,
    floor_area_m2
  FROM beside
)
SELECT
  pnu,
  register_pk,
  changed_in,
  before,
  {
    'floor_area_m2': CASE WHEN before.floor_area_m2 IS NOT NULL THEN said.floor_area_m2 END,
    'purpose_name': CASE WHEN before.purpose_name IS NOT NULL THEN said.purpose_name END,
    'structure_name': CASE WHEN before.structure_name IS NOT NULL THEN said.structure_name END,
    'stories': CASE WHEN before.stories IS NOT NULL THEN said.stories END,
    'below_ground_floors': CASE WHEN before.below_ground_floors IS NOT NULL THEN said.below_ground_floors END
  } AS after,
  floor_area_m2
FROM changed
WHERE before.floor_area_m2 IS NOT NULL
  OR before.purpose_name IS NOT NULL
  OR before.structure_name IS NOT NULL
  OR before.stories IS NOT NULL
  OR before.below_ground_floors IS NOT NULL
