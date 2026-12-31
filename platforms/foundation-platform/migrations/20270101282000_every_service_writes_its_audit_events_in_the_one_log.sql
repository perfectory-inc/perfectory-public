-- The member and the listing service write each audit event in the one log, audit.event, in the transaction of what they
-- did, through the door every other writer uses (audit.append): they write there and read, change and remove nothing. A
-- row says which request it was written in, the number of the service's log line and of the edge.
--
-- Their own tables and doors (listing.audit_event, member.audit_event) stay for the release that still writes there; the
-- importer takes in what it adds until a later migration drops them.
SET LOCAL lock_timeout = '10s';

ALTER TABLE audit.event ADD COLUMN request_id text
    CONSTRAINT event_request_id_is_a_number CHECK (request_id ~ '^[A-Za-z0-9_=-]{1,64}$');

-- Staff are named by one number everywhere, the one they sign in as (actor_subject). Rows written before name some by the
-- account number of the time (actor_staff_id), and those stay as they are.
-- squawk-ignore ban-drop-constraint
ALTER TABLE audit.event DROP CONSTRAINT event_staff_actor_names_the_account;
ALTER TABLE audit.event ADD CONSTRAINT event_staff_actor_names_the_account CHECK (
    CASE WHEN actor_kind = 'staff' THEN actor_staff_id IS NOT NULL OR actor_subject IS NOT NULL
         ELSE actor_staff_id IS NULL END) NOT VALID;

-- A row without the number is the bytes it was: every digest made before still verifies.
CREATE OR REPLACE FUNCTION audit.canon(e audit.event) RETURNS text
LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT (jsonb_build_object(
        'seq', e.seq,
        'txid', e.txid::text,
        'event_id', e.event_id,
        'occurred_at', audit.canon_time(e.occurred_at),
        'recorded_at', audit.canon_time(e.recorded_at),
        'source', e.source,
        'source_event_id', e.source_event_id,
        'action', e.action,
        'operation', e.operation,
        'actor_kind', e.actor_kind,
        'actor_staff_id', e.actor_staff_id,
        'actor_subject', e.actor_subject,
        'actor_external', e.actor_external,
        'actor_verified', e.actor_verified,
        'on_behalf_of', e.on_behalf_of,
        'object_type', e.object_type,
        'object_id', e.object_id,
        'before', e.before,
        'after', e.after,
        'reason', e.reason,
        'applied_via_kind', e.applied_via_kind,
        'applied_via_ref', e.applied_via_ref,
        'result', e.result,
        'error', e.error,
        'change_id', e.change_id
    ) || CASE WHEN e.request_id IS NULL THEN '{}'::jsonb ELSE jsonb_build_object('request_id', e.request_id) END)::text
$$;

-- squawk-ignore ban-drop-function -- both are made again below, in the same transaction, and every call reads as before
DROP FUNCTION audit.append(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean, text, text, text,
    jsonb, jsonb, text, text, text, text, text, uuid);
-- squawk-ignore ban-drop-function -- as above
DROP FUNCTION audit.record(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean, text, text, text,
    jsonb, jsonb, text, text, text, text, text, uuid);

CREATE FUNCTION audit.record(
    p_event_id uuid, p_occurred_at timestamptz, p_source text, p_source_event_id text,
    p_action text, p_operation text, p_actor_kind text, p_actor_staff_id uuid, p_actor_subject text,
    p_actor_external text, p_actor_verified boolean, p_on_behalf_of text, p_object_type text,
    p_object_id text, p_before jsonb, p_after jsonb, p_reason text, p_applied_via_kind text,
    p_applied_via_ref text, p_result text, p_error text, p_change_id uuid, p_request_id text DEFAULT NULL
) RETURNS bigint
LANGUAGE plpgsql SET search_path = audit, pg_temp AS $$
DECLARE
    new_seq bigint;
