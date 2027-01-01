-- 땅마다 소유 하나: 소유구분마다 몇 명인지, 모두 몇 명인지, 가장 새로 바뀐 날과 그 까닭.
WITH owner AS (
  -- 집합건물 일련번호가 비었거나 0뿐이면 땅의 소유자이고, 아니면 호의 소유자다. 원천에 여러 번 나온 줄은 그 수만큼의 사람이다.
  SELECT
    place_id,
    coalesce(regexp_matches(collective_building_serial_no, '^0*$'), true) AS of_land,
    ownership_kind_name(ownership_kind_code, ownership_kind_name) AS name,
    coalesce(source_row_count, 1)::BIGINT AS people,
    ownership_changed_on,
    day_of(ownership_changed_on) AS changed_on,
    -- 빈 까닭은 같은 날의 적힌 까닭에 진다. NULL 이면 이긴다.
    CASE WHEN changed_on IS NOT NULL THEN
      {'changed_on': changed_on, 'reason': coalesce(ownership_change_reason, '')}
    END AS change
  FROM owners
),
kind AS (
  SELECT place_id, of_land, name, sum(people)::BIGINT AS people, max(change) AS change FROM owner GROUP BY ALL
),
side AS (
  SELECT
    place_id,
    of_land,
    list({'name': name, 'count': people} ORDER BY people DESC, name NULLS FIRST) AS kinds,
    sum(people)::BIGINT AS total,
    max(change) AS change
  FROM kind
  GROUP BY ALL
),
land AS (FROM side WHERE of_land),
units AS (FROM side WHERE NOT of_land),
owned AS (
  SELECT
    place_id,
    coalesce(land.kinds, []) AS owner_kinds,
    coalesce(land.total, 0) AS owner_total,
    -- 땅의 소유자가 없는 집합건물은 호의 소유자에서 본다.
    CASE WHEN land.place_id IS NULL THEN units.change ELSE land.change END AS change,
    coalesce(units.kinds, []) AS unit_owner_kinds,
    coalesce(units.total, 0) AS unit_owner_total
  FROM land FULL JOIN units USING (place_id)
),
ledger AS (
  -- 대장의 공유인 수는 대표 한 사람을 뺀 수다.
  SELECT place_id, any_value(said) AS said, count(DISTINCT said) AS sayings
  FROM (
    SELECT
      place_id,
      {'name': ownership_kind_name(ownership_kind_code, ownership_kind_name), 'count': co_owner_count::BIGINT + 1} AS said
    FROM ledgers
    WHERE ownership_kind_name IS NOT NULL AND co_owner_count IS NOT NULL
  ) ANTI JOIN owners USING (place_id)
  GROUP BY place_id
)
SELECT
  place_id,
  owner_kinds,
  owner_total,
  CASE WHEN change IS NOT NULL THEN
    {'changed_on': change.changed_on, 'reason': nullif(change.reason, '')}
  END AS latest_change,
  unit_owner_kinds,
  unit_owner_total,
  false AS other_source,
  unread
FROM owned
LEFT JOIN (
  SELECT place_id, list(if_unread('latest_change.changed_on', ownership_changed_on, changed_on)) AS unread
  FROM owner
  WHERE changed_on IS NULL
  GROUP BY place_id
) USING (place_id)
UNION ALL BY NAME
SELECT
  place_id,
  [said] AS owner_kinds,
  said.count AS owner_total,
  [] AS unit_owner_kinds,
  0 AS unit_owner_total,
  true AS other_source
FROM ledger
WHERE sayings = 1
UNION ALL BY NAME
-- 한 땅의 줄들이 서로 다르게 말한다.
SELECT place_id, ['owner_kinds', 'owner_total'] AS disagrees FROM ledger WHERE sayings > 1
