-- A company agent's papers (위임장, and the 대표's 인감증명서 with its resident registration number) go 30 days after
-- staff decide the claim (config/privacy-retention.contract.json ownership_document; the erasure run deletes each file
-- and its row; 개인정보 보호법 제24조의2, nothing kept past its need). The claim and staff's decision stay, and name the
-- papers by id: a paper's id outlives its file, so the claim no longer holds the store to keep it.
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.business_claim DROP CONSTRAINT business_claim_power_of_attorney_fkey;
-- squawk-ignore ban-drop-constraint
ALTER TABLE member.business_claim DROP CONSTRAINT business_claim_seal_certificate_fkey;

-- The privacy policy draft says so, in the next revision of it while it is undecided (as the one before added).
INSERT INTO member.consent_terms_draft (draft_id, terms_id, kind, effective_from, body, revision, written_by)
SELECT draft_id, terms_id, kind, effective_from,
       jsonb_set(body, '{body}', to_jsonb(replace(replace(body ->> 'body',
           E'\n| 직거래 매물 등록 |',
           E'\n| 사업자 인증(회사 담당자) | 위임장, 대표의 인감증명서 사진. 직원이 신청을 확인하는 데에만 쓰고 글자를 읽어 보관하지 않음 | 대리 신청의 권한 확인 |'
           || E'\n| 직거래 매물 등록 |'),
           E'| 직거래 매물 소유 확인 서류(등기사항증명서, 위임장·인감증명서) | 매물이 닫힌 뒤 30일, 탈퇴 시 지체 없이 파기 |',
           E'| 매물 소유·사업자 대리 확인 서류(등기사항증명서, 위임장·인감증명서) | 매물이 닫히거나 사업자 신청이 결정된 뒤 30일, 탈퇴 시 지체 없이 파기 |'))),
       revision + 1, 'import'
FROM member.consent_terms_draft_current c
WHERE draft_id = '01937c00-0000-7000-8000-000000000002'
  AND position(E'\n| 직거래 매물 등록 |' IN body ->> 'body') > 0
  AND position(E'| 직거래 매물 소유 확인 서류(등기사항증명서, 위임장·인감증명서) | 매물이 닫힌 뒤 30일, 탈퇴 시 지체 없이 파기 |' IN body ->> 'body') > 0
  AND NOT EXISTS (SELECT 1 FROM member.consent_terms_decision d WHERE d.draft_id = c.draft_id);
