-- The member and the listing service write their audit events in the one log, audit.event (20270101282000), and what staff
-- wrote is on the rows it was written of (20270101281000). Their former tables and doors go. What the release before those
-- wrote while it was being replaced is taken over first, and nothing goes that the log does not hold.
SET LOCAL lock_timeout = '10s';

SELECT audit.chain_service_events(2147483647);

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
-- squawk-ignore ban-drop-function -- it read a row of the table that goes, for its trigger
DROP FUNCTION listing.staff_act_of(listing.audit_event);
-- squawk-ignore ban-drop-table -- as above: nothing writes or reads them
DROP TABLE listing.audit_event, listing.audit_writer, member.audit_event, member.audit_writer;
-- squawk-ignore ban-drop-function -- their triggers' own
DROP FUNCTION
    listing.staff_words_are_kept(), listing.audit_event_is_append_only(), member.audit_event_is_append_only();