BEGIN
    INSERT INTO audit.event (
        event_id, occurred_at, recorded_at, source, source_event_id, action, operation, actor_kind,
        actor_staff_id, actor_subject, actor_external, actor_verified, on_behalf_of, object_type,
        object_id, before, after, reason, applied_via_kind, applied_via_ref, result, error, change_id, request_id)
    VALUES (
        p_event_id, p_occurred_at, clock_timestamp(), p_source, p_source_event_id, p_action, p_operation,
        p_actor_kind, p_actor_staff_id, p_actor_subject, p_actor_external, p_actor_verified,
        p_on_behalf_of, p_object_type, p_object_id, p_before, p_after, p_reason, p_applied_via_kind,
        p_applied_via_ref, p_result, p_error, p_change_id, p_request_id)
    ON CONFLICT (source, source_event_id) DO NOTHING
    RETURNING seq INTO new_seq;
    RETURN new_seq;
END;
$$;

-- The door every application role writes through. The source is the caller's only if its role is
-- listed as that source's writer, and the actor counts as verified only if that source verifies it.
CREATE FUNCTION audit.append(
    p_event_id uuid, p_occurred_at timestamptz, p_source text, p_source_event_id text,
    p_action text, p_operation text, p_actor_kind text, p_actor_staff_id uuid, p_actor_subject text,
    p_actor_external text, p_actor_verified boolean, p_on_behalf_of text, p_object_type text,
    p_object_id text, p_before jsonb, p_after jsonb, p_reason text, p_applied_via_kind text,
    p_applied_via_ref text, p_result text, p_error text, p_change_id uuid, p_request_id text DEFAULT NULL
) RETURNS bigint
LANGUAGE plpgsql SECURITY DEFINER SET search_path = audit, pg_temp AS $$
DECLARE
    verifies boolean;
BEGIN
    SELECT verifies_actor INTO verifies FROM audit.source
     WHERE source = p_source AND writer_role = session_user;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'role % may not write audit source %', session_user, p_source
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN audit.record(
        p_event_id, p_occurred_at, p_source, p_source_event_id, p_action, p_operation, p_actor_kind,
        p_actor_staff_id, p_actor_subject, p_actor_external, p_actor_verified AND verifies, p_on_behalf_of,
        p_object_type, p_object_id, p_before, p_after, p_reason, p_applied_via_kind, p_applied_via_ref,
        p_result, p_error, p_change_id, p_request_id);
END;
$$;

REVOKE ALL ON FUNCTION audit.record(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
    text, text, text, jsonb, jsonb, text, text, text, text, text, uuid, text) FROM PUBLIC;
REVOKE ALL ON FUNCTION audit.append(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean,
    text, text, text, jsonb, jsonb, text, text, text, text, text, uuid, text) FROM PUBLIC;

-- What the member service asks of its own events is answered by two questions, as it reads no row of the log.

-- Each look of a staff member asks whom they saw in the last day (foundation-member-api staff.rs).
CREATE INDEX event_staff_saw_idx ON audit.event (actor_subject, occurred_at) WHERE source = 'member' AND action LIKE 'staff.%';

-- How many members a staff member opened within an hour and saw within a day, and whether that was told already.
CREATE FUNCTION member.seen_by_staff(p_actor text, OUT opened bigint, OUT seen bigint, OUT told_hour boolean, OUT told_day boolean)
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, pg_temp AS $$
    WITH look AS MATERIALIZED (
        SELECT occurred_at, action, after FROM audit.event
         WHERE source = 'member' AND action LIKE 'staff.%' AND actor_subject IN (p_actor, 'staff:' || p_actor)
           AND occurred_at > now() - interval '1 day'
    ), saw AS (
        SELECT look.occurred_at, look.action, whom.member_id FROM look CROSS JOIN LATERAL (
            SELECT look.after ->> 'member_id' AS member_id
            UNION ALL SELECT jsonb_array_elements_text(look.after -> 'member_ids')
        ) whom WHERE whom.member_id IS NOT NULL
    )
    SELECT count(DISTINCT member_id) FILTER (WHERE occurred_at > now() - interval '1 hour'
               AND action NOT IN ('staff.documents_read', 'staff.conversation_list')),
           count(DISTINCT member_id),
           EXISTS (SELECT FROM look WHERE action = 'staff.saw_many' AND after ->> 'within' = 'hour'
                   AND occurred_at > now() - interval '1 hour'),
           EXISTS (SELECT FROM look WHERE action = 'staff.saw_many' AND after ->> 'within' = 'day')
      FROM saw
