-- Each deal at the parcel its address names: the address's number (`deals.pnu`) looked up among every number a parcel
-- standing today has had.
--
-- `deals` (deals.sql); `place_numbers` (`gold.place_number`: `place_door`).
--
-- `named` keeps the number the address names and `place_id` is the parcel's, or NULL.
CREATE OR REPLACE TABLE resolved AS
SELECT d.* EXCLUDE (pnu), d.pnu AS named, n.place_id,
       CASE WHEN n.place_id IS NULL THEN 'unresolved' ELSE 'code_exact' END AS place_identity_grade
FROM deals d LEFT JOIN place_numbers n ON n.pnu = d.pnu;
