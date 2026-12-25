-- The record of a staff member's rights: who gave or took which, when and why. The rights themselves are Zitadel's
-- alone; this is what the console did there, as the platform's audit events are written (foundation-platform's
-- audit.event, whose checks these are). A person is a number here, never a name or an address.

CREATE TABLE identity.audit_event (
    event_id        uuid        CONSTRAINT identity_audit_event_pkey PRIMARY KEY,
    occurred_at     timestamptz NOT NULL DEFAULT clock_timestamp(),
    action          text        NOT NULL,
    operation       text        NOT NULL,
    actor_kind      text        NOT NULL,
    actor_staff_id  uuid,
    actor_subject   text,
    object_type     text        NOT NULL,
    object_id       text        NOT NULL,
    before          jsonb,
    after           jsonb,
    reason          text,
    result          text        NOT NULL,
    error           text,
    change_id       uuid        NOT NULL,
    CONSTRAINT identity_audit_event_action_check CHECK (action ~ '^[a-z_]+\.[a-z_]+$'),
    CONSTRAINT identity_audit_event_operation_check
        CHECK (operation IN ('create', 'modify', 'remove', 'execute', 'access')),
    CONSTRAINT identity_audit_event_actor_check
        CHECK (actor_kind IN ('staff', 'system') AND (actor_kind = 'staff') = (actor_staff_id IS NOT NULL)),
    CONSTRAINT identity_audit_event_object_check
        CHECK (object_type ~ '^[a-z_]+$' AND length(object_id) BETWEEN 1 AND 300),
    CONSTRAINT identity_audit_event_values_check
        CHECK (coalesce(jsonb_typeof(before), 'object') = 'object' AND coalesce(jsonb_typeof(after), 'object') = 'object'),
    CONSTRAINT identity_audit_event_reason_check
        CHECK (length(btrim(reason)) BETWEEN 1 AND 300 AND reason !~ '[[:cntrl:]]'),
    CONSTRAINT identity_audit_event_result_check CHECK (result IN ('requested', 'succeeded', 'failed')),
    CONSTRAINT identity_audit_event_error_check CHECK (length(error) BETWEEN 1 AND 1000)
);

CREATE INDEX identity_audit_event_object_idx ON identity.audit_event (object_type, object_id, occurred_at DESC);
CREATE INDEX identity_audit_event_action_idx ON identity.audit_event (action, occurred_at DESC);

CREATE FUNCTION identity.reject_audit_event_mutation()
RETURNS trigger
LANGUAGE plpgsql
SET search_path = pg_catalog, pg_temp
AS $function$
BEGIN
    RAISE EXCEPTION 'an audit event is appended once and never changed'
        USING ERRCODE = '42501';
END;
$function$;

-- Statement-level, so a rewrite is refused even when it matches no row.
CREATE TRIGGER audit_event_append_only
BEFORE UPDATE OR DELETE OR TRUNCATE ON identity.audit_event
FOR EACH STATEMENT EXECUTE FUNCTION identity.reject_audit_event_mutation();

REVOKE ALL ON identity.audit_event FROM PUBLIC;

-- The rights given before this table, as config/staff-grants.v1.json recorded them: asked for and approved by the owner.
INSERT INTO identity.audit_event
    (event_id, occurred_at, action, operation, actor_kind, actor_subject, object_type, object_id, after, reason, result, change_id)
SELECT id, given, 'staff.right_given', 'create', 'system', 'owner', 'staff_right', 'owner',
       jsonb_build_object('project', project, 'role', role, 'recorded_on', '2026-12-23', 'recorded_from', 'git history'),
       reason, 'succeeded', id
FROM (VALUES
    ('01940000-0000-7000-8000-000000000001'::uuid, '2026-12-10T00:00:00+09'::timestamptz, 'access', 'staff',
     '직원 콘솔에 들어온다'),
    ('01940000-0000-7000-8000-000000000002'::uuid, '2026-12-19T00:00:00+09'::timestamptz, 'platform', 'Admin',
     '매물과 신고를 심사하고 약관을 승인한다'),
    ('01940000-0000-7000-8000-000000000003'::uuid, '2026-12-20T00:00:00+09'::timestamptz, 'platform', 'BrokerVerifier',
     '중개사무소와 사업자의 서류를 확인한다')
) AS given_before (id, given, project, role, reason);
