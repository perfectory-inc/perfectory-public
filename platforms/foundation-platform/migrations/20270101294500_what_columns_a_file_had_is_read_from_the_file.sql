-- The column lists the first collectors wrote beside each file they received. The collecting engine writes none, nothing
-- reads them, and each was counted from a Bronze file that is still where it was put.
-- This file counts first: one list newer than those collectors stops the deploy with how many, and nothing is dropped. No
-- CASCADE: an object this file did not foresee stops it too.

LOCK TABLE catalog.schema_profile IN ACCESS EXCLUSIVE MODE;

DO $$
DECLARE
    newer bigint;
BEGIN
    SELECT count(*) INTO newer FROM catalog.schema_profile WHERE profiled_at >= '2026-12-17 00:00:00+00';
    IF newer > 0 THEN
        RAISE EXCEPTION 'tables to drop are still written: schema_profile=%', newer;
    END IF;
END
$$;

-- squawk-ignore ban-drop-table
DROP TABLE catalog.schema_profile;
