-- The Postgres copy of the industrial complexes, the pointers to their profiles, and the ids retired when a complex got
-- one id. Every screen reads the published documents (serving/industrial_complex/), which are built from
-- gold.industrial_complex_profile, and the lakehouse makes the copy and the pointers again.
-- A retired id was written only in tables that are gone, so its map answers nobody. No CASCADE.

LOCK TABLE catalog.industrial_complex_gold_pointer,
    catalog.industrial_complex_retired_id,
    catalog.industrial_complex
    IN ACCESS EXCLUSIVE MODE;

-- squawk-ignore ban-drop-table
DROP TABLE catalog.industrial_complex_gold_pointer;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.industrial_complex_retired_id;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.industrial_complex;

-- Only the check of the table dropped above called it.
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.industrial_complex_id_for(text);
