---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-11-05
---

# Foundation collection

공공데이터 source adapter와 Bronze 수집 계약을 소유합니다(`collection-domain`·`collection-application`·
`collection-infrastructure`). 원본을 놓고 받은 기록을 적는 일은 `crates/collect`가 합니다.

- 데이터 목록: [`docs/catalog/public-data-collection-catalog.md`](../../docs/catalog/public-data-collection-catalog.md)
- 검증: `cargo test -p collection-domain`
