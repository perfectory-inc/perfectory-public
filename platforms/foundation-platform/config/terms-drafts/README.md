---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-12-20
---

# terms-drafts

**법률 검토 전 초안**입니다. 아직 어느 회원에게도 보이지 않습니다.

- 바탕: 옛 공짱 약관 네 개(2026-05-07 공고, 2026-05-08 시행 — 이용약관·개인정보처리방침·마케팅 수신 동의·위치기반서비스).
  새 서비스에 맞게 고쳤습니다. 새 서비스는 비밀번호·결제·위치정보·광고 식별자를 받지 않고, 본인인증의 CI 는 HMAC 으로만 둡니다.
- 보관 기간은 [`config/privacy-retention.contract.json`](../privacy-retention.contract.json) 의 값과 같아야 합니다.
  `orchestration/tests/test_privacy_retention.py` 가 개인정보처리방침 초안의 기간·백업 문장을 그 계약과 맞춰 봅니다.
- `【확인 필요: …】` 는 사장·법무가 채울 값입니다(법인명, 개인정보 보호책임자, 제3자 제공 받는 자 등).
- 법무 검토가 끝나면 판 하나씩 [`config/member-consent-terms.contract.json`](../member-consent-terms.contract.json) 의 `terms` 에
  `body` 로 옮기고 이 파일을 지웁니다. 그때부터 그 판은 고치지 못하고, 바꾸려면 새 `terms_id` 를 냅니다
  (관리 방식은 [회원 API README](../../services/foundation-member-api/README.md#약관과-동의) 참고).
