-- Each member of a side as before, and whether they only read it: an office's assistant does.
CREATE OR REPLACE VIEW member.conversation_side AS
    SELECT conversation_id, 'seeker' AS side, seeker_member_id AS member_id, false AS read_only
      FROM member.conversation WHERE seeker_organization_id IS NULL
    UNION ALL
    SELECT c.conversation_id, 'seeker', m.member_id, m.kind = 'brokerage' AND m.role = 'assistant'
      FROM member.conversation c JOIN member.membership_current m ON m.organization_id = c.seeker_organization_id
     WHERE c.for_request_id IS NULL
    UNION ALL
    SELECT conversation_id, 'holder', holder_member_id, false
      FROM member.conversation WHERE holder_member_id IS NOT NULL
    UNION ALL
    SELECT c.conversation_id, 'holder', m.member_id, m.kind = 'brokerage' AND m.role = 'assistant'
      FROM member.conversation c JOIN member.membership_current m ON m.organization_id = c.holder_organization_id
     WHERE c.request_id IS NULL;
