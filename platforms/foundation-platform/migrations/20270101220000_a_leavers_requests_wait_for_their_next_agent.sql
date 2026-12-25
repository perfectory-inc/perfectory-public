-- What a departed agent worked on goes back to no one's and keeps its status until another takes it.
ALTER TABLE member.deal_request
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT one_worked_on_is_someones;

-- Among the steps, a request has no agent any more.
ALTER TABLE member.deal_request_step
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT deal_request_step_kind_check,
    ADD CONSTRAINT deal_request_step_kind_check CHECK (kind IN ('asked', 'changed', 'confirmed', 'assigned', 'unassigned',
        'called', 'sent', 'unsent', 'answered', 'seller_refused', 'listed', 'offices_told', 'contracted', 'sale_signed',
        'sale_broken', 'next_contact', 'memo', 'agreed', 'ended')) NOT VALID;

-- Those the deploy before this one added are held for the rows from before them too.
ALTER TABLE member.deal_request VALIDATE CONSTRAINT deal_request_purpose_check;
ALTER TABLE member.deal_request VALIDATE CONSTRAINT deal_request_status_check;
ALTER TABLE member.deal_request VALIDATE CONSTRAINT a_seller_alone_says_what_is_sold;
ALTER TABLE member.deal_request VALIDATE CONSTRAINT a_signed_sale_has_its_day;
ALTER TABLE member.deal_request_step VALIDATE CONSTRAINT a_listing_is_sent_and_answered;
ALTER TABLE member.conversation VALIDATE CONSTRAINT one_for_a_buyer_is_the_brokerages_about_a_listing;
ALTER TABLE member.conversation_message VALIDATE CONSTRAINT staff_alone_are_named;
ALTER TABLE member.conversation_message VALIDATE CONSTRAINT a_division_is_of_a_name;
ALTER TABLE listing.listing VALIDATE CONSTRAINT an_office_shares_what_others_may_see;
