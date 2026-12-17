---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-12-17
---

# foundation-listing-api

API 플랫폼 도메인 2(매물)의 서비스입니다(루트 ADR-0655, ADR-0658). 경로는 게시된 매물 하나 `GET /v1/listings/{listing_id}`(저장소에서 읽어 쓴 사람이 곧바로 봄)와 게시된 매물 목록·개수 `GET /v1/listings`(레이크하우스 사본, `filter` 는 CQL2-JSON), 그 필터가 말할 수 있는 속성 `GET /v1/listings/queryables`(계약의 `x-listing.filter`) 입니다.

- 필드 정본: [`config/listing.contract.json`](../../config/listing.contract.json) — 쓰기 검증·API 스키마·(필터 조각에서) 필터가 모두 여기서 나옵니다. 필드는 코드에 없습니다.
- 계약 문서: [`docs/openapi/listing.v1.json`](../../docs/openapi/listing.v1.json) — `cargo run -p foundation-listing-api --bin export-listing-openapi -- docs/openapi/listing.v1.json`
- 저장소: 플랫폼 RDS `foundation` 의 `listing` 스키마. 판은 덧붙이기만 하고(`listing.listing_version`), 현재 판은 `listing.listing_current` 입니다.
- 목록 사본: `silver.listing_version` 의 머리에서 공개 규칙(`shown`, 하나 읽기와 같은 문장)으로 만든 DuckDB 표. 30초마다 머리를 묻고 움직였을 때만 다시 만든다. 카탈로그는 서비스 주체의 것(`FOUNDATION_PLATFORM_LAKEHOUSE_*`)이고, 없으면 목록은 `503` 입니다.
- 헬스: `/healthz`
