-- Who answers in an organization for what `held` had: they while they are its 대표 or 소속 공인중개사, then its 대표, then its
-- longest-standing 소속 공인중개사, never a 중개보조원. It is read each time, so one who leaves hands over at once and nothing
-- is written. What is of no organization stays theirs.
CREATE FUNCTION member.in_charge(organization uuid, held uuid) RETURNS uuid LANGUAGE sql STABLE PARALLEL SAFE
    RETURN CASE WHEN organization IS NULL THEN held ELSE (
        SELECT m.member_id FROM member.membership_current m
         WHERE m.organization_id = organization AND m.role IN ('representative', 'broker')
         ORDER BY m.member_id IS DISTINCT FROM held, m.role <> 'representative', m.joined_at, m.member_id LIMIT 1) END;
CREATE OR REPLACE VIEW listing.listing_of AS
    SELECT l.listing_id, member.in_charge(l.organization_id, l.owner_member_id) AS owner_member_id, l.organization_id,
           l.organization_kind, v.body #>> '{parcels,0,place_id}' AS place_id,
           CASE WHEN l.publication = 'closed' AND l.revision = 'none' THEN v.recorded_at END AS closed_at
      FROM listing.listing l JOIN listing.listing_version v USING (listing_id, version);
