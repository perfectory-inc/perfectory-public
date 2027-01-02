-- The access record is kept 2 years (config/privacy-retention.contract.json access_record): what the rule asks above
-- 50,000 people, from the start, so that no one has to watch for the day the number is passed. The privacy policy draft
-- says so in its next revision while it is undecided (as the ones before).
INSERT INTO member.consent_terms_draft (draft_id, terms_id, kind, effective_from, body, revision, written_by)
SELECT draft_id, terms_id, kind, effective_from,
       jsonb_set(body, '{body}', to_jsonb(replace(body ->> 'body', '| 접속 기록 | 1년 |', '| 접속 기록 | 2년 |'))),
       revision + 1, 'import'
FROM member.consent_terms_draft_current c
WHERE draft_id = '01937c00-0000-7000-8000-000000000002'
  AND position('| 접속 기록 | 1년 |' IN body ->> 'body') > 0
  AND NOT EXISTS (SELECT 1 FROM member.consent_terms_decision d WHERE d.draft_id = c.draft_id);
