-- The numbers no place has ever held, though an official register names them: one row a number.
--
-- Inputs: {gold.place_id_bridge__current}, every code a place has held; {silver.land_forest_ledger__current},
-- the numbers of the land and forest ledger today; {silver.building_register_title__current} and
-- {silver.building_register_unit__current}, the numbers the building registers name.
-- Output: number_without_place(pnu, reason, has_building). reason is 'not_on_map' for a number the ledger
-- holds and no edition of the parcel map has drawn, 'not_in_ledger' for one a building register names and
-- the ledger does not hold.
CREATE OR REPLACE TEMP TABLE placed AS
SELECT DISTINCT code AS pnu FROM {gold.place_id_bridge__current} WHERE unit = 'parcel';

CREATE OR REPLACE TEMP TABLE on_ledger AS
SELECT DISTINCT l.pnu FROM {silver.land_forest_ledger__current} l ANTI JOIN placed USING (pnu);

CREATE OR REPLACE TEMP TABLE with_building AS
SELECT DISTINCT r.pnu FROM (
  SELECT pnu FROM {silver.building_register_title__current}
  UNION ALL SELECT pnu FROM {silver.building_register_unit__current}) r
ANTI JOIN placed USING (pnu)
WHERE nullif(r.pnu, '') IS NOT NULL;

CREATE OR REPLACE TEMP TABLE number_without_place AS
SELECT pnu, CASE WHEN l.held THEN 'not_on_map' ELSE 'not_in_ledger' END AS reason,
       coalesce(b.held, FALSE) AS has_building
FROM (SELECT pnu, TRUE AS held FROM on_ledger) l
FULL JOIN (SELECT pnu, TRUE AS held FROM with_building) b USING (pnu);
