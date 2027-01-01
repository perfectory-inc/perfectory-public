-- What a member agreed to give, and whether a line of terms gives more, are said once: a request that waits for a new
-- consent and the number that would wait once a draft is approved are the same comparison.

-- Each line of third-party terms a member agrees to.
CREATE VIEW member.agreed_recipient AS
SELECT g.member_id, line
  FROM member.consent_answer g
  JOIN member.consent_terms t ON t.terms_id = g.terms_id AND t.kind = 'third_party'
 CROSS JOIN LATERAL jsonb_array_elements(t.body->'recipients') line
 WHERE g.given;

-- The same recipient, purpose and period with no item more.
CREATE FUNCTION member.gives_no_more(given jsonb, agreed jsonb) RETURNS boolean
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN agreed - 'items' = given - 'items' AND (agreed->'items') @> (given->'items');

CREATE OR REPLACE VIEW member.deal_again AS
SELECT r.request_id,
       CASE WHEN n.organization_id = b.organization_id THEN 'terms_changed' ELSE 'brokerage_changed' END AS why
  FROM member.deal_request r
  JOIN member.deal_notice n ON n.version = r.notice_version
 CROSS JOIN member.deal_brokerage b
 WHERE n.organization_id <> b.organization_id
    OR NOT EXISTS (
        SELECT FROM member.deal_recipient now
          JOIN member.agreed_recipient a ON a.member_id = r.member_id AND member.gives_no_more(now.given, a.line));
