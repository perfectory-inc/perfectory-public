-- The geometry step's cut for one edition pair (rules v3, root ADR-0113 2026-12-09 addendum), from the
-- labels of all its groups (`geometry_calibration`, each group's `labels.sql`). Parameter: {precision},
-- the share of geometry links the official links must find right (coordinator D1).
--
-- The cut is the smallest share of an old parcel a later parcel covers at which the pairs at or above it
-- are right at least {precision} of the time, over at least 3 / (1 - {precision}) right pairs (the rule
-- of three: with fewer, an error rate of 1 - {precision} cannot be told from none). With no such share
-- the pair is too small to calibrate, and geometry only proposes (needs_review).
WITH ranked AS (
  SELECT cover,
         sum(CASE WHEN is_right THEN 1 ELSE 0 END) OVER w AS right_pairs,
         count(*) OVER w AS pairs
  FROM geometry_calibration
  WINDOW w AS (ORDER BY cover DESC RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW)
), cut AS (
  SELECT min(cover) AS cut FROM ranked
  WHERE right_pairs >= pairs * {precision} AND right_pairs >= ceil(3 / (1 - {precision}))
)
SELECT cut.cut,
       (SELECT count(DISTINCT old_pnu) FROM geometry_calibration) AS labelled,
       (SELECT count(*) FILTER (WHERE is_right) * 1.0 / nullif(count(*), 0)
        FROM geometry_calibration WHERE cover >= cut.cut) AS precision,
       (SELECT count(DISTINCT old_pnu) FILTER (WHERE is_right AND cover >= cut.cut) * 1.0
               / nullif(count(DISTINCT old_pnu) FILTER (WHERE is_right), 0)
        FROM geometry_calibration) AS recall
FROM cut;
