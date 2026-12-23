-- A notification's words come from what was decided (config/member.contract.json Notification.detail): who may see an
-- approved listing, what became of a report, why and until when. The events carry it already; the inbox keeps it from
-- here on. What came before stays without, and its words say less.
ALTER TABLE member.listing_event ADD COLUMN visibility text;
ALTER TABLE member.listing_report_event ADD COLUMN reason text,
    ADD COLUMN restrict_until timestamptz,
    ADD COLUMN business_id uuid;
ALTER TABLE member.notification ADD COLUMN detail jsonb;
