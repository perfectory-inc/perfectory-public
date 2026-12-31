-- 땅마다 하나: 공고 안에 물건, 물건 안에 회차를 일찍 마감하는 것부터 모두.
WITH items AS (
  SELECT
    place_id,
    onbid_pbanc_no,
    cltr_mng_no,
    min(bid_ends_at) AS first_end,
    struct_insert(any_value(item), rounds := list(round ORDER BY bid_ends_at, pbct_cdtn_no)) AS item,
    any_value(announcement) AS announcement,
    any_value(disagrees) AS disagrees
  FROM rounds
  GROUP BY ALL
),
announcements AS (
  SELECT
    place_id,
    onbid_pbanc_no,
    min(first_end) AS soonest,
    struct_insert(any_value(announcement), items := list(item ORDER BY first_end, cltr_mng_no)) AS announcement,
    any_value(disagrees) AS disagrees
  FROM items
  GROUP BY ALL
)
SELECT
  place_id,
  CAST(homes_hidden(personal_numbers_hidden(CAST(
    to_json(list(announcement ORDER BY soonest, onbid_pbanc_no NULLS LAST)) AS VARCHAR))) AS JSON) AS announcements,
  flatten(list(disagrees)) AS disagrees
FROM announcements
GROUP BY place_id
