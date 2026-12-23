-- 용도지역 코드마다 그 코드가 속한 큰 갈래: 부모를 따라 올라가 처음 만나는 갈래다. 만나지 못하는 코드는 빠진다.
WITH RECURSIVE anchors(code) AS (
  VALUES ('UQA100'), ('UQA200'), ('UQA300'), ('UQA400'), ('UQB001'), ('UQC001'), ('UQD001'),
    -- 도시지역 전체. 더 올라갈 곳이 없어 스스로가 갈래다.
    ('UQA001')
),
codes AS (
  SELECT ucode AS zone_code, nullif(nullif(trim(max(parent_ucode), ' '), ''), '000000') AS parent
  FROM source
  WHERE ucode IS NOT NULL
  GROUP BY ucode
),
walk AS (
  SELECT zone_code, zone_code AS reached, 1 AS step FROM codes
  UNION ALL
  -- 부모가 서로를 가리키는 코드에서 끝나지 않는 것을 16걸음에서 멈춘다.
  SELECT walk.zone_code, codes.parent, walk.step + 1
  FROM walk JOIN codes ON codes.zone_code = walk.reached
  WHERE codes.parent IS NOT NULL AND walk.step < 16 AND walk.reached NOT IN (SELECT code FROM anchors)
)
SELECT zone_code, reached AS anchor_code FROM walk WHERE reached IN (SELECT code FROM anchors)
