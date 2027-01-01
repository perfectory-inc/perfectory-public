-- The member service reads a report's decision from its own inbox as it reads the version events (scale-ledger S82):
-- foundation-api's listing relay delivers each listing_report.decided.v1 of listing.outbox_event here, once by its
-- event id. Who reported and who owns the listing, to tell them; nothing of the report itself.
CREATE TABLE member.listing_report_event (
    event_id uuid PRIMARY KEY,
    report_id uuid NOT NULL,
    listing_id text NOT NULL,
    decision text NOT NULL,
    reporter_member_id uuid NOT NULL,
    owner_member_id uuid,
    occurred_at timestamptz NOT NULL,
    received_at timestamptz NOT NULL DEFAULT now()
);
-- A leaving member's events go with their other activity (config/privacy-retention.contract.json member_activity).
CREATE INDEX listing_report_event_reporter ON member.listing_report_event (reporter_member_id);
CREATE INDEX listing_report_event_owner ON member.listing_report_event (owner_member_id);

-- The decisions so far, as the view the member service read gave them.
INSERT INTO member.listing_report_event
    (event_id, report_id, listing_id, decision, reporter_member_id, owner_member_id, occurred_at)
SELECT event_id, report_id, listing_id, decision, reporter_member_id, owner_member_id, occurred_at
FROM listing.listing_report_event
WHERE report_id IS NOT NULL AND listing_id IS NOT NULL AND decision IS NOT NULL AND reporter_member_id IS NOT NULL;

-- Its one reader, the member service, reads member.listing_report_event from this release.
-- squawk-ignore ban-drop-view
DROP VIEW listing.listing_report_event;
