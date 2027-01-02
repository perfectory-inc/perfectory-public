-- The owner tries the site as two temporary members before anyone may join (aws-platform.contract.json
-- identity.synthetic_members): a listing one of them keeps private opens to the other by its address, so that they write
-- to each other. No list, no map and no one else has it, as with every listing named here. With the temporary members
-- gone, this part names nothing.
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
  JOIN member.membership_current m ON m.organization_id = b.organization_id AND m.role IN ('representative', 'broker')
UNION ALL
SELECT r.member_id, l.listing_id
  FROM member.synthetic_member r
  JOIN member.synthetic_member o ON o.kind = 'temporary' AND o.member_id <> r.member_id
  JOIN listing.listing l ON l.owner_member_id = o.member_id AND l.visibility = 'private'
 WHERE r.kind = 'temporary';
