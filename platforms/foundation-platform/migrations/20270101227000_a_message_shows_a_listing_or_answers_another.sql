-- A message may show a listing of whoever holds the conversation, by id alone as the conversation itself does, and may
-- answer another message of its conversation: when that one goes, it answers none.
ALTER TABLE member.conversation_message
    ADD COLUMN listing_id uuid,
    ADD COLUMN reply_to integer;
ALTER TABLE member.conversation_message
    ADD CONSTRAINT it_answers_one_of_its_conversation FOREIGN KEY (conversation_id, reply_to)
        REFERENCES member.conversation_message (conversation_id, number) ON DELETE SET NULL (reply_to) NOT VALID;
CREATE INDEX conversation_message_reply ON member.conversation_message (conversation_id, reply_to) WHERE reply_to IS NOT NULL;
