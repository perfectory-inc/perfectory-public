-- The door of staff keeps their looks under two actions, whatever the route: a list, whose names are seen and not opened,
-- and one thing.
SET LOCAL lock_timeout = '10s';

CREATE OR REPLACE FUNCTION member.seen_by_staff(p_actor text, OUT opened bigint, OUT seen bigint, OUT told_hour boolean, OUT told_day boolean)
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
    -- The last two are what the release before this one wrote of a list.
    SELECT count(DISTINCT member_id) FILTER (WHERE occurred_at > now() - interval '1 hour'
               AND action NOT IN ('staff.list', 'staff.documents_read', 'staff.conversation_list')),
           count(DISTINCT member_id),
           EXISTS (SELECT FROM look WHERE action = 'staff.saw_many' AND after ->> 'within' = 'hour'
                   AND occurred_at > now() - interval '1 hour'),
           EXISTS (SELECT FROM look WHERE action = 'staff.saw_many' AND after ->> 'within' = 'day')
      FROM saw
$$;
