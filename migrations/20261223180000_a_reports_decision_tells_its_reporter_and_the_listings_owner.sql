-- A report's decision tells its reporter (listing_report_decided) and, unless it dismisses, the listing's owner
-- (listing_taken_down, listing_warned, posting_restricted): the member service reads them from
-- listing.listing_report_event alone (config/member.contract.json Notification.kind).
-- A widening, not a contract step: every row the old check accepted, this one accepts.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.notification DROP CONSTRAINT notification_kind_check,
    ADD CONSTRAINT notification_kind_check
        CHECK (kind IN ('listing_approved', 'listing_rejected', 'listing_bookmarked', 'listing_report_decided',
                        'listing_taken_down', 'listing_warned', 'posting_restricted')) NOT VALID;
ALTER TABLE member.notification VALIDATE CONSTRAINT notification_kind_check;
