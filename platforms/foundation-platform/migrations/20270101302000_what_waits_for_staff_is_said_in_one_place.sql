-- What waits for staff is said here alone. The lists, the numbers beside a console's menu and the letter of a weekday's
-- morning all read `member.staff_waiting`, so a list never holds other rows than were counted.
SET LOCAL lock_timeout = '10s';

-- How each reading of a paper stands, and why it read nothing.
CREATE VIEW member.reading_standing AS
SELECT r.reading_id, r.document_id, r.done_by, r.by_staff_id, r.unread_fields, r.recorded_at, r.finished_at,
       CASE WHEN r.finished_at IS NULL THEN
                 CASE WHEN r.recorded_at < now() - interval '1 hour' THEN 'failed'
                      WHEN r.started_at IS NOT NULL THEN 'reading' ELSE 'waiting' END
            WHEN r.unread_reason IS NOT NULL THEN 'failed'
            WHEN cardinality(r.unread_fields) > 0 THEN 'partly_read' ELSE 'read' END AS state,
       CASE WHEN r.finished_at IS NOT NULL THEN r.unread_reason
            WHEN r.recorded_at < now() - interval '1 hour' THEN 'no_answer' END AS reason
  FROM member.document_reading r;

-- Every kept paper of the members who have not left: how its newest reading by the machine stands, and by its newest
-- finished reading how its painting does. `attention`: staff are to look at it, for they are to paint it, or it was not
-- read whole and a claim or a listing that waits for them was sent with it.
CREATE VIEW member.document_standing AS
SELECT s.*, s.masking = 'waiting' OR s.state IN ('failed', 'partly_read')
         AND (EXISTS (SELECT FROM member.claim c WHERE c.member_id = s.member_id AND c.state = 'waiting'
                         AND s.document_id IN (c.certificate_id, c.power_of_attorney_id, c.seal_certificate_id))
              OR EXISTS (SELECT FROM member.listing_document t JOIN listing.listing l USING (listing_id)
                          WHERE t.document_id = s.document_id AND l.revision = 'in_review')) AS attention
  FROM (SELECT d.document_id, d.kind, d.member_id, d.object_key, d.recorded_at, m.state, m.reason, m.unread_fields,
               p.pages, p.waits_for,
               CASE WHEN p.pages IS NULL THEN 'running' WHEN p.waits_for IS NOT NULL THEN 'waiting'
                    ELSE 'done' END AS masking
          FROM member.document d
          JOIN member.member v ON v.member_id = d.member_id AND v.left_at IS NULL
          JOIN LATERAL (SELECT r.state, r.reason, r.unread_fields FROM member.reading_standing r
                         WHERE r.document_id = d.document_id AND r.done_by = 'machine'
                         ORDER BY r.recorded_at DESC, r.reading_id DESC LIMIT 1) m ON true
          LEFT JOIN LATERAL (SELECT r.pages, r.waits_for FROM member.document_reading r
                              WHERE r.document_id = d.document_id AND r.finished_at IS NOT NULL
                              ORDER BY r.finished_at DESC, r.reading_id DESC LIMIT 1) p ON true
         WHERE d.stored_at IS NOT NULL) s;

-- The readings that may leave a paper for staff: few, and the view below begins from them.
CREATE INDEX document_reading_doubtful ON member.document_reading (document_id)
 WHERE finished_at IS NULL OR unread_reason IS NOT NULL OR unread_fields <> '{}' OR waits_for IS NOT NULL;

-- A load member's claim is the service's own; a request someone has taken waits for the customer.
CREATE VIEW member.staff_waiting AS
SELECT 'claim' AS queue, c.claim_id::text AS item, c.recorded_at AS since
  FROM member.claim c JOIN member.member v ON v.member_id = c.member_id AND v.left_at IS NULL
 WHERE c.state = 'waiting'
   AND NOT EXISTS (SELECT FROM member.synthetic_member t WHERE t.member_id = c.member_id AND t.kind = 'load')
UNION ALL
SELECT 'conversation_report', r.report_id::text, r.reported_at
  FROM member.conversation_report r
 WHERE NOT EXISTS (SELECT FROM member.conversation_report_decision d WHERE d.report_id = r.report_id)
UNION ALL
SELECT 'document', s.document_id::text, s.recorded_at FROM member.document_standing s
 WHERE s.attention AND s.document_id IN (SELECT r.document_id FROM member.document_reading r
        WHERE r.finished_at IS NULL OR r.unread_reason IS NOT NULL OR r.unread_fields <> '{}' OR r.waits_for IS NOT NULL)
UNION ALL
SELECT 'deal_request', r.request_id::text, r.created_at
  FROM member.deal_request r JOIN member.member v ON v.member_id = r.member_id AND v.left_at IS NULL
 WHERE r.status <> 'ended' AND r.assigned_to IS NULL AND (r.lapses_on IS NULL OR r.lapses_on >= listing.today());

-- A mail to the inquiry address that staff are done with, or are not after all: the newest line of a mail says which. The
-- mail stays in its bucket and nothing of it is here. A line goes when its mail does (config/privacy-retention.contract.json
-- dispute_record), so it knows when the mail came.
CREATE TABLE member.inquiry_done (
    line bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    inquiry_id text NOT NULL,
    received_at timestamptz NOT NULL,
    done boolean NOT NULL,
    staff_id text NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX inquiry_done_newest ON member.inquiry_done (inquiry_id, line DESC);

-- The mails staff are done with now, and who said so when.
CREATE VIEW member.inquiry_ended AS
SELECT n.inquiry_id, n.staff_id, n.recorded_at
  FROM (SELECT DISTINCT ON (d.inquiry_id) d.* FROM member.inquiry_done d ORDER BY d.inquiry_id, d.line DESC) n
 WHERE n.done;

-- How many wait in each list and since when the oldest does, a list with none too. `inquiries` are the mails kept,
-- `[{"id", "at"}]`: the store does not know them.
CREATE FUNCTION member.staff_waiting_counts(inquiries jsonb)
RETURNS TABLE (queue text, waiting bigint, since timestamptz)
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = member, pg_temp AS $$
    SELECT q.name, count(w.item), min(w.since)
      FROM unnest(ARRAY['claim', 'conversation_report', 'document', 'deal_request', 'inquiry']) AS q (name)
      LEFT JOIN (SELECT s.queue, s.item, s.since FROM staff_waiting s
                 UNION ALL
                 SELECT 'inquiry', i.id, i.at FROM jsonb_to_recordset($1) AS i (id text, at timestamptz)
                  WHERE NOT EXISTS (SELECT FROM inquiry_ended e WHERE e.inquiry_id = i.id)) w ON w.queue = q.name
     GROUP BY q.name
$$;
REVOKE ALL ON FUNCTION member.staff_waiting_counts(jsonb) FROM PUBLIC;
