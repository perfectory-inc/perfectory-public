-- The identity ledger's restore into the AWS identity database (identity-ledger.tf; owner D2 2026-12-08, root ADR-0644
-- 2026-12-09 addendum). psql runs it as the identity migrator, which owns the tables, in one transaction
-- (--single-transaction, ON_ERROR_STOP), with `counts` (the export's rows per table, {table: rows}) and `owner_subject`
-- (the new Zitadel's owner, the identity config's results) set. /move/restore.sql is the export as pg_restore writes it.
--
-- An empty ledger takes the export: its rows as they were (ids, timestamps, the grant records' sequence), then the one
-- staff member is re-linked to the owner's new subject, and each principal gets its first record as the record
-- ledger's migration gives one (20261016130000, `baseline_backfill`). Either way the ledger must then hold what the
-- export counted, its staff member linked to the owner: a second run after a restore passes, anything else fails and
-- rolls back.

SELECT set_config('identity_ledger.counts', :'counts', true) IS NOT NULL AS configured,
       set_config('identity_ledger.owner_subject', :'owner_subject', true) IS NOT NULL AS subject_set \gset

-- The configuration's output takes one() of the owner's users, which is null when Zitadel has no such user; the staff
-- member would then be linked to an empty subject and the check below would pass for it.
DO $subject$
BEGIN
    IF coalesce(current_setting('identity_ledger.owner_subject'), '') IN ('', 'null') THEN
        RAISE EXCEPTION 'identity-ledger: the configuration''s results name no owner subject';
    END IF;
END
$subject$;

SELECT NOT EXISTS (SELECT 1 FROM identity.staff)
   AND NOT EXISTS (SELECT 1 FROM identity.staff_role)
   AND NOT EXISTS (SELECT 1 FROM identity.service_principal)
   AND NOT EXISTS (SELECT 1 FROM identity.service_capability_grant_record)
   AND NOT EXISTS (SELECT 1 FROM identity.outbox_event) AS empty \gset

\if :empty
\i /move/restore.sql

UPDATE identity.staff
   SET zitadel_subject = current_setting('identity_ledger.owner_subject'),
       updated_at = now(),
       version = version + 1
 WHERE zitadel_subject <> current_setting('identity_ledger.owner_subject')
RETURNING 'identity-ledger: re-linked staff ' || id || ' to the owner''s new subject' AS relinked;

INSERT INTO identity.service_principal_record
    (service_principal_id, zitadel_subject, display_name, recorded_at, source)
SELECT principal.id, principal.zitadel_subject, principal.display_name, principal.updated_at, 'baseline_backfill'
FROM identity.service_principal AS principal
WHERE NOT EXISTS (
    SELECT 1 FROM identity.service_principal_record AS record WHERE record.service_principal_id = principal.id
)
ORDER BY principal.updated_at, principal.id;
\else
\echo 'identity-ledger: the ledger already holds rows; checking they are the export, re-linked'
\endif

-- The export's script quiets notices (client_min_messages = warning); the counts below are the log's before and after.
SET client_min_messages = notice;

DO $verify$
DECLARE
    expected jsonb := current_setting('identity_ledger.counts')::jsonb;
    ledger_table text;
    held bigint;
BEGIN
    FOREACH ledger_table IN ARRAY ARRAY['staff', 'staff_role', 'service_principal', 'service_capability_grant_record',
                                        'outbox_event'] LOOP
        EXECUTE format('SELECT count(*) FROM identity.%I', ledger_table) INTO held;
        IF NOT expected ? ledger_table OR held <> (expected ->> ledger_table)::bigint THEN
            RAISE EXCEPTION 'identity-ledger: % holds % rows, the export counted %', ledger_table, held,
                coalesce(expected ->> ledger_table, 'none');
        END IF;
        RAISE NOTICE 'identity-ledger: % host=% aws=%', ledger_table, expected ->> ledger_table, held;
    END LOOP;
    IF (SELECT count(*) FROM identity.staff
        WHERE zitadel_subject = current_setting('identity_ledger.owner_subject')) <> 1 THEN
        RAISE EXCEPTION 'identity-ledger: the staff member is not linked to the owner''s subject';
    END IF;
END
$verify$;
