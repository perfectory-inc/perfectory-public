-- A member who left keeps their rows until the erasure run deletes them (config/privacy-retention.contract.json
-- after_leave_days), so what is read of the present leaves them out: they hold no place in an office or a business.
-- The versions stay as they were.
CREATE OR REPLACE VIEW member.brokerage_membership_current AS
SELECT DISTINCT ON (brokerage_id, member_id) *
FROM member.brokerage_membership_version s
WHERE NOT coalesce((
    SELECT n.left_at IS NOT NULL FROM member.member_version n
    WHERE n.member_id = s.member_id ORDER BY n.version DESC LIMIT 1
), false)
ORDER BY brokerage_id, member_id, version DESC;

CREATE OR REPLACE VIEW member.business_membership_current AS
SELECT DISTINCT ON (business_id, member_id) *
FROM member.business_membership_version s
WHERE NOT coalesce((
    SELECT n.left_at IS NOT NULL FROM member.member_version n
    WHERE n.member_id = s.member_id ORDER BY n.version DESC LIMIT 1
), false)
ORDER BY business_id, member_id, version DESC;
