-- One side of a conversation proposes when to meet, the other agrees, and either calls it off. Each of the three is a
-- message: the proposal's words are where to meet, and the other two say only what was done to it.
CREATE TABLE member.conversation_visit (
    -- The proposal's message.
    visit_id uuid PRIMARY KEY REFERENCES member.conversation_message (message_id) ON DELETE CASCADE,
    conversation_id uuid NOT NULL REFERENCES member.conversation (conversation_id) ON DELETE CASCADE,
    starts_at timestamptz NOT NULL,
    -- How it stands: 'changed' when another took its place.
    state text NOT NULL DEFAULT 'proposed' CHECK (state IN ('proposed', 'agreed', 'cancelled', 'changed')),
    agreed_at timestamptz,
    -- When both sides were reminded of it.
    told_day_at timestamptz,
    told_hour_at timestamptz,
    CONSTRAINT one_agreed_has_its_time CHECK (state <> 'agreed' OR agreed_at IS NOT NULL)
);
CREATE INDEX conversation_visit_conversation ON member.conversation_visit (conversation_id);
CREATE INDEX conversation_visit_agreed ON member.conversation_visit (starts_at) WHERE state = 'agreed';

-- squawk-ignore ban-drop-not-null -- no screen agrees to a visit, which has no words, until the release after this one
ALTER TABLE member.conversation_message ALTER COLUMN words DROP NOT NULL;
ALTER TABLE member.conversation_message
    ADD COLUMN visit_id uuid,
    ADD COLUMN visit_step text;
ALTER TABLE member.conversation_message
    ADD CONSTRAINT it_is_of_a_visit FOREIGN KEY (visit_id) REFERENCES member.conversation_visit (visit_id) ON DELETE CASCADE NOT VALID,
    ADD CONSTRAINT it_has_words_or_a_step CHECK (num_nonnulls(words, visit_step) = 1 AND (visit_id IS NULL) = (visit_step IS NULL)
        AND visit_step IN ('agreed', 'cancelled')) NOT VALID;
CREATE INDEX conversation_message_visit ON member.conversation_message (visit_id) WHERE visit_id IS NOT NULL;