$$;
REVOKE ALL ON FUNCTION member.seen_by_staff(text) FROM PUBLIC;

-- When the member service itself set a member's password, since `p_since`.
CREATE FUNCTION member.passwords_set(p_since timestamptz) RETURNS TABLE (zitadel_sub text, set_at timestamptz)
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, pg_temp AS $$
    SELECT m.zitadel_sub, e.occurred_at
      FROM audit.event e JOIN member.member m ON m.member_id::text = e.object_id
     WHERE e.source = 'member' AND e.action = 'member.sign_in_set' AND e.after -> 'attributes' @> '"password"'
       AND e.occurred_at >= p_since
$$;
REVOKE ALL ON FUNCTION member.passwords_set(timestamptz) FROM PUBLIC;

-- What the release before this one wrote to its own tables goes into the log without what a person wrote in it: those words
-- are on the rows they were written of. The member service named its staff 'staff:<number>'.
CREATE OR REPLACE FUNCTION audit.chain_service_events(p_limit integer) RETURNS TABLE (taken bigint, appended bigint)
LANGUAGE sql SECURITY DEFINER SET search_path = audit, pg_temp AS $$
    WITH l AS (
        UPDATE listing.audit_event SET chained_at = now()
         WHERE event_id IN (SELECT event_id FROM listing.audit_event WHERE chained_at IS NULL
                             ORDER BY occurred_at, event_id LIMIT p_limit FOR UPDATE)
        RETURNING *),
    m AS (
        UPDATE member.audit_event SET chained_at = now()
         WHERE event_id IN (SELECT event_id FROM member.audit_event WHERE chained_at IS NULL
                             ORDER BY occurred_at, event_id LIMIT p_limit FOR UPDATE)
        RETURNING *),
    due AS (SELECT * FROM l UNION ALL SELECT * FROM m)
    SELECT count(*), count(audit.record(
        d.event_id, d.occurred_at, d.source, d.source_event_id, d.action, d.operation,
        CASE WHEN d.actor_subject LIKE 'staff:%' THEN 'staff' ELSE d.actor_kind END, d.actor_staff_id,
        regexp_replace(d.actor_subject, '^staff:', ''), d.actor_external,
        d.actor_verified AND EXISTS (SELECT FROM audit.source s WHERE s.source = d.source AND s.verifies_actor),
        d.on_behalf_of, d.object_type, d.object_id, d.before, d.after - ARRAY['note', 'rejection_reason', 'correction'],
        NULL, d.applied_via_kind, d.applied_via_ref, d.result, d.error, d.change_id))
    FROM due d
$$;

-- And what it wrote so far is there before anyone asks the log.
SELECT audit.chain_service_events(2147483647);

-- The new services, and who else writes, may run before the grants are given again.
DO $$
DECLARE
    writer text;
BEGIN
    FOR writer IN SELECT DISTINCT s.writer_role FROM audit.source s JOIN pg_roles r ON r.rolname = s.writer_role LOOP
        EXECUTE format('GRANT USAGE ON SCHEMA audit TO %I', writer);
        EXECUTE format('GRANT EXECUTE ON FUNCTION audit.append(uuid, timestamptz, text, text, text, text, text, uuid, text, '
            'text, boolean, text, text, text, jsonb, jsonb, text, text, text, text, text, uuid, text) TO %I', writer);
    END LOOP;
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'foundation_member') THEN
        GRANT EXECUTE ON FUNCTION member.seen_by_staff(text), member.passwords_set(timestamptz) TO foundation_member;
    END IF;
END
$$;
