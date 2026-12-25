-- Each change of a conversation rings the screens its sides have open: whose conversation it is, never what was written.
-- It is heard only once the change is committed. Whose it is, is as in member.conversation_side; `staff_of` is the
-- organization whose staff read it.
CREATE FUNCTION member.ring(c member.conversation) RETURNS void LANGUAGE sql AS $$
    SELECT pg_notify('member_conversation', jsonb_build_object(
        'conversation_id', c.conversation_id,
        'members', array_remove(ARRAY[
            CASE WHEN c.seeker_organization_id IS NULL THEN c.seeker_member_id END, c.holder_member_id], NULL),
        'organizations', array_remove(ARRAY[
            CASE WHEN c.for_request_id IS NULL THEN c.seeker_organization_id END,
            CASE WHEN c.request_id IS NULL THEN c.holder_organization_id END], NULL),
        'staff_of', CASE WHEN c.for_request_id IS NULL THEN c.holder_organization_id ELSE c.seeker_organization_id END)::text)
$$;

CREATE FUNCTION member.ring_conversation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM member.ring(NEW);
    RETURN NULL;
END
$$;
-- One just begun is changed by its first message.
CREATE TRIGGER conversation_rings AFTER UPDATE ON member.conversation
    FOR EACH ROW WHEN (OLD IS DISTINCT FROM NEW) EXECUTE FUNCTION member.ring_conversation();

-- What a business says of a brokerage blocks all that brokerage wrote to it for buyers, or opens them again.
CREATE FUNCTION member.ring_refused_brokerage() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM member.ring(c) FROM member.conversation c
      WHERE c.for_request_id IS NOT NULL
        AND c.holder_organization_id = NEW.organization_id AND c.seeker_organization_id = NEW.brokerage_id;
    RETURN NULL;
END
$$;
CREATE TRIGGER brokerage_refusal_rings AFTER INSERT ON member.brokerage_refusal
    FOR EACH ROW EXECUTE FUNCTION member.ring_refused_brokerage();

-- A message taken back changes nothing of the conversation itself.
CREATE FUNCTION member.ring_message_taken_back() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM member.ring(c) FROM member.conversation c WHERE c.conversation_id = NEW.conversation_id;
    RETURN NULL;
END
$$;
CREATE TRIGGER message_taken_back_rings AFTER UPDATE OF unsent_at ON member.conversation_message
    FOR EACH ROW EXECUTE FUNCTION member.ring_message_taken_back();
