-- What offices proposed as before, and the price it is out at: a sale's, while the listing is that office's still.
CREATE OR REPLACE VIEW listing.proposed AS
SELECT p.lead_id, p.listing_id, p.proposed_at, p.written_tx,
       (SELECT l.price_krw::bigint
          FROM listing.listing l JOIN member.deal_lead d ON d.organization_id = l.organization_id
         WHERE l.listing_id = p.listing_id AND d.lead_id = p.lead_id AND l.filterable->>'deal_type' = 'sale') AS price_krw
  FROM listing.proposal p;
