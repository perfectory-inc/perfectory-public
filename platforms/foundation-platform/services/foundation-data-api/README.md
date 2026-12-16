---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-12-17
---

# foundation-data-api

API 플랫폼 도메인 1(공개 데이터)의 서비스입니다(루트 ADR-0655). 첫 경로는 텍스트 검색 `GET /v1/search` 이고(루트 ADR-0657), 목록·개수 경로도 이 서비스로 옵니다.

- 계약: [`docs/openapi/data.v1.json`](../../docs/openapi/data.v1.json) — `cargo run -p foundation-data-api --bin export-data-openapi -- docs/openapi/data.v1.json`
- 돌아가는 곳: 검색 작업 하나(Meilisearch·cloudflared 와 같은 작업, 루프백에서만 듣는다)
- 읽는 것: 같은 작업의 init 이 남긴 검색 전용 키와 필지 코드 사본(`config/search-index.contract.json` 의 `serving_files`)
- 헬스: `/healthz`
