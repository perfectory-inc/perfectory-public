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

-- The staff members' subjects by class, counts only, before anything (a refusal below still leaves them in the log).
DO $classes$
DECLARE
    classes record;
BEGIN
    SELECT count(*) FILTER (WHERE zitadel_subject = '') AS empty,
           count(*) FILTER (WHERE zitadel_subject = 'null') AS null_text,
           count(*) FILTER (WHERE zitadel_subject = '<nil>') AS nil_text,
           count(*) FILTER (WHERE zitadel_subject ~ '^[0-9]{6,32}$') AS user_id,
           count(*) FILTER (WHERE zitadel_subject = current_setting('identity_ledger.owner_subject')) AS owner_linked,
           count(*) AS total
      INTO classes FROM identity.staff;
    RAISE NOTICE 'identity-ledger: staff subjects empty=% null=% nil=% user_id=% other=% owner_linked=%',
        classes.empty, classes.null_text, classes.nil_text, classes.user_id,
        classes.total - classes.empty - classes.null_text - classes.nil_text - classes.user_id, classes.owner_linked;
END
$classes$;

-- The owner's subject is a Zitadel user id (decimal). The configuration's output once took one() of no users, a JSON
-- null, which ECS renders through a secret's JSON key as the text `<nil>` (amazon-ecs-agent agent/asm/asm.go,
-- fmt.Sprintf("%v")): the 2026-12-10 01:05Z restore linked the staff member to it and its check passed. Anything but
-- a user id is refused.
DO $subject$
BEGIN
    IF current_setting('identity_ledger.owner_subject') !~ '^[0-9]{6,32}$' THEN
        RAISE EXCEPTION 'identity-ledger: the configuration''s results name no owner subject (a Zitadel user id)';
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
-- A staff member linked to no user (a subject that is not a Zitadel user id: the 01:05Z restore's `<nil>`) takes the
-- owner's subject, as the restore links it: the link is the staff row's versioned zitadel_subject, which keeps no
-- history, so the same statement appends the change to the outbox (identity.staff.subject_relinked.v1, the previous
-- subject by class only). One linked to another user id is left alone and fails the check below.
WITH corrected AS (
    UPDATE identity.staff AS staff
       SET zitadel_subject = current_setting('identity_ledger.owner_subject'),
           updated_at = now(),
           version = staff.version + 1
      FROM identity.staff AS previous
     WHERE previous.id = staff.id
       AND previous.zitadel_subject !~ '^[0-9]{6,32}$'
    RETURNING staff.id, previous.zitadel_subject AS previous_subject, staff.zitadel_subject, staff.updated_at
), recorded AS (
    INSERT INTO identity.outbox_event (event_id, type, payload, occurred_at)
    SELECT gen_random_uuid(), 'identity.staff.subject_relinked.v1',
           jsonb_build_object(
               'type', 'identity.staff.subject_relinked.v1',
               'schema_version', 1,
               'staff_id', corrected.id,
               'previous_subject_class', CASE corrected.previous_subject
                   WHEN '' THEN 'empty' WHEN 'null' THEN 'null' WHEN '<nil>' THEN 'nil' ELSE 'other' END,
               'zitadel_subject', corrected.zitadel_subject,
               'relinked_at', corrected.updated_at,
               'reason', 'ledger_move_correction'),
           corrected.updated_at
      FROM corrected
    RETURNING payload ->> 'staff_id' AS staff_id
)
SELECT 'identity-ledger: corrected staff ' || staff_id || ' to the owner''s subject; appended identity.staff.subject_relinked.v1'
       AS corrected
  FROM recorded;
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
        -- The export's rows: the correction's own outbox events are not the export's.
        EXECUTE format('SELECT count(*) FROM identity.%I', ledger_table)
            || CASE WHEN ledger_table = 'outbox_event' THEN ' WHERE type <> ''identity.staff.subject_relinked.v1''' ELSE '' END
            INTO held;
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
