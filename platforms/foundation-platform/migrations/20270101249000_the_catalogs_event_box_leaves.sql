-- The catalog's event box had no receiver (its writers went in the release before): each fact it held stands in a table
-- of its own. A replaced Bronze object is the one kind that could be here alone, from before its rows were kept
-- (catalog.bronze_object_version): one found here alone stops the drop.
SET LOCAL lock_timeout = '5s';

DO $$
DECLARE
    only_here bigint;
BEGIN
    SELECT count(*) INTO only_here
    FROM catalog.outbox_event AS box
    WHERE box.payload ? 'displaced_object_key'
      AND NOT EXISTS (SELECT 1 FROM catalog.bronze_object_version AS version
                      WHERE version.prior_row ->> 'object_key' = box.payload ->> 'displaced_object_key');
    IF only_here > 0 THEN
        RAISE EXCEPTION 'catalog.outbox_event holds % replaced Bronze objects no other table names', only_here;
    END IF;
END $$;

-- No release reads or writes any of these since the one before.
-- squawk-ignore ban-drop-column
ALTER TABLE catalog.catalog_mutation_idempotency DROP COLUMN outbox_event_id;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.outbox_quarantine;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.outbox_event;
