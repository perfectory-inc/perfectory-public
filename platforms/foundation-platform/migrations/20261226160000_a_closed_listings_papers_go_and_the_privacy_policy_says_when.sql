-- A direct listing's papers (its 등기부, an agent's 위임장·인감증명서) go 30 days after every listing they are on closed
-- (config/privacy-retention.contract.json ownership_document; the erasure run deletes each file and its rows). The
-- privacy policy draft the console imported says so: the release adds the next revision of it, the same wording with a
-- row in each table, while it is undecided. A draft decided already takes none (staff write the next version).
INSERT INTO member.consent_terms_draft (draft_id, terms_id, kind, effective_from, body, revision, written_by)
SELECT draft_id, terms_id, kind, effective_from,
       jsonb_set(body, '{body}', to_jsonb(replace(replace(body ->> 'body',
           E'\n| 자동 수집 |',
           E'\n| 직거래 매물 등록 | 등기사항증명서 사진과 읽은 소재지·소유자, 대리인이면 위임장·인감증명서 사진. 소유자 이름은 본인인증 실명·사업자 대표자명과 맞춰 보는 데에만 쓰고 해시값만, 법인 소유면 법인등록번호를 보관 | 매물 소유 확인 |'
           || E'\n| 자동 수집 |'),
           E'\n| 동의·철회 기록',
           E'\n| 직거래 매물 소유 확인 서류(등기사항증명서, 위임장·인감증명서) | 매물이 닫힌 뒤 30일, 탈퇴 시 지체 없이 파기 | 「개인정보 보호법」 제21조. 다시 여는 매물과 신고 확인에 필요한 기간 <!-- ownership_document --> |'
           || E'\n| 동의·철회 기록'))),
       revision + 1, 'import'
FROM member.consent_terms_draft_current c
WHERE draft_id = '01937c00-0000-7000-8000-000000000002'
  AND position(E'\n| 자동 수집 |' IN body ->> 'body') > 0
  AND position(E'\n| 동의·철회 기록' IN body ->> 'body') > 0
  AND NOT EXISTS (SELECT 1 FROM member.consent_terms_decision d WHERE d.draft_id = c.draft_id);
