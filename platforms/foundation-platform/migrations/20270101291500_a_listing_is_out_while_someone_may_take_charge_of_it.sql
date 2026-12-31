-- What a role may do in an organization is `member.duties`' to say, here too.

-- The organizations a listing may stand for: open, with a member in it who acts and may take charge of a listing. An
-- office where only a 중개보조원 is has no one to answer for one. By its position, and not `= ANY`: the planner takes that
-- of a computed array for one place in twenty, where nearly all have it, and counts the listings that are out four
-- times slower.
CREATE OR REPLACE VIEW member.organization_open AS
SELECT s.organization_id FROM member.organization_standing s
 WHERE s.standing = 'open'
   AND EXISTS (SELECT FROM member.membership m JOIN member.acting_member a USING (member_id)
                WHERE m.organization_id = s.organization_id AND m.active
                  AND array_position(member.duties(m.kind, m.role), 'take_charge') IS NOT NULL);

-- Which members may have which listings sold for them: who may take charge of it in its business.
CREATE OR REPLACE VIEW listing.to_entrust AS
SELECT l.listing_id, m.member_id, l.filterable->>'deal_type' = 'sale' AS for_sale,
       l.publication = 'published'
           AND EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = l.organization_id) AS published
  FROM listing.listing l
  JOIN member.membership_current m ON m.organization_id = l.organization_id
 WHERE l.organization_kind = 'business' AND 'take_charge' = ANY (member.duties(m.kind, m.role));

-- Who had a listing before the brokerage has it, and reads what it does with it: who may take charge of one in the
-- business that had it. They change nothing: visible::held_by has no part of this.
CREATE OR REPLACE VIEW listing.entrusted_by AS
SELECT e.listing_id, m.member_id
  FROM listing.entrusted e
  JOIN listing.listing_version was ON was.listing_id = e.listing_id AND was.version = e.from_version
  JOIN member.membership_current m ON m.organization_id = was.organization_id
 WHERE 'take_charge' = ANY (member.duties(m.kind, m.role));
