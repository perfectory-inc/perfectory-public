# TECH.md

기술 스택 + SSOT 맵. 세부 내용은 각 링크 참조.

> **프로젝트**: 산업용 부동산 정보 플랫폼 (옵션 A — 데이터 플랫폼).
> **AI 생성 텍스트 노출 없음**. 임베딩(검색 의미 매칭, Phase 3+)은 허용.
> **시장**: 한국만. **품질**: SSS 엔터프라이즈, 시간 무관, 비용은 돈만 고려.

---

## 1. 기술 스택 (확정)

| 영역 | 선택 | 결정 근거 |
|------|------|---------|
| 백엔드 언어 | **Rust** (`tools/technology-versions.contract.json` 의 `rust_toolchain`) | 모노레포 루트 `rust-toolchain.toml` 단일 기준 → GZ-ADR-0001 |
| 프론트엔드 | **Next.js 16 + React 19 + TypeScript 5.9.3** | 실제 workspace manifest 기준 → GZ-ADR-0003 |
| DB | **PostgreSQL 17 + PostGIS** | → GZ-ADR-0004 |
| HTTP 서버 | **Axum** + tokio | ADR-0001 |
| ORM/SQL | **SQLx** (compile-time SQL 검증) | ADR-0001 |
| 지도 | **Naver Maps SDK** (한국어/한국 시장) | ADR-0003 |
| 인증 IdP | **Zitadel** (Go, API-first, 가벼움) | → GZ-ADR-0005 |
| API 계약 | **REST + OpenAPI 3.1** (utoipa + openapi-typescript) | → GZ-ADR-0006 |
| 캐시 | **moka (L1) + Valkey (L2)** | → GZ-ADR-0007 |
| 검색 | **PostgreSQL FTS** (Phase 1) → **Meilisearch** (Phase 3) | (작성 예정) |
| 임베딩 | **Gemini Embedding 2 + pgvector** (Phase 3+) | → GZ-ADR-0011 |
| 모노레포 | **Cargo workspace + pnpm + Turborepo** | → GZ-ADR-0002 |
| 코드 스타일 | **Biome v2.4** (단독, 보안은 Semgrep+Snyk+gitleaks) | (작성 예정) |
| 관측성 | **Grafana + Prometheus + Loki + Tempo + Sentry + OTel** | → GZ-ADR-0008 |
| 본인인증 | **NICE 평가정보** (도입 시점은 sub-project 3) | |

---

## 2. 데이터 소스 (SSOT)

V-World·data.go.kr Catalog 원천은 Foundation Platform 이 소유하고 공짱은 그 계약으로만 소비한다.

| 소스 | 운영 기관 | 진입점 |
|------|----------|-------|
| V-World | 공간정보산업진흥원 | api.vworld.kr (REST/WMS/WFS) |
| 법제처 | 법제처 | open.law.go.kr Open API |
| 공공데이터포털 | 행정안전부 | data.go.kr REST |
| NICE 본인인증 | NICE 평가정보 | (CP 등록 후) |
| Naver Maps | 네이버 클라우드 | maps.apigw.ntruss.com |

---

## 3. 좌표계 (SRID)

| SRID | 용도 | 비고 |
|------|------|------|
| 4326 | WGS84 경위도 | **저장·입출력 표준** |
| 5179 | UTM-K | V-World 기본, 거리 연산 |
| 5186 | 중부원점 TM | 지적도 |
| 3857 | Web Mercator | 타일 렌더 |

**규칙**: DB 저장은 4326, 거리 연산은 5179, 타일은 3857. 변환 누락 차단 lint 룰 (sub-project 4+).

---

## 4. 모노레포 구조

```
gongzzang/
├── apps/web/                   TS / Next.js 사용자 사이트 (UI만, 비즈니스 로직 0)
├── services/gongzzang-api/     Rust HTTP API 서버 (Axum)
├── crates/                     Rust 라이브러리: <기능>-<층> (예: listing-domain), shared-kernel,
│                               gongzzang-persistence, gongzzang-outbox, repo-guard 등
├── packages/                   TS 라이브러리
│   ├── api-types/              OpenAPI 생성 타입
│   └── ui/                     디자인 토큰·기본 부품
├── infra/                      로컬 Docker·Zitadel·엣지 정책 생성물
├── migrations/                 sqlx migrate
├── scripts/                    CI·sqlx·웹 미리보기 스크립트
└── tests/                      부하 시험·마이그레이션 시험
```

### 의존성 방향

```
apps/*          → packages/*
services/*      → crates/*
crates/*-domain → crates/shared-kernel 만 (다른 기능 import 금지)
```

`crates/repo-guard` 가 `crates/<기능>-<층>` 이름과 묶음 폴더(`crates/domain`) 금지를 검사한다.

---

## 5. SSOT 매트릭스 (요약)

| 정보 | 진짜 SSOT | 사본 |
|------|---------|------|
| 사용자 데이터 | PostgreSQL `user` 테이블 | Valkey 8 세션 (Redis protocol) |
| 공공 API raw | DB `raw_response JSONB` | Valkey 8 캐시 (Redis protocol) |
| 비즈니스 규칙 | `crates/*-domain` Rust 코드 | 테스트, 문서 |
| API 계약 | Rust + utoipa | `openapi.json` (자동), TS 타입 (자동) |
| DB 스키마 | `migrations/*.sql` | Rust 타입 (sqlx 자동) |
| 도메인 용어 | 루트 `GLOSSARY.md` | 모든 코드/UI/문서 |

---

## 6. 비용 관리 계약

비용은 공개 문서의 고정 사용자 수나 출시 예산으로 결정하지 않는다. 환경별 트래픽,
저장량, 외부 API 호출량, 데이터베이스·compute profile을 입력으로 산정하고 실제 사용량과
청구 데이터로 갱신한다. 승인 예산과 현재 지출은 비공개 운영 증거로 관리한다.

| 비용 동인 | 산정 입력 |
|-----------|-----------|
| 트래픽 | 활성 세션, 요청/세션, peak factor |
| 저장소 | 저장 bytes, read/write 요청, egress, lifecycle |
| Compute/DB | instance profile, 실행 시간, 가용성 수준 |
| 외부 API | billable calls, 현재 단가, 포함 quota |

---

## 7. 환경 변수

→ [.env.example](./.env.example) 참조. 실제 키는 AWS Secrets Manager / Vault (sub-project 8).

---

## 8. 컴플라이언스 (계획)

- **PIPA** (한국 개인정보보호법): 처음부터 PII 분류 + 마스킹
- **ISMS-P** 인증: Phase 3 후반 (매출 발생 후)
- **SOC 2** Type II: B2B 진출 시 (Phase 4+)
- **공공데이터 라이선스**: 각 데이터셋별 이용허락범위 자동 검증
