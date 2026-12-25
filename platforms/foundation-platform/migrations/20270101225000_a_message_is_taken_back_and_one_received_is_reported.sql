-- Who wrote a message may take it back: neither side reads it again, and it is kept shut for 30 days, for the other side
-- to report what they were sent. Then it goes with its photos (the member API's `erase`).
ALTER TABLE member.conversation_message ADD COLUMN unsent_at timestamptz;
CREATE INDEX conversation_message_unsent ON member.conversation_message (conversation_id, number) WHERE unsent_at IS NOT NULL;

-- A member's report of a message the other side wrote, and staff's one decision on it, both only added to. They hold no
-- words, and name the message by id alone: it may go before they do (config/privacy-retention.contract.json
-- dispute_record).
CREATE TABLE member.conversation_report (
    report_id uuid PRIMARY KEY,
    conversation_id uuid NOT NULL,
    message_id uuid NOT NULL,
    number integer NOT NULL,
    reason text NOT NULL CHECK (reason IN ('fraud', 'abuse', 'advertising', 'personal_data', 'other')),
    reporter_member_id uuid NOT NULL REFERENCES member.member (member_id),
    -- The side they are on.
    side text NOT NULL CHECK (side IN ('seeker', 'holder')),
    -- Who wrote the message, as of a message.
    writer_member_id uuid REFERENCES member.member (member_id),
    writer_staff_id text,
    reported_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT someone_wrote_what_is_reported CHECK (num_nonnulls(writer_member_id, writer_staff_id) = 1),
    CONSTRAINT reported_once UNIQUE (message_id, reporter_member_id)
);
CREATE INDEX conversation_report_reporter ON member.conversation_report (reporter_member_id, reported_at);
CREATE INDEX conversation_report_writer ON member.conversation_report (writer_member_id);
CREATE INDEX conversation_report_in_order ON member.conversation_report (reported_at, report_id);

-- What the reporter said beside the reason, sealed with their key: it goes when they do, and with the report.
CREATE TABLE member.conversation_report_memo (
    report_id uuid PRIMARY KEY REFERENCES member.conversation_report (report_id) ON DELETE CASCADE,
    member_id uuid NOT NULL REFERENCES member.member (member_id),
    memo bytea NOT NULL
);
CREATE INDEX conversation_report_memo_member ON member.conversation_report_memo (member_id);

CREATE TABLE member.conversation_report_decision (
    report_id uuid PRIMARY KEY REFERENCES member.conversation_report (report_id) ON DELETE CASCADE,
    decision text NOT NULL CHECK (decision IN ('acted', 'no_problem')),
    decided_by text NOT NULL CHECK (length(btrim(decided_by)) > 0),
    decided_at timestamptz NOT NULL DEFAULT now()
);
