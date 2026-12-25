-- Who decides on a listing again, on a new report say, reads each time staff took it down before: why, in the words the
-- staff keep, and why it was given back when it was. `listing.removal` holds what its lister may read; this is for staff.
CREATE VIEW listing.removal_record AS
SELECT r.listing_id, r.version, r.removed_at, r.by_report, r.report_reason,
       CASE WHEN NOT r.by_report THEN down.reason END AS reason, down.after ->> 'note' AS note,
       down.actor_subject AS removed_by,
       CASE WHEN back.event_id IS NOT NULL THEN jsonb_build_object('reason', back.reason, 'undone_by', back.actor_subject,
            'undone_at', back.occurred_at) END AS undone
  FROM listing.removal r
  LEFT JOIN listing.audit_event down
    ON down.source = 'listing' AND down.object_type = 'listing' AND down.object_id = r.listing_id::text
   AND down.action IN ('listing.close', 'listing.take_down') AND (down.after ->> 'version')::integer = r.version
  LEFT JOIN listing.audit_event back
    ON back.source = 'listing' AND back.object_type = 'listing' AND back.object_id = r.listing_id::text
   AND back.action = 'listing.restore' AND (back.after ->> 'undoes')::integer = r.version;
