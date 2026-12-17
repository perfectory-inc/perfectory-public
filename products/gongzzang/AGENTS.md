# AGENTS.md — gongzzang

- 공짱은 매물·사용자·북마크·알림·보고서·운영 도메인을 가진다. 매물 검색·필터·지도 표시는 플랫폼 `/v1/listings` 것이다(루트 ADR-0658). 필지·건물·산단 카탈로그와 공공데이터 수집은 Foundation 것이고, 공짱은 그 공개 계약으로만 읽는다(경로 소유권: `docs/architecture/foundation-platform-boundary.v1.json`).
- 매물 위치의 정체성은 PNU다. 매물 행에 정본 좌표를 두지 않는다(GZ-ADR-0018).
- 사용자에게 보이는 글을 LLM이 만들지 않는다. 제품 코드는 MCP나 LLM SDK를 직접 부르지 않는다(GZ-ADR-0010).
- 영역 ADR은 0050에서 멈췄다. 새 결정은 루트 `docs/adr/`에 쓰고 영역 것은 GZ-ADR-NNNN으로 인용한다.
- 검증: `cargo xtask verify gongzzang`, 웹은 `pnpm biome check . && pnpm turbo typecheck && pnpm turbo test`.
