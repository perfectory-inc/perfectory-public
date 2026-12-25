-- Staff's decision on a business claim tells its member, about the claim by its id. A widening, not a contract step: every
-- row the old checks accepted, these accept.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.notification DROP CONSTRAINT notification_kind_check,
    ADD CONSTRAINT notification_kind_check
        CHECK (kind IN ('listing_approved', 'listing_rejected', 'listing_bookmarked', 'listing_report_decided',
                        'listing_taken_down', 'listing_warned', 'posting_restricted', 'business_taken_over',
                        'business_claim_approved', 'business_claim_refused')) NOT VALID;
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.notification DROP CONSTRAINT notification_target_kind_check,
    ADD CONSTRAINT notification_target_kind_check
        CHECK (target_kind IN ('listing', 'parcel', 'court_auction', 'manufacturer', 'industrial_complex', 'business',
                               'business_claim')) NOT VALID;
ALTER TABLE member.notification VALIDATE CONSTRAINT notification_kind_check;
ALTER TABLE member.notification VALIDATE CONSTRAINT notification_target_kind_check;
