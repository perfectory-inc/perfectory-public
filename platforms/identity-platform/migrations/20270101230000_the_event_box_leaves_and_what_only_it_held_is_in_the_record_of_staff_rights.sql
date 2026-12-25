-- The identity event box had no receiver and its writers went in the release before. Two kinds of fact stood in it alone:
-- a data role given (the role's own row goes when the role is taken) and a staff member's sign-in number linked again.
-- They go into the record of staff rights with the moment and the person they had, marked as recorded later; the audit
-- chain takes them at its end. Every other kind has its table.
SET LOCAL lock_timeout = '5s';

DO $$
DECLARE
    unknown text;
BEGIN
    SELECT string_agg(DISTINCT type, ', ') INTO unknown
    FROM identity.outbox_event
    WHERE type NOT IN (
        'identity.staff.role_assigned.v1', 'identity.staff.subject_relinked.v1', 'identity.staff.session_revoked.v1',
        'identity.staff.external_account_linked.v1', 'identity.staff.external_account_unlinked.v1',
        'identity.service_principal.capability_granted.v1', 'identity.service_principal.capability_revoked.v1');
    IF unknown IS NOT NULL THEN
        RAISE EXCEPTION 'identity.outbox_event holds kinds no other table keeps: %', unknown;
    END IF;
END $$;

INSERT INTO identity.audit_event
    (event_id, occurred_at, action, operation, actor_kind, actor_staff_id, object_type, object_id, after, result, change_id)
SELECT event_id, occurred_at, action, operation, actor_kind, actor_staff_id, object_type, payload ->> 'staff_id',
       told || jsonb_build_object('recorded_on', (now() AT TIME ZONE 'Asia/Seoul')::date,
                                  'recorded_from', 'identity.outbox_event'),
       'succeeded', event_id
FROM (
    SELECT event_id, occurred_at, payload, 'staff.data_role_given' AS action, 'create' AS operation,
           'staff' AS actor_kind, (payload ->> 'assigned_by')::uuid AS actor_staff_id, 'staff_data_role' AS object_type,
           jsonb_build_object('role', payload ->> 'role_code') AS told
    FROM identity.outbox_event WHERE type = 'identity.staff.role_assigned.v1'
    UNION ALL
    SELECT event_id, occurred_at, payload, 'staff.subject_relinked', 'modify', 'system', NULL, 'staff_subject',
           payload - ARRAY['type', 'schema_version', 'staff_id']
    FROM identity.outbox_event WHERE type = 'identity.staff.subject_relinked.v1'
) AS only_here;

-- squawk-ignore ban-drop-table -- the writers went in the release before
DROP TABLE identity.outbox_event;

-- The box's reader had a login of its own; finalize-identity.sql drops it once it holds nothing.
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_catalog.pg_roles WHERE rolname = 'identity_policy_worker') THEN
        REVOKE ALL ON SCHEMA identity FROM identity_policy_worker;
    END IF;
END $$;
