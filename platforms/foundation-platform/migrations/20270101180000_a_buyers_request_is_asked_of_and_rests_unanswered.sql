-- Whether a buyer still looks: they are asked, and a request nobody answers for rests until they do.

-- The day its member last did something for it, since when a question waits for an answer, and the last day it is worked on
-- without one: past that it rests, which is read against the day and never written. What its member does begins the three
-- anew, and so does a sale signed or broken off (deal/store.rs). One open before this is counted from today.
ALTER TABLE member.deal_request
    ADD COLUMN confirmed_on date NOT NULL DEFAULT listing.today(),
    ADD COLUMN asked_at timestamptz,
    ADD COLUMN lapses_on date;

-- Among the steps, a member says they still look.
ALTER TABLE member.deal_request_step
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT deal_request_step_kind_check,
    ADD CONSTRAINT deal_request_step_kind_check CHECK (kind IN ('asked', 'changed', 'confirmed', 'assigned', 'called', 'sent',
        'unsent', 'answered', 'seller_refused', 'listed', 'offices_told', 'contracted', 'sale_signed', 'sale_broken',
        'next_contact', 'memo', 'agreed', 'ended')) NOT VALID;

-- While it rests its agent reaches no owner for it, no office proposes to it, and what was sent to its member closes.
CREATE OR REPLACE VIEW member.deal_entrusted AS
SELECT o.request_id, o.listing_id
  FROM member.deal_offer o
  JOIN member.deal_request r USING (request_id)
  JOIN member.acting_member USING (member_id)
  JOIN listing.offer f ON f.listing_id = o.listing_id
 WHERE o.sent AND o.answer = 'broker' AND r.status <> 'ended' AND f.handled_by = 'direct' AND f.deal_type = 'sale'
   AND (r.lapses_on IS NULL OR r.lapses_on >= listing.today())
   AND NOT EXISTS (SELECT FROM member.deal_again a WHERE a.request_id = r.request_id);

CREATE OR REPLACE VIEW member.office_lead AS
SELECT d.lead_id, d.organization_id,
       r.status IN ('received', 'working')
           AND (r.lapses_on IS NULL OR r.lapses_on >= listing.today())
           AND EXISTS (SELECT FROM member.acting_member a WHERE a.member_id = r.member_id)
           AND NOT EXISTS (SELECT FROM member.deal_again a WHERE a.request_id = r.request_id) AS open
  FROM member.deal_lead d JOIN member.deal_request r USING (request_id);

CREATE OR REPLACE VIEW member.shown_listing AS
SELECT r.member_id, f.listing_id
  FROM member.deal_request r
  JOIN member.deal_offer s USING (request_id)
  JOIN listing.offer f ON f.listing_id = s.listing_id
 WHERE r.status <> 'ended' AND (r.lapses_on IS NULL OR r.lapses_on >= listing.today()) AND s.sent AND NOT s.by_member
UNION ALL
SELECT m.member_id, f.listing_id
  FROM listing.offer f
 CROSS JOIN member.deal_brokerage b
  JOIN member.membership_current m ON m.organization_id = b.organization_id AND m.role IN ('representative', 'broker');
