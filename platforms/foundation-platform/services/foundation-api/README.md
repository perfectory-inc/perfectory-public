---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-11-05
---

# foundation-api

직원 콘솔의 서버입니다. 산업단지, 데이터 카탈로그, 감사 기록, 지도 고침, 계보 검토, 레인 실행, 직원 계정을 역할마다 엽니다.
경로와 답의 모양은 OpenAPI 계약이 정본입니다.

- 계약: [`catalog.v1.json`](../../generated/openapi/catalog.v1.json) · [`data-catalog.v1.json`](../../generated/openapi/data-catalog.v1.json) · [`lineage-review.v1.json`](../../generated/openapi/lineage-review.v1.json) · [`staff-accounts.v1.json`](../../generated/openapi/staff-accounts.v1.json)
- 실행: `cargo run -p foundation-api`
- 검증: `cargo test -p foundation-api`
- 헬스: `/healthz`
