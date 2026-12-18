# products/gongzzang

B2C 산업용 부동산 제품. 매물·사용자·즐겨찾기·알림·보고서·운영 도메인을 가진다.

## 검증

- Rust: `cargo xtask verify gongzzang` (CI). 노트북에서는 `python scripts/ci/verify_change.py`.
- 웹: `pnpm biome check . && pnpm turbo typecheck && pnpm turbo test` (이 폴더에서).

## 규칙

- 매물 검색·필터·지도 표시는 플랫폼 `/v1/listings` 것이다. 필지·건물·산단 카탈로그와 공공데이터 수집은 Foundation 것이고,
  공짱은 그 공개 계약으로만 읽는다(경로 소유권: `docs/architecture/foundation-platform-boundary.v1.json`).
- 매물 위치의 정체성은 PNU 다. 매물 행에 정본 좌표를 두지 않는다.
- 사용자에게 보이는 글을 LLM 이 만들지 않는다. 제품 코드는 MCP 나 LLM SDK 를 직접 부르지 않는다.
- 도메인 용어는 루트 [GLOSSARY.md](../../GLOSSARY.md) 의 영어 식별자를 쓴다.
