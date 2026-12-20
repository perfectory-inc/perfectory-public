---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-12-20
---

# foundation-member-api

API 플랫폼 도메인 3(회원과 고객)의 서비스입니다. 첫 경로는 로그인한 회원 자신 `GET /v1/members/me`, 중개사무소 `GET /v1/brokerages/{brokerage_id}`, 매물 쓰기가 묻는 소속 검사 `GET /v1/brokerages/{brokerage_id}/members/{member_id}` 입니다.

- 자원 정본: [`config/member.contract.json`](../../config/member.contract.json) — 속성마다 개인정보 등급(`x-member.pii`)이 있고, 개인정보는 `Contact` 에만 있습니다.
- 계약 문서: [`generated/openapi/member.v1.json`](../../generated/openapi/member.v1.json) — `cargo run -p foundation-member-api --bin export-member-openapi -- generated/openapi/member.v1.json`
- 저장소: 플랫폼 RDS `foundation` 의 `member` 스키마. 이 서비스의 역할만 닿습니다. 중개사무소의 상호·영업 상태는 중개사 명부(`catalog.real_estate_broker_office`)의 현재 행에서 읽고 복사하지 않습니다.
- 로그인 토큰: 플랫폼의 검증기 하나(`crates/technical/foundation-identity-token`).
- 중개사 인증 `POST /v1/members/me/brokerages`: 본인인증 결과의 실명이 명부의 그 등록번호 사무소 대표자명과 같고 그 사람의 CI 가 가입 때 본인인증한 CI 와 같으면 대표로 들어갑니다. 대표가 아닌 소속(소속공인중개사·보조원)은 신청만 남고 그 사무소 대표가 신청 목록(가린 이메일·신청 시각)을 보고 `…/requests/{member_id}` 로 승인해야 들어갑니다. 실명은 비교에만 쓰고 남기지 않으며, 거절은 회원마다 하루 상한(계약 `x-member.claims`)에 세고 감사 기록에 남습니다. 본인인증 어댑터가 없으면 503 입니다.
- 헬스: `/healthz`

## 약관과 동의

이용약관·개인정보 수집·이용(필수)과 제3자 제공·마케팅 수신(선택)은 모두 **판**입니다. 판의 정본은 계약 파일 [`config/member-consent-terms.contract.json`](../../config/member-consent-terms.contract.json) 하나이고, 서비스가 시작할 때 DB 에 냅니다.

| 단계 | 하는 곳 |
| :--- | :--- |
| 새 판 작성 | 계약 파일에 새 `terms_id` 를 더하는 커밋(법무 검토 전 문구는 [`config/terms-drafts/`](../../config/terms-drafts/)) |
| 검토·승인 | 그 커밋의 리뷰와 main 착지. 누가 언제 승인했는지는 git 기록이 남깁니다 |
| 시행일 예약 | `effective_from`. 그 전에는 `GET /v1/consents/terms/versions` 에 예정 판으로 공개됩니다(변경 공지: 7일 전, 중대한 변경은 30일 전) |
| 게시 | 시행일이 되면 그 종류의 지금 판(`GET /v1/consents/terms`). 낸 판을 바꾸면 서비스가 시작하지 않습니다 — 고치려면 새 `terms_id` |
| 동의 | 회원의 동의·철회는 판 id 에 쌓입니다(`member.consent`, 덧붙이기만). 필수 종류는 탈퇴로만 끝납니다 |
| 다시 묻기 | `major: true` 판은 옛 판의 동의를 잇지 않아 `GET /v1/members/me/consents/pending` 이 다음 로그인 때 묻습니다. 가벼운 변경은 바로 앞 판의 답을 잇습니다. 제3자 제공 판은 언제나 중대한 변경입니다 |

정본을 DB 와 더니어 편집기로 옮기지 않은 까닭: 판은 1년에 몇 번 바뀌고, 낸 판은 못 고친다는 규칙과 시행일·공지·판별 동의는 지금 구조가 이미 지킵니다. 편집기·승인 상태·두 사람 승인을 새로 만들지 않고, 검토와 승인 기록은 git 이 맡습니다(정책 문서를 git 으로 관리하는 대기업 예: GitHub 의 site-policy 저장소). 더니어는 낸 판(지난·지금·예정)을 보기만 합니다. 개발자가 아닌 법무 담당이 직접 판을 써야 할 때 DB 편집기로 옮깁니다.
