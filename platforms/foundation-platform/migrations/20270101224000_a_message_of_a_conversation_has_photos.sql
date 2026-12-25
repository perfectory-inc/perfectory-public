-- The photos of a conversation. One is uploaded before the message it is sent with, and is no one's to see until then; one
-- never sent goes with its file a day later (the member API's `erase`). The files are beside the members' papers.
CREATE TABLE member.conversation_photo (
    photo_id uuid PRIMARY KEY,
    conversation_id uuid NOT NULL REFERENCES member.conversation (conversation_id) ON DELETE CASCADE,
    -- Who uploaded it, as of a message. Its file is under them, or under the seeker when staff did.
    member_id uuid REFERENCES member.member (member_id),
    staff_id text CHECK (length(btrim(staff_id)) > 0),
    width integer NOT NULL CHECK (width > 0),
    height integer NOT NULL CHECK (height > 0),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    -- The message it was sent with, and its place among that message's photos.
    message_id uuid REFERENCES member.conversation_message (message_id) ON DELETE CASCADE,
    place smallint CHECK (place >= 1),
    CONSTRAINT someone_uploaded_it CHECK (num_nonnulls(member_id, staff_id) = 1),
    CONSTRAINT one_sent_has_its_place CHECK ((message_id IS NULL) = (place IS NULL)),
    CONSTRAINT one_photo_at_a_place UNIQUE (message_id, place)
);
CREATE INDEX conversation_photo_uploader ON member.conversation_photo (member_id, recorded_at);
CREATE INDEX conversation_photo_conversation ON member.conversation_photo (conversation_id);
CREATE INDEX conversation_photo_unsent ON member.conversation_photo (recorded_at) WHERE message_id IS NULL;

-- Held for the rows from before the deploy before this one too.
ALTER TABLE member.deal_request_step VALIDATE CONSTRAINT deal_request_step_kind_check;
