-- A member asks the brokerage to sell their place too: a listing of their business, or one they never listed, which its
-- agent lists. A sale signed keeps a request open until the balance is paid.

-- A widening, not a contract step: every row the old checks accepted, these accept.
ALTER TABLE member.deal_request
    -- What it sells: null until its agent lists one asked for by its address, and for a buyer's always.
    ADD COLUMN listing_id uuid,
    -- The day the balance of a signed sale is due.
    ADD COLUMN settle_on date,
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT deal_request_purpose_check,
    ADD CONSTRAINT deal_request_purpose_check
        CHECK (purpose IN ('own_use', 'rental_income', 'development', 'undecided', 'plain', 'leaseback')) NOT VALID,
    ADD COLUMN side text NOT NULL GENERATED ALWAYS AS (CASE WHEN purpose IN ('plain', 'leaseback') THEN 'sell' ELSE 'buy' END) STORED,
    ADD CONSTRAINT a_seller_alone_says_what_is_sold
        CHECK (CASE side WHEN 'sell' THEN listing_id IS NOT NULL OR conditions ? 'site' ELSE listing_id IS NULL END) NOT VALID,
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT deal_request_status_check,
    ADD CONSTRAINT deal_request_status_check CHECK (status IN ('received', 'working', 'settling', 'ended')) NOT VALID,
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT one_worked_on_is_someones,
    ADD CONSTRAINT one_worked_on_is_someones CHECK (status NOT IN ('working', 'settling') OR assigned_to IS NOT NULL) NOT VALID,
    ADD CONSTRAINT a_signed_sale_has_its_day CHECK (status <> 'settling' OR settle_on IS NOT NULL) NOT VALID;
CREATE UNIQUE INDEX one_request_sells_a_listing ON member.deal_request (listing_id) WHERE status <> 'ended';

ALTER TABLE member.deal_request_step
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT deal_request_step_kind_check,
    ADD CONSTRAINT deal_request_step_kind_check CHECK (kind IN ('asked', 'changed', 'assigned', 'called', 'sent', 'unsent',
        'answered', 'seller_refused', 'listed', 'contracted', 'sale_signed', 'sale_broken', 'next_contact', 'memo', 'agreed',
        'ended')) NOT VALID,
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT a_listing_is_sent_and_answered,
    ADD CONSTRAINT a_listing_is_sent_and_answered
        CHECK ((kind IN ('sent', 'unsent', 'answered', 'seller_refused', 'listed', 'sale_signed')) = (listing_id IS NOT NULL)) NOT VALID;

-- Which members may have which listings sold for them: who answers for it in its business, and its representatives.
CREATE VIEW listing.to_entrust AS
SELECT l.listing_id, m.member_id, l.filterable->>'deal_type' = 'sale' AS for_sale,
       l.publication = 'published'
           AND EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = l.organization_id) AS published
  FROM listing.listing l
  JOIN listing.listing_of h USING (listing_id)
  JOIN member.membership_current m ON m.organization_id = l.organization_id
 WHERE l.organization_kind = 'business' AND (m.role = 'representative' OR m.member_id = h.owner_member_id);

-- A listing is the brokerage's while it sells it, and its owner's again after: what a buyer and the owner wrote stays
-- between them, and they go on, while who writes about it then begins one with the brokerage.
DROP INDEX member.one_conversation_a_listing;
CREATE UNIQUE INDEX one_conversation_a_listing
    ON member.conversation (listing_id, coalesce(seeker_organization_id, seeker_member_id), coalesce(holder_organization_id, holder_member_id))
    WHERE listing_id IS NOT NULL AND for_request_id IS NULL;

-- Who was put in charge of a listing last, and when by another, in each organization that had it: the brokerage's having
-- it is no change of who answers for the owner.
CREATE OR REPLACE VIEW listing.put_in_charge AS
SELECT listing_id, (array_agg(owner_member_id ORDER BY version DESC))[1] AS member_id,
       max(recorded_at) FILTER (WHERE version > first AND owner_member_id IS NOT NULL
                                  AND owner_member_id IS DISTINCT FROM before) AS given_at,
       organization_id
  FROM (SELECT listing_id, organization_id, version, recorded_at, owner_member_id,
               lag(owner_member_id) OVER (PARTITION BY listing_id, organization_id ORDER BY version) AS before,
               min(version) OVER (PARTITION BY listing_id, organization_id) AS first
          FROM listing.listing_version) v
 GROUP BY listing_id, organization_id;
