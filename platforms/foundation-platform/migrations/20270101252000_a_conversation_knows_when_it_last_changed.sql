-- When a conversation last rang (20270101240000): a screen that was cut off is told whether any of its reader's changed
-- since, instead of reading everything again.
ALTER TABLE member.conversation ADD COLUMN rung_at timestamptz NOT NULL DEFAULT now();
CREATE INDEX conversation_rung ON member.conversation (rung_at);

CREATE FUNCTION member.conversation_is_rung() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.rung_at := now();
    RETURN NEW;
END
$$;
CREATE TRIGGER conversation_is_rung BEFORE UPDATE ON member.conversation
    FOR EACH ROW WHEN (OLD IS DISTINCT FROM NEW) EXECUTE FUNCTION member.conversation_is_rung();

-- What a ring says: whose conversation it is and when, never what was written.
CREATE FUNCTION member.rung(c member.conversation) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'conversation_id', c.conversation_id,
        'rung_at', c.rung_at,
        'members', array_remove(ARRAY[
            CASE WHEN c.seeker_organization_id IS NULL THEN c.seeker_member_id END, c.holder_member_id], NULL),
        'organizations', array_remove(ARRAY[
            CASE WHEN c.for_request_id IS NULL THEN c.seeker_organization_id END,
            CASE WHEN c.request_id IS NULL THEN c.holder_organization_id END], NULL),
        'staff_of', CASE WHEN c.for_request_id IS NULL THEN c.holder_organization_id ELSE c.seeker_organization_id END)::text
$$;

CREATE OR REPLACE FUNCTION member.ring_conversation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('member_conversation', member.rung(NEW));
    RETURN NULL;
END
$$;

-- These two changed nothing of the conversation itself; now it rings by the one way there is.
CREATE OR REPLACE FUNCTION member.ring_refused_brokerage() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE member.conversation SET rung_at = now()
     WHERE for_request_id IS NOT NULL
       AND holder_organization_id = NEW.organization_id AND seeker_organization_id = NEW.brokerage_id;
    RETURN NULL;
END
$$;
CREATE OR REPLACE FUNCTION member.ring_message_taken_back() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE member.conversation SET rung_at = now() WHERE conversation_id = NEW.conversation_id;
    RETURN NULL;
END
$$;
-- squawk-ignore ban-drop-function -- the functions above alone called it
DROP FUNCTION member.ring(member.conversation);
