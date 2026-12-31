-- The member and the listing service write their audit events in the one log, audit.event (20270101282000), and what staff
-- wrote is on the rows it was written of (20270101281000). Their former tables and doors go. What the release before those
-- wrote while it was being replaced is taken over first, and nothing goes that the log does not hold.
SET LOCAL lock_timeout = '10s';

SELECT audit.chain_service_events(2147483647);

INSERT INTO listing.staff_act (listing_id, version, staff_id, reason, note, to_mend, report_reason, undoes)
SELECT v.listing_id, v.version, e.actor_subject,
       CASE e.action WHEN 'listing.restore_draft' THEN e.after ->> 'rejection_reason'
                     WHEN 'listing.approve' THEN e.after ->> 'correction'
                     WHEN 'listing.take_down' THEN NULL
                     WHEN 'listing.close' THEN CASE WHEN e.after ? 'told_lister' THEN e.reason END
                     ELSE e.reason END,
       coalesce(e.after ->> 'note', CASE WHEN e.action = 'listing.close' AND NOT e.after ? 'told_lister' THEN e.reason END),
       nullif(e.after -> 'to_mend', 'null'), e.after ->> 'report_reason', (e.after ->> 'undoes')::integer
  FROM listing.audit_event e
  JOIN listing.listing_version v ON v.listing_id::text = e.object_id AND v.version = (e.after ->> 'version')::integer
 WHERE e.source = 'listing' AND e.object_type = 'listing'
   AND (e.action = 'listing.reject' OR (v.written_as = 'staff' AND e.action IN ('listing.approve', 'listing.close',
        'listing.take_down', 'listing.restore', 'listing.restore_draft')))
ON CONFLICT DO NOTHING;

UPDATE listing.listing_report_decision d SET told = e.reason
  FROM listing.audit_event e
 WHERE d.told IS NULL AND e.source = 'listing' AND e.object_type = 'listing_report'
   AND e.action = 'listing_report.decide' AND e.after ? 'told_lister' AND e.object_id = d.report_id::text;

DO $$
DECLARE
    missing bigint;
BEGIN
    SELECT count(*) INTO missing
      FROM (SELECT source, source_event_id FROM listing.audit_event
            UNION ALL SELECT source, source_event_id FROM member.audit_event) former
     WHERE NOT EXISTS (SELECT FROM audit.event e
                        WHERE e.source = former.source AND e.source_event_id = former.source_event_id);
    IF missing > 0 THEN
        RAISE EXCEPTION '% audit events of the services are not in the one log', missing;
    END IF;
END
$$;

-- squawk-ignore ban-drop-view -- no release has asked for either since 20270101281000
DROP VIEW listing.rejection_reason, listing.restriction_reason;
-- squawk-ignore ban-drop-function -- the audit import alone called it, and its next run is this release's
DROP FUNCTION audit.chain_service_events(integer);
-- squawk-ignore ban-drop-function -- both services have written through audit.append since the release before this one
DROP FUNCTION
    listing.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean, text, text, text,
        jsonb, jsonb, text, text, text, text, text, uuid),
    member.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean, text, text, text,
        jsonb, jsonb, text, text, text, text, text, uuid);
-- squawk-ignore ban-drop-table -- as above: nothing writes or reads them
DROP TABLE listing.audit_event, listing.audit_writer, member.audit_event, member.audit_writer;
-- squawk-ignore ban-drop-function -- their triggers' own
DROP FUNCTION listing.audit_event_is_append_only(), member.audit_event_is_append_only();
