---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-12-17
---

# 파운데이션 플랫폼

산업단지·필지·건물·제조사 정본 데이터의 단일 출처 플랫폼. 공공데이터 수집,
Bronze/Silver/Gold 레이크하우스, 정규화, 카탈로그 API 와 공간·서빙 자산(PBF 타일,
PNU별 문서)을 소유한다. perfectory 모노레포의 `platforms/foundation-platform` 영역이며,
제품(공짱)은 공개된 HTTP 계약·이벤트로만 소비한다. 직원·서비스 인증·인가는
`platforms/identity-platform` 소유 — 아이덴티티 DB 를 직접 읽지 않고 공개된 계약만 쓴다.

## 책임 트리

```text
foundation-platform/
├── crates/collection/       공공데이터 수집·Bronze
├── crates/catalog/          카탈로그 원장·계약
├── crates/lakehouse/        Silver/Gold 처리 경계
├── crates/normalization/    Foundation 검토·적용
├── crates/stewardship/      자동 도출이 못 정한 검토 항목의 steward 결정
├── crates/publisher/        outbox-publisher 레인 라이브러리 (루트 ADR-0200)
├── services/foundation-api  published HTTP API
├── services/foundation-outbox-publisher  수집·outbox 운영 CLI
├── services/foundation-*-gateway         Cloudflare Worker 서빙 관문 (by-pnu·map-edit·profile·tile)
├── orchestration/           Dagster 정의·작업 목록
└── infra/                   DB·lakehouse·AWS·엣지 구성
```

상세 문서는 [Foundation 문서 지도](./docs/README.md)와
[전체 문서 색인 생성 안내](../../docs/README.md)에서 찾는다.

## 워크스페이스

Cargo 워크스페이스 멤버의 정본은 [`Cargo.toml`](./Cargo.toml) `[workspace].members` 다. 이 문서는
목록을 베끼지 않는다(베낀 목록은 지운 `crates/ops` 를 남기고 새 크레이트를 빠뜨렸다).

Cargo 워크스페이스 밖: `services/foundation-provider-acquisition-worker`(Python)와
`services/foundation-{by-pnu,map-edit,profile,tile}-gateway`(TypeScript Worker, 각자 `package.json`).

## 로컬 개발

Rust 버전은 `tools/technology-versions.contract.json` 의 `rust_toolchain` 이 정본이고, 모노레포 루트
`rust-toolchain.toml` 단일 핀이 자동 적용된다(영역 안에 도구 사슬 파일을 만들지 않는다). Docker Desktop 이 필요하다.

```bash
cp .env.example .env   # placeholder를 로컬 시크릿으로 교체
docker compose up -d   # Postgres+PostGIS(127.0.0.1:15434)·Valkey — bootstrap→migrate→grants→finalize→api
```

compose 스택이 마이그레이션과 최소 권한 역할 부여(foundation_migrator/foundation_api)까지
한다. 이미지 태그·다이제스트는 `tools/technology-versions.contract.json` 의 `container_images` 가
정본이다. 사후 조건 검사를 포함한 점검 기동:

```bash
bash scripts/compose-smoke.sh -- start-api
```

compose 파일은 `docker-compose.yml`(로컬 개발 스택)과 `compose.*.yml` 이다. 각 파일의 용도와
실행 방법은 그 파일의 머리 주석이 정본이다.

## 검증

CI 와 같은 형식·clippy·시험 (Docker 필요, 모노레포 루트에서):

```bash
bash scripts/verify/cargo-verify.sh platforms/foundation-platform
```

## 문서 라우팅

- [AGENTS.md](./AGENTS.md) — AI 에이전트 규칙 (영역 경계·Bronze 설계 정본·Cargo 빌드 정본)
- [docs/adr/](./docs/adr/) — 영역 결정 기록
- [docs/openapi/](./docs/openapi/) — 공개 계약(파일 목록은 그 디렉터리)
- [docs/runbooks/](./docs/runbooks/) — 운영 런북
- [docs/adr/0029-runtime-environment-backend-separation.md](./docs/adr/0029-runtime-environment-backend-separation.md) — 로컬·CI·스테이징·운영 백엔드 경계
- [docs/runbooks/runtime-environment-separation.md](./docs/runbooks/runtime-environment-separation.md) — R2 환경 런북
- [루트 ADR-0007](../../docs/adr/0007-public-code-private-operations-boundary.md) — 공개 코드와
  비공개 역사·운영 증거의 경계
