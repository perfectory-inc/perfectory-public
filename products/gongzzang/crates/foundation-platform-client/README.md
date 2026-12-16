---
status: current
owner: gongzzang-제품
doc_type: README
last_reviewed: 2026-11-11
---

# foundation-platform-client

공짱이 Foundation 의 공개 HTTP 계약을 쓰는 클라이언트입니다. 공공데이터
제공기관을 직접 호출하지 않습니다. 주소 검증, Zitadel 작업 신원 인증, 카탈로그
조회 클라이언트(`FoundationCatalogClient`)를 제공하며 호출은 `circuit-breaker` 를 거칩니다.

- 제품 문서: [`docs/README.md`](../../docs/README.md)
- Foundation 계약(제공자 정본): [`platforms/foundation-platform/docs/openapi/catalog.v1.json`](../../../../platforms/foundation-platform/docs/openapi/catalog.v1.json)
- 소비자 고정: [`foundation-platform-catalog-api-contract.v1.pin.json`](../../docs/architecture/foundation-platform-catalog-api-contract.v1.pin.json)
  이 쓰는 엔드포인트·필드를 적고, `tests/catalog_contract_pin.rs`가 제공자 정본을 그 자리에서 읽어 대조한다(사본 없음)
- 검증: `cargo test -p foundation-platform-client`
