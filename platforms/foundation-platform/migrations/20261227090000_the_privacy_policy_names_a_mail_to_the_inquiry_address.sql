-- A mail to the inquiry address is kept as it came for 3 years (config/privacy-retention.contract.json dispute_record,
-- s3.inquiry_mail). The privacy policy draft says what it holds and that Amazon SES receives it, in the next revision of
-- it while it is undecided (as the ones before added).
INSERT INTO member.consent_terms_draft (draft_id, terms_id, kind, effective_from, body, revision, written_by)
SELECT draft_id, terms_id, kind, effective_from,
       jsonb_set(body, '{body}', to_jsonb(replace(replace(body ->> 'body',
           E'\n| 자동 수집 |',
           E'\n| 문의 메일 | 보낸 사람의 이름과 이메일 주소, 제목·본문·첨부 | 문의 응대, 불만·분쟁 처리 |'
           || E'\n| 자동 수집 |'),
           E'| 신고·분쟁 처리 기록 | 3년 |',
           E'| 신고·문의·분쟁 처리 기록(문의 메일은 받은 날부터) | 3년 |'))),
       revision + 1, 'import'
FROM member.consent_terms_draft_current c
WHERE draft_id = '01937c00-0000-7000-8000-000000000002'
  AND position(E'\n| 자동 수집 |' IN body ->> 'body') > 0
  AND position(E'| 신고·분쟁 처리 기록 | 3년 |' IN body ->> 'body') > 0
  AND NOT EXISTS (SELECT 1 FROM member.consent_terms_decision d WHERE d.draft_id = c.draft_id);
