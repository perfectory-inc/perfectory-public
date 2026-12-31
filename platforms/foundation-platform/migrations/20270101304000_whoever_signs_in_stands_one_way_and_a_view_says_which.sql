-- Who a sign-in is, and whether they may act: what both services ask at each request reads one answer here. A member who
-- has not verified who they are does not act yet. The mark of a synthetic member stands in for the verification, but that
-- of the one kept to check the service after a deployment (`check`), who is let in as far as anyone unverified.
SET LOCAL lock_timeout = '10s';

CREATE VIEW member.signed_in AS
SELECT m.zitadel_sub, m.member_id, m.left_at, v.verified,
       CASE WHEN m.left_at IS NOT NULL THEN 'left'
            WHEN m.suspended_until > now() THEN 'suspended'
            WHEN v.verified THEN 'acting'
            ELSE 'unverified' END AS standing
  FROM member.member m
 CROSS JOIN LATERAL (
       SELECT EXISTS (SELECT FROM member.identity_verification i WHERE i.member_id = m.member_id)
           OR EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = m.member_id AND s.kind <> 'check') AS verified) v
 WHERE m.version IS NOT NULL;

-- squawk-ignore ban-drop-constraint -- the same rule with one kind more takes its place below
ALTER TABLE member.synthetic_member DROP CONSTRAINT synthetic_member_kind_check;
ALTER TABLE member.synthetic_member ADD CONSTRAINT synthetic_member_kind_known
    CHECK (kind IN ('load', 'temporary', 'check')) NOT VALID;
