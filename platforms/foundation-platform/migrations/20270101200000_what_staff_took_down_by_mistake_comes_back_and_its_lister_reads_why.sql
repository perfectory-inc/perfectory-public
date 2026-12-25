-- What staff took down by mistake comes back as it was, what a report's decision brought ends with it, and who lists a
-- listing reads why it was sent back or taken down.

-- A decision on a report that staff took back: the decision's row stays as it was written, and this ends what it brought.
-- It leaves with its report.
CREATE TABLE listing.listing_report_undone (
    report_id uuid PRIMARY KEY REFERENCES listing.listing_report_decision (report_id) ON DELETE CASCADE,
    reason text NOT NULL CHECK (reason <> ''),
    undone_by text NOT NULL,
    undone_at timestamptz NOT NULL DEFAULT now(),
    written_tx xid8 NOT NULL DEFAULT pg_current_xact_id()
);
CREATE INDEX listing_report_undone_written ON listing.listing_report_undone (written_tx);

CREATE OR REPLACE VIEW listing.posting_restriction AS
SELECT r.owner_member_id, r.brokerage_id, d.restrict_until AS until, d.report_id, r.business_id,
       coalesce(r.organization_id, r.brokerage_id, r.business_id) AS organization_id
  FROM listing.listing_report r
  JOIN listing.listing_report_decision d USING (report_id)
 WHERE d.restrict_until IS NOT NULL
   AND NOT EXISTS (SELECT FROM listing.listing_report_undone u WHERE u.report_id = d.report_id);

-- What staff said of one listing is read by the listing, among the events of all of them.
CREATE INDEX audit_event_of_a_staff_decision ON listing.audit_event (object_id)
    WHERE action IN ('listing.reject', 'listing.close', 'listing.take_down', 'listing.restore', 'listing.restore_draft');

-- One brought back as it was sent back says again why.
CREATE OR REPLACE VIEW listing.rejection_reason AS
SELECT object_id AS listing_id, (after ->> 'version')::integer AS version,
       CASE action WHEN 'listing.reject' THEN reason ELSE after ->> 'rejection_reason' END AS reason,
       after -> 'to_mend' AS to_mend
  FROM listing.audit_event
 WHERE source = 'listing' AND object_type = 'listing'
   AND (action = 'listing.reject' OR (action = 'listing.restore_draft' AND after ? 'rejection_reason'));

-- Each time staff took a listing down, and what its lister reads of why: the words staff wrote for them, or the reason of
-- the report. A close from before staff wrote for the lister has none.
CREATE VIEW listing.removal AS
SELECT v.listing_id, v.version, v.recorded_at AS removed_at, v.action = 'take_down' AS by_report,
       CASE WHEN e.after ? 'told_lister' THEN e.reason END AS reason, e.after ->> 'report_reason' AS report_reason
  FROM listing.listing_version v
  LEFT JOIN listing.audit_event e
    ON e.source = 'listing' AND e.object_type = 'listing' AND e.object_id = v.listing_id::text
   AND e.action IN ('listing.close', 'listing.take_down') AND (e.after ->> 'version')::integer = v.version
 WHERE v.action = 'take_down' OR (v.action = 'close' AND v.written_as = 'staff');

-- Those that hold: the listing has been closed since, and staff did not take them back.
CREATE VIEW listing.removed AS
SELECT r.*
  FROM listing.removal r
 WHERE NOT EXISTS (SELECT FROM listing.listing_version later
                    WHERE later.listing_id = r.listing_id AND later.version > r.version AND later.publication <> 'closed')
   AND NOT EXISTS (SELECT FROM listing.audit_event e
                    WHERE e.source = 'listing' AND e.object_type = 'listing' AND e.object_id = r.listing_id::text
                      AND e.action = 'listing.restore' AND (e.after ->> 'undoes')::integer = r.version);

-- One brought back from a review is no review's word; and a rejection says why.
CREATE OR REPLACE VIEW listing.review_news AS
SELECT v.listing_id, v.version, v.written_tx, v.recorded_at, v.owner_member_id, v.organization_id,
       v.revision = 'none' AS approved, v.body ->> 'visibility' AS visibility,
       v.publication = 'published' AS still_shown, v.body ->> 'category' AS category,
       CASE WHEN l.place_id = v.body #>> '{parcels,0,place_id}' THEN listing.address_end(l.address) END AS address,
       CASE WHEN v.revision = 'rejected' THEN (SELECT r.reason FROM listing.rejection_reason r
            WHERE r.listing_id = v.listing_id::text AND r.version = v.version) END AS reason
  FROM listing.listing_version v
  JOIN listing.listing_version prior ON prior.listing_id = v.listing_id AND prior.version = v.version - 1
  JOIN listing.listing l ON l.listing_id = v.listing_id
 WHERE prior.revision = 'in_review' AND v.action IS DISTINCT FROM 'restore'
   AND (v.revision = 'rejected' OR (v.publication = 'published' AND v.revision = 'none'));

-- For who answers for a listing: staff took it down of themselves, or brought it back. What a report took down is
-- `listing.report_news`, and one brought back to what its lister had ended is no news to them.
CREATE VIEW listing.removal_news AS
SELECT v.listing_id, v.version, v.written_tx, v.recorded_at, v.owner_member_id, v.organization_id,
       v.action = 'restore' AS restored, v.publication = 'published' AS shown, v.revision = 'in_review' AS in_review,
       r.reason, v.body ->> 'category' AS category,
       CASE WHEN l.place_id = v.body #>> '{parcels,0,place_id}' THEN listing.address_end(l.address) END AS address
  FROM listing.listing_version v
  JOIN listing.listing l ON l.listing_id = v.listing_id
  LEFT JOIN listing.removal r ON r.listing_id = v.listing_id AND r.version = v.version
 WHERE (v.action = 'close' AND v.written_as = 'staff') OR (v.action = 'restore' AND v.publication <> 'closed');

-- For whom a restriction held: staff took it back before it ended, and no other holds them still.
CREATE VIEW listing.lifted_news AS
SELECT r.report_id, r.listing_id, r.owner_member_id, r.organization_id, u.written_tx, u.undone_at,
       v.body ->> 'category' AS category,
       CASE WHEN l.place_id = v.body #>> '{parcels,0,place_id}' THEN listing.address_end(l.address) END AS address
  FROM listing.listing_report_undone u
  JOIN listing.listing_report_decision d USING (report_id)
  JOIN listing.listing_report r USING (report_id)
  LEFT JOIN listing.listing_version v ON v.listing_id = r.listing_id AND v.version = r.listing_version
  LEFT JOIN listing.listing l ON l.listing_id = r.listing_id
 WHERE d.restrict_until > u.undone_at
   AND NOT EXISTS (SELECT FROM listing.posting_restriction p
                    WHERE p.until > u.undone_at
                      AND (p.organization_id = r.organization_id OR p.owner_member_id = r.owner_member_id));
