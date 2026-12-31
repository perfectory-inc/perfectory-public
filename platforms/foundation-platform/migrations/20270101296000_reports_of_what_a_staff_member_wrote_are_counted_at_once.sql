-- The staff's list of reports counts, for each it shows, those of who wrote the message (foundation-member-api report.rs):
-- without this a staff writer's count read every report there is, a line of the list at a time.
SET LOCAL lock_timeout = '10s';

CREATE INDEX conversation_report_staff_writer ON member.conversation_report (writer_staff_id) WHERE writer_staff_id IS NOT NULL;
