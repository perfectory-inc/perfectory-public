-- A ring says when a side read and nothing else changed (20270101252000), so that staff's screens do not ask for messages
-- there are none of.
CREATE OR REPLACE FUNCTION member.ring_conversation() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    marks CONSTANT text[] := ARRAY['seeker_read', 'holder_read', 'rung_at'];
    by_seeker CONSTANT boolean := OLD.seeker_read <> NEW.seeker_read;
    rung jsonb := member.rung(NEW)::jsonb;
BEGIN
    IF by_seeker <> (OLD.holder_read <> NEW.holder_read) AND to_jsonb(OLD) - marks = to_jsonb(NEW) - marks THEN
        rung := rung || jsonb_build_object('read', jsonb_build_object(
            'by_staff', by_seeker = (NEW.for_request_id IS NOT NULL),
            'number', CASE WHEN by_seeker THEN NEW.seeker_read ELSE NEW.holder_read END));
    END IF;
    PERFORM pg_notify('member_conversation', rung::text);
    RETURN NULL;
END
$$;
