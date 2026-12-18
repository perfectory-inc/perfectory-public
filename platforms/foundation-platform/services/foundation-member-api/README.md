---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-12-18
---

# foundation-member-api

API 플랫폼 도메인 3(회원과 고객)의 서비스입니다(루트 ADR-0655, ADR-0664). 첫 경로는 로그인한 회원 자신 `GET /v1/members/me`, 중개사무소 `GET /v1/brokerages/{brokerage_id}`, 매물 쓰기가 묻는 소속 검사 `GET /v1/brokerages/{brokerage_id}/members/{member_id}` 입니다.

- 자원 정본: [`config/member.contract.json`](../../config/member.contract.json) — 속성마다 개인정보 등급(`x-member.pii`)이 있고, 개인정보는 `Contact` 에만 있습니다.
- 계약 문서: [`docs/openapi/member.v1.json`](../../docs/openapi/member.v1.json) — `cargo run -p foundation-member-api --bin export-member-openapi -- docs/openapi/member.v1.json`
- 저장소: 플랫폼 RDS `foundation` 의 `member` 스키마. 이 서비스의 역할만 닿습니다. 중개사무소의 상호·영업 상태는 중개사 명부(`catalog.real_estate_broker_office`)의 현재 행에서 읽고 복사하지 않습니다.
- 로그인 토큰: 플랫폼의 검증기 하나(`crates/technical/foundation-identity-token`).
- 헬스: `/healthz`
