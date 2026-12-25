# TECH.md

어떤 기술을 어디에 쓰고, 코드를 어떤 모양으로 쓰는가. 판(버전)은 여기 적지 않는다: 판의 정본은 아래 "판 고정"의 파일이고,
기술별 현황표는 [docs/technology-stack.md](./docs/technology-stack.md) 다(일부 칸은 생성기가 쓴다).

## 언어와 쓰임

| 언어·도구 | 어디에 |
|---|---|
| Rust | 모든 백엔드 서비스, 수집기, 레이크하우스 발행기, 검증 도구(`tools/xtask`) |
| TypeScript | 공짱 웹(Next.js·React), 더니어 웹(Next.js·React), 엣지 Worker(Cloudflare Workers) |
| Python | Dagster 오케스트레이션(`orchestration/foundation_dagster`), 생성기·가드·CI 스크립트 |
| SQL | 영역 DB 마이그레이션(PostgreSQL·PostGIS), DuckDB 변환 |
| OpenTofu | AWS·Cloudflare 인프라(`infra/`) |

- 계산은 Rust 발행기 안의 DuckDB 가 한다. 표는 Iceberg(R2), 카탈로그는 Lakekeeper REST 다.
- 상태·재시도·파티션·백필·신선도는 Dagster 기본 기능을 쓴다. 같은 일을 우리 코드로 만들지 않는다.
- 원천에 묻는 속도는 원천의 답으로 정한다(`foundation-provider-pace`). 고정 간격으로 쉬지 않는다.

## 판 고정

| 무엇 | 정본 |
|---|---|
| Rust 툴체인 | `rust-toolchain.toml` |
| 언어·런타임·패키지 관리자 판 | `tools/technology-versions.contract.json` (`scripts/catalog/sync-technology-versions.py` 가 나머지에 쓴다) |
| 컨테이너 이미지 | `tools/technology-versions.contract.json` `container_images` (Renovate 가 모든 사본을 함께 올린다) |
| CLI 바이너리(lychee 등) | `aqua.yaml` |
| Rust 의존 | 각 영역 `Cargo.toml`·`Cargo.lock` (라이선스·보안은 `deny.toml`) |
| JS 의존 | 각 `package.json`·`pnpm-lock.yaml` |

새 판을 들일 때는 정본 하나를 고치고 생성기로 퍼뜨린다. 같은 도구의 두 번째 판을 따로 두지 않는다.

## 코드 모양

- 식별자는 영어, 사람이 읽는 문서·커밋 제목·화면 글은 한국어. 둘의 대응은 [GLOSSARY.md](./GLOSSARY.md) 다.
- Rust 는 `rustfmt` 와 `clippy -D warnings`, Python 은 `ruff`, 셸은 `ShellCheck`, 마이그레이션은 `squawk`,
  TypeScript 는 `biome`. 저장소 고유 규칙은 `tools/semgrep/rules/` 다.
- 주석은 코드가 보여 주지 못하는 "왜"만 쓴다. 결정 번호(`ADR-NNNN`)를 새로 달지 않는다.
- 값 객체(`Pnu`, `BusinessNumber` 등)는 만들 때 검증하고, 검증되지 않은 문자열로 영역 경계를 넘기지 않는다.
- 서비스의 HTTP 계약은 코드에서 생성한다(utoipa → `generated/openapi/*.json` → TypeScript 타입). 손으로 맞추지 않는다.
- 시험 자료는 합성 값만 쓴다. 실제 PNU·주소·개인정보는 넣지 않는다.
