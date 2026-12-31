-- What waits for staff of the listings is said here alone, as member.staff_waiting says it of the members: both lists, the
-- numbers beside a console's menu and the letter of a weekday's morning read `listing.staff_waiting`.
SET LOCAL lock_timeout = '10s';

-- When each listing was last sent to review: the newest version in review whose version before it was not. One written
-- while it waits (another answers for it, the brokerage takes it on) begins no new wait.
CREATE VIEW listing.sent_to_review AS
SELECT l.listing_id, s.recorded_at AS since
  FROM listing.listing l
 CROSS JOIN LATERAL (SELECT v.recorded_at FROM listing.listing_version v
                      WHERE v.listing_id = l.listing_id AND v.revision = 'in_review'
                        AND NOT EXISTS (SELECT FROM listing.listing_version p
                                         WHERE p.listing_id = v.listing_id AND p.version = v.version - 1
                                           AND p.revision = 'in_review')
                      ORDER BY v.version DESC LIMIT 1) s;

-- The few listings in review, which the view below begins from.
CREATE INDEX listing_in_review ON listing.listing (listing_id) WHERE revision = 'in_review';

-- A listing whose office stopped, or whose member may not act, waits for them and not for staff.
CREATE VIEW listing.staff_waiting AS
SELECT 'listing_review' AS queue, l.listing_id::text AS item, s.since
  FROM listing.listing l JOIN listing.sent_to_review s USING (listing_id)
 WHERE l.revision = 'in_review'
   AND CASE WHEN l.organization_id IS NOT NULL
            THEN EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = l.organization_id)
            ELSE l.owner_member_id IS NULL
                 OR EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = l.owner_member_id) END
UNION ALL
SELECT 'listing_report', r.report_id::text, r.reported_at
  FROM listing.listing_report r
 WHERE NOT EXISTS (SELECT FROM listing.listing_report_decision d WHERE d.report_id = r.report_id);

-- How many wait in each list and since when the oldest does, a list with none too.
CREATE FUNCTION listing.staff_waiting_counts()
RETURNS TABLE (queue text, waiting bigint, since timestamptz)
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = listing, pg_temp AS $$
    SELECT q.name, count(w.item), min(w.since)
      FROM unnest(ARRAY['listing_review', 'listing_report']) AS q (name)
      LEFT JOIN staff_waiting w ON w.queue = q.name
     GROUP BY q.name
$$;
REVOKE ALL ON FUNCTION listing.staff_waiting_counts() FROM PUBLIC;
