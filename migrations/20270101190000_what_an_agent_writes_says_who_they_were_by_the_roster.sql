-- What an agent writes keeps their name as they had it then, and what the broker roster said of that name at their office:
-- who left is still who wrote it. It goes with the message.
ALTER TABLE member.conversation_message
    ADD COLUMN staff_name text,
    ADD COLUMN staff_division text,
    ADD CONSTRAINT staff_alone_are_named CHECK (staff_name IS NULL OR (staff_id IS NOT NULL AND length(btrim(staff_name)) > 0)) NOT VALID,
    ADD CONSTRAINT a_division_is_of_a_name CHECK (staff_division IS NULL OR staff_name IS NOT NULL) NOT VALID;
