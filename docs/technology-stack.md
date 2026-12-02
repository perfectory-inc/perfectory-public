---
status: current
owner: repository-maintainers
doc_type: reference
last_reviewed: 2026-12-02
---

# perfectory 역할별 기술 스택·환경 기준표

이 문서는 모노레포에서 **무슨 역할에 어떤 기술을 쓰는지**, 그리고 그 역할이
local/CI/staging/production에서 어떤 backend를 바라보는지를 한 곳에 고정한다.
실제 코드·manifest·Compose·ADR과 충돌하면 실제 정의가 우선이며, 이 문서는 그 drift를
찾아내고 변경 절차를 강제하는 기준표다.

## 운영 원칙

1. 같은 역할은 하나의 canonical 기술과 버전만 사용한다.
2. local/CI/staging/production의 차이는 endpoint, credentials, tenancy, capacity뿐이다.
3. 다른 major/minor 버전이나 다른 제품을 쓰려면 먼저 ADR·호환성 검증·마이그레이션을 남긴다.
4. `Redis`라는 환경변수·crate명은 Redis wire protocol client 계약일 뿐, runtime 제품은
   Valkey 다.
5. `local/CI 전용`과 `production 선정·배선 완료`를 같은 상태로 기록하지 않는다.

출시 전 임시 운영 정책: 개발자 PC에서 실행하더라도 현재 private `.env.local`은
`FOUNDATION_PLATFORM_RUNTIME_ENV=production`으로 명시하고, 이미 존재하는 production R2와
Iceberg REST 카탈로그를 공유한다. `FOUNDATION_PLATFORM_EXECUTION_CONTEXT=developer`와
`FOUNDATION_PLATFORM_PRELAUNCH_SHARED=1`도 함께 요구한다. 이는 `local` 환경의 정의를 바꾸는 것이 아니다. Postgres,
Valkey, Kafka, Identity, Spark/Trino compute처럼 실제 production endpoint가 레포에 없는
백엔드는 로컬 구성을 유지하며, 주소를 추측해 운영에 연결하지 않는다. 외부 출시 전에
`runtime=local`과 전용 dev R2로 되돌리고 나머지 비운영 백엔드도 분리한다.

상태는 다음처럼 표시한다.

- **실행 중**: 코드/Compose/manifest에 실제 호출 경로가 있다.
- **로컬·CI 전용**: 개발·계약 테스트에만 연결되어 있다.
- **계획·미연결**: adapter/template/ADR은 있으나 production provider와 배선이 없다.

## 1. canonical 버전 기준

| 역할 | canonical 기술(버전은 계약이 소유) | 근거·현재 상태 |
|---|---|---|
| Rust backend/toolchain | Rust (`tools/technology-versions.contract.json` 의 `rust_toolchain`) | 루트 `rust-toolchain.toml`, Docker builder, `docs/adr/0001`가 단일 기준. 실행 중 |
| HTTP backend | Axum, Tokio — 판은 각 Cargo workspace 가 소유 | 네 플랫폼의 API/worker Cargo manifest. 실행 중 |
| JavaScript runtime | Node — 정확한 판은 [technology-versions.contract.json](../tools/technology-versions.contract.json)만 소유 | `.nvmrc`·CI `node-version`·package `engines`가 계약 값과 일치하는지 guard가 대조 (ADR-0097) |
| JavaScript package manager | pnpm — 정확한 판은 [technology-versions.contract.json](../tools/technology-versions.contract.json)만 소유 | `packageManager`가 계약 값과 일치하는지 guard가 대조 (ADR-0097) |
| Frontend core | Next.js, React/React DOM, TypeScript — 정확한 판은 [technology-versions.contract.json](../tools/technology-versions.contract.json)만 소유 | 매니페스트가 계약 값과 일치하는지 guard가 대조 (ADR-0097) |
| Frontend build/test | Tailwind, Vite, Vitest, Turborepo, Biome — 정확한 판은 [technology-versions.contract.json](../tools/technology-versions.contract.json)만 소유 | 매니페스트가 계약 값과 일치하는지 guard가 대조 (ADR-0097) |
| Relational database | PostgreSQL — 이미지 판은 [technology-versions.contract.json](../tools/technology-versions.contract.json) `container_images` 만 소유 | 모노레포 ADR 0001의 전역 규칙. 모든 Compose DB 이미지 통일 |
| Spatial database | PostGIS on PostgreSQL — 이미지 판은 [technology-versions.contract.json](../tools/technology-versions.contract.json) `container_images` 만 소유 | Foundation/Gongzzang/tile proof Compose 통일 |
| Static tile release toolchain | `martin-cp`, `mbtiles`, `pmtiles` | 버전·배포물·실행 파일·이미지 신원은 [`static-release-toolchain.contract.json`](../platforms/foundation-platform/config/static-release-toolchain.contract.json)만 소유 |
| Cache | Valkey (Redis protocol) — 이미지 판은 [technology-versions.contract.json](../tools/technology-versions.contract.json) `container_images` 만 소유 | Gongzzang ADR 0007 및 모든 앱 Compose 통일 |
| Edge 게이트웨이(데이터 전달) | Cloudflare Workers(module Worker, Wrangler) — 이름·호스트·캐시 헤더·CPU 한도는 [r2-connections.contract.json](../platforms/foundation-platform/config/r2-connections.contract.json) 만 소유 | 타일·by-PNU·프로필·지도 편집 Worker 가 비공개 R2 를 읽어 낸다. 모양과 결정은 [전달 계층](./architecture/edge-delivery.md). 실행 중 |
| CDN 앞문 | Amazon CloudFront(별도 AWS 계정, OpenTofu `hashicorp/aws`) — 문·캐시 정책·예산은 [cdn-front-door.contract.json](../platforms/foundation-platform/config/cdn-front-door.contract.json) 만 소유 | 한국 방문자가 읽는 문(타일·카탈로그·미리보기)을 서울 엣지에서 받고 원점 Worker 의 `Cache-Control` 을 따른다. [전달 계층](./architecture/edge-delivery.md), 루트 ADR-0461·0470. 실행 중 |
| Object storage | Cloudflare R2, S3 API | `aws-sdk-s3` adapter. 출시 전에는 private 설정으로 production R2 공유; 이후 dev R2 분리. MinIO 미채택 |
| C2 broker | Redpanda — 이미지 판은 [technology-versions.contract.json](../tools/technology-versions.contract.json) `container_images` 만 소유 | Foundation 실브로커 시험 compose 전용(Intelligence 백본은 루트 ADR-0589 로 지움) |
| C2 schema registry | Karapace — 이미지 판은 [technology-versions.contract.json](../tools/technology-versions.contract.json) `container_images` 만 소유 | Foundation 실브로커 시험 compose 전용(Intelligence 백본은 루트 ADR-0589 로 지움) |
| Lakehouse compute | DuckDB(Rust 발행기 안) — 모든 변환과 조회·검사. Spark — Iceberg 표 유지보수와, 아직 옮기지 않은 변환(장부: [lakehouse-engine.contract.json](../platforms/foundation-platform/infra/lakehouse/contracts/lakehouse-engine.contract.json) `engines.spark_sessions`). DuckDB 가 R2 의 Bronze 와 Iceberg 를 읽는 확장(httpfs·avro·iceberg)은 실행 중 내려받지 않고 릴리스가 싣는다 — 판과 다이제스트는 [duckdb-extensions.contract.json](../platforms/foundation-platform/infra/lakehouse/contracts/duckdb-extensions.contract.json). Trino — 독자가 옮겨 갈 때까지. 이미지 판은 [technology-versions.contract.json](../tools/technology-versions.contract.json) `container_images` 만 소유 | Foundation lakehouse Compose. 역할은 [ADR-0559](./adr/0559-duckdb-in-the-publisher-runs-every-transform-and-query-spark-keeps-only-table-maintenance-and-a-transform-moves-only-on-an-engine-equality-verdict.md) |
| 층 자료 임시 그룹 처리 | DuckDB — 정확한 crate 버전은 [Foundation Cargo workspace](../platforms/foundation-platform/Cargo.toml)가 소유 | 기존 Rust 정규화에 완전한 건물 그룹을 전달. 영속 원장 아님. [ADR-0127](./adr/0127-floor-duckdb-staging-preserves-normalization-and-native-resource-contracts.md), 기존 Cargo 검증 경로에서 검사하며 운영 설치·실행은 별도 확인 |
| Unix 입력 파일 열기 | [rustix](https://github.com/bytecodealliance/rustix) — 버전은 Foundation Cargo workspace/lockfile 소유 | 파일 교체 중에도 no-follow·nonblocking open을 보장. 직접 syscall/OS 숫자 상수를 만들지 않음 |
| Lakehouse table/catalog | Iceberg Spark runtime — 판과 최소 판은 [lakehouse-engine.contract.json](../platforms/foundation-platform/infra/lakehouse/contracts/lakehouse-engine.contract.json) `iceberg` 만 소유, R2 REST catalog 설정 | 자격증명 주입 시 실행; 기본 Compose는 shell |
| SQL transform | 발행기 안의 DuckDB(루트 ADR-0559) — SQL 프레임워크는 두지 않는다(루트 ADR-0588) | 변환은 Dagster 파티션 + `code_version` |
| Observability | Prometheus, Alertmanager — 이미지 판은 [technology-versions.contract.json](../tools/technology-versions.contract.json) `container_images` 만 소유; tracing/OpenTelemetry/Sentry adapters | Compose/manifest 실행 경로 확인 |
| Identity provider | Zitadel local image — 이미지 판은 [technology-versions.contract.json](../tools/technology-versions.contract.json) `container_images` 만 소유 | local Compose만 실행 중; production provider/version 배선 미완료 |

## 1.1 채택 애플리케이션 라이브러리 — 직접 만들기 전에 여기부터 본다

§1이 런타임·툴체인 버전을 고정한다면 이 표는 **필요가 생겼을 때 무엇에 손을 뻗는지**를 고정한다.
[AGENTS.md 해결 접근 순서](../AGENTS.md) 4·5항(오픈소스 우선, 커스텀은 마지막 수단)은 이미
규칙으로 있었지만 **명단이 없었다.** 매번 스스로 찾아보라는 규칙은 지켜지지 않았고, 실제로
`products/gongzzang/apps/web/lib/panel/panel-entry-view.tsx`에 error boundary를 직접
구현한 클래스가 들어와 있다. 이 표가 그 빈자리다.

| 이 필요가 생기면 | 이것을 쓴다 | 직접 만들면 생기는 일 |
|---|---|---|
| `debounce`, `throttle`, `groupBy`, `chunk`, deep clone/equal 같은 범용 유틸리티 | [es-toolkit](https://github.com/toss/es-toolkit) `1.51.0` | 같은 함수가 파일마다 조금씩 다르게 존재하고, 어느 것이 맞는지 판정할 SSOT가 없다 |
| error boundary, Suspense 경계, loading flash 방지, client-only 렌더 | [@suspensive/react](https://github.com/toss/suspensive) `3.21.3` | 클래스 컴포넌트로 boundary를 매번 새로 짠다. reset·selective catch·중첩 boundary는 대개 빠진 채로 남는다 |
| 모달·다이얼로그·시트를 여닫고 결과를 돌려받기 | [overlay-kit](https://github.com/toss/overlay-kit) | 화면마다 `isOpen` state와 콜백이 흩어지고, 오버레이 UI가 그것을 띄운 화면에 묶여 재사용이 안 된다 |
| 노드·간선 그림(파이프라인 지도, 계보)과 그 자동 배치 | [@xyflow/react](https://github.com/xyflow/xyflow) `12.12.0` 위에 [elkjs](https://github.com/kieler/elkjs) `0.12.0`(layered) — root ADR-0188 | 좌표를 손으로 계산하는 배치가 화면마다 생기고, 순환·떨어진 노드·단계 열 순서에서 조용히 틀린다 |
| Iceberg 표에 데이터 스냅샷을 커밋(매니페스트·매니페스트 목록·커밋 본문·충돌 재적용) | [apache/iceberg-rust](https://github.com/apache/iceberg-rust)(`iceberg`·`iceberg-catalog-rest`·`iceberg-storage-opendal` 의 S3 만; 정확한 판은 [Foundation Cargo workspace](../platforms/foundation-platform/Cargo.toml)가 소유) — 발행기의 `lakehouse_data_commit` 하나만 부른다. 추가(append)만 한다. root [ADR-0560](./adr/0560-the-publisher-commits-duckdb-staged-parquet-with-iceberg-rust-fast-append-and-only-tables-whose-commit-is-an-append-move-off-spark.md) | Avro 매니페스트·순번·요약 집계·낙관적 커밋 재시도를 손으로 다시 만들게 된다. 읽기와 태그·가지 옮기기는 지금의 `iceberg_rest_catalog.rs`·`lakehouse_snapshot_scan` 그대로다 |
| JSON 문서를 JSON Schema(스키마 레지스트리의 draft 2020-12 파일)로 검증 | [jsonschema](https://github.com/Stranger6667/jsonschema) `0.62.0`(Rust, MIT, 기본 기능 없이 — 원격·파일 참조를 읽지 않는다) — 넘겨받기 판정이 후보 문서마다 부른다. root [ADR-0564](./adr/0564-a-gold-of-row-versions-is-born-as-its-own-versions-table-beside-the-replaced-one-and-its-current-row-rule-is-rendered-once-in-the-contract-artifact.md) Revision 2026-11-22(둘째) | `type`·`required`·`pattern`·`enum` 을 손으로 걷는 검사기가 생기고, `pattern` 의 ECMA-262 정규식과 `integer`(소수점 0 의 실수도 정수) 같은 규격의 구석에서 조용히 틀린다 |
| 원천(공공 API·웹사이트)에 묻는 속도: 스로틀·시간 초과·끊긴 연결이면 늦추고 `Retry-After` 를 지킨다 | AWS SDK 적응형 재시도 모드의 CUBIC 토큰 버킷 — aws-smithy-runtime `1.16.2` 의 `client_rate_limiter.rs` 를 그대로 들여온 `foundation-provider-pace::ProviderRate`(Apache-2.0, 그 크레이트는 그 두 메서드를 공개하지 않는다). HTTP 답은 `outbound-http-infrastructure` 의 `execute_paced`·`record_response` 가 읽는다. root [ADR-0629](./adr/0629-a-collector-asks-each-provider-api-at-an-adaptive-rate-set-by-the-provider-s-answers-never-a-fixed-spacing-and-uses-the-provider-s-whole-quota.md) | 원천마다 손으로 고른 고정 간격(500 ms·5 초·15 초)이 생기고, 그 숫자가 run 을 몇 시간 늘린다(2026-12-01 공매 6,212 초). 지킴이 `collectors-wait-only-on-the-provider` 가 수집기의 `sleep` 을 거부한다 |
| 원천 하나에 동시에 보내는 요청 수(AIMD) | [tower-resilience-core](https://github.com/joshrotenberg/tower-resilience) `0.14.0` 의 `AimdController`(MIT/Apache-2.0, 기본 기능 없이) 위의 `foundation-provider-pace::InFlight` — root ADR-0629 | 넓히고 줄이는 규칙을 레인마다 다시 짠다(법원경매의 옛 `Pace`) |
| 초성 검색, 조사(은/는·이/가) 자동 선택, 한글 분해·조합 | [es-hangul](https://github.com/toss/es-hangul) | 자모 배열과 유니코드 산술을 손으로 적게 된다. 한국어가 1차 언어인 제품에서 가장 조용히 틀리는 자리다 |
| 서버가 받은 Zitadel JWT 의 서명 확인(API·identity·Foundation) | [jsonwebtoken](https://github.com/Keats/jsonwebtoken) `11.1` 의 `jwk::JwkSet`·`DecodingKey::from_jwk`, 영역마다 검증기 하나(영역 간 Cargo 의존 금지라 영역마다 하나): 발견 문서의 `jwks_uri`, 모르는 `kid` 는 최소 간격 뒤에만 다시, 받기는 한 번에 하나. 값과 검증기 목록은 `tools/token-verification.contract.json`, 지킴이 `one-jwks-verifier` 가 다른 곳의 JWKS 받기를 거부한다. 시험 키는 시험이 돌 때 만든다(지킴이 `no-committed-private-key`) | 영역마다 손으로 짠 캐시가 갈라져 모르는 `kid` 마다 IdP 를 부르고(2026-12-02 감사), 시험용 개인 키가 PEM 머리를 나눠 비밀 스캐너를 피한 채 커밋된다 |
| 웹 로그인(OIDC 인가 코드·PKCE·갱신·로그아웃)과 받은 JWT 의 서명 확인 | [oauth4webapi](https://github.com/panva/oauth4webapi) `3.8.9` — 인가·로그아웃·폐기(RFC 7009) 주소는 발견 문서에서 읽는다; [jose](https://github.com/panva/jose) `6.2.19` `jwtVerify`·`createRemoteJWKSet`(모르는 `kid` 는 마지막으로 받은 뒤 쿨다운이 지나야 다시 받는다). 서명 확인 없이 claim 을 읽는 `decodeJwt` 는 Biome 이 거부한다 | IdP 경로를 손으로 쓰면 옮길 때 조용히 깨지고, payload 를 손으로 풀어 읽은 `jti` 가 거부 목록·감사 기록에 들어간다(2026-12-02 W123) |

운영 규칙:

1. **버전은 첫 도입 시점에 이 표에 고정한다.** 표의 버전은 manifest 범위가 아니라 lockfile의
   정확한 해소 버전이다. `@suspensive/react`는 manifest의 `^3.21.3`이 lockfile에서 `3.21.3`으로
   해소된 첫 도입 상태이며 React peer 범위는 `^18 || ^19`다. `es-toolkit`은 `apps/web`의
   `^1.51.0`이 lockfile에서 `1.51.0`으로 해소된 첫 도입 상태이며, 런타임 의존성도 peer 의존성도
   없다. 남은 두 라이브러리는 아직 어느 manifest에도 없으므로 첫 도입 커밋이 그 정확한 버전을
   표에 더한다. `overlay-kit` peer 범위는 `^16.8 || ^17 || ^18 || ^19`, `es-hangul`은 런타임
   의존성이 없고, 넷 다 MIT다.
2. **같은 역할의 두 번째 라이브러리는 들어올 수 없다.** Biome `noRestrictedImports`가 그 import를
   오류로 거부한다. 거부 목록은 [`tools/biome/one-library-per-role.jsonc`](../tools/biome/one-library-per-role.jsonc)
   하나이고, 모든 JS/TS 패키지의 `biome.json`이 그것을 `extends`한다.
3. **표를 바꾸는 것이 결정이다.** 다른 것을 쓰려면 이 표와 거부 목록을 같은 커밋에서 함께 고친다.
   리뷰에서 라이브러리 선택을 매번 다시 논쟁하지 않기 위한 표다.

### AI 도구용 1차 자료

이 표의 목적은 "직접 만들기 전에 있는지 본다"이고, 그 확인은 라이브러리가 스스로 제공하는
1차 자료로 한다. 사용법 예제를 이 저장소에 베껴 오지 않는다 — 베낀 순간 낡기 시작하고,
[AGENTS.md 최상위 원칙](../AGENTS.md) 2항이 금지하는 지식 복제가 된다. 2026-08-11에 실제로
응답을 확인한 것만 적는다.

| 라이브러리 | 제공되는 것 |
|---|---|
| es-toolkit | Agent Skill (`npx skills add toss/es-toolkit`) — `guide`·`recommend`·`migrate`. Claude Code는 `/plugin marketplace add toss/es-toolkit` 후 `/plugin install es-toolkit@es-toolkit-plugin`. 문서 색인 `https://es-toolkit.dev/llms.txt`, 전문 `https://es-toolkit.dev/llms-full.txt` |
| @suspensive/react | 문서 색인 `https://suspensive.org/llms.txt` |
| overlay-kit | 문서 전문 `https://overlay-kit.slash.page/llms-full.txt` |
| es-hangul | 해당 경로 없음(404). `https://es-hangul.slash.page` 문서를 직접 본다 |

es-toolkit의 `recommend`는 이 표가 노리는 행동 그 자체다 — 필요를 말하면 이미 있는 함수를
알려준다. 다만 Agent Skill 설치는 저장소가 아니라 각자의 도구 환경에 남는 변경이라
`docs/technology-stack.md`가 강제할 수 없다. 그래서 여기서는 **어디에 있는지**만 고정하고,
설치 여부는 각 작업자가 정한다.

## 2. 역할별 환경 매트릭스

| 역할/소유자 | local | CI | staging | production | 상태 |
|---|---|---|---|---|---|
| 공공 source HTTP / Foundation | `reqwest` + rustls로 VWorld/data.go.kr/hub.go.kr/rt.molit 호출 | mock/fixture 또는 보호된 live smoke | 같은 HTTP adapter + staging credentials | 같은 HTTP adapter + production credentials/quota | 실행 중. provider credential은 환경별 |
| Bronze raw bytes / Foundation | 기준은 원격 dev R2지만 출시 전 private 설정은 production R2 공유 | 보호된 live smoke는 전용 CI R2, credential-free smoke는 logging adapter | 전용 staging R2 bucket | 전용 production R2 bucket | 실행 중. `FOUNDATION_PLATFORM_RUNTIME_ENV`와 bucket guard가 강제 |
| Bronze ledger / Foundation | PostgreSQL + SQLx | ephemeral PostgreSQL | staging PostgreSQL | production PostgreSQL | 실행 중. DB endpoint만 변경 |
| outbox/event ledger / Foundation | PostgreSQL outbox + 선택형 Kafka 전달기 + 기존 웹훅/로그 전달기 | 고정 Redpanda/Karapace 실브로커 + Postgres round-trip + outage 계약 테스트 | 관리형 Kafka 호스트와 인증정보 필요 | 관리형 Kafka와 주제/권한 운영 필요 | Kafka는 명시적으로 켤 때만 사용하며 Postgres outbox가 원장; 운영 전 `kafka-integration` 게이트 필수 |
| collection JobBus / Foundation | 실행 중인 hub.go.kr bulk collector가 PostgresJobBus claim/ack를 사용 | 메모리/fixture + 폐기 가능한 Postgres 계약 테스트 | staging PostgreSQL을 쓰는 같은 adapter | production PostgreSQL을 쓰는 같은 adapter | 레거시 API executor는 비활성화했고 dry-run은 의도적으로 DB/JobBus를 건너뜀 |
| Silver handoff / Foundation | Spark/Python fixture·JSONL/Parquet | 결정론적 fixture 작업 | Spark batch runtime + R2/Iceberg 자격증명 필요 | 관리형 Spark 호환 runtime + R2/Iceberg | batch 코드는 있으나 실제 backend 종단 간 증거는 제한적 |
| Gold projection / Foundation | 발행기 안의 DuckDB + 공통 판 드라이버(`kind_versions_build`, 루트 ADR-0615·ADR-0622) | 레인의 SQL fixture 시험(`cargo test`) | 같은 발행기 + R2/Iceberg 읽기 자격증명 | 같은 발행기 + R2/Iceberg 읽기 자격증명 | 판 표는 발행기가 짓는다; 남은 Spark Gold 작업은 엔진 장부(`lakehouse-engine.contract.json`)가 센다(dbt 는 루트 ADR-0588 로 지움) |
| Iceberg/Trino query / Foundation | Trino shell; R2 catalog 속성을 주입하면 실제 조회 | 자격증명 없는 shell 또는 보호된 R2 | R2 catalog + staging 자격증명 | R2 catalog + production 자격증명 | Compose만으로 backend 연결은 증명되지 않음 |
| 데이터 전달(edge) / Foundation | `wrangler dev --local` + local R2(각 게이트웨이 `verify:local`) | workerd 시험·생성 구성 drift 검사(`config:check`), `tofu test` 모의 프로바이더 | 미리보기 Worker·레인(`*-preview`) | Cloudflare Worker custom domain, 문 셋은 서울 CloudFront 앞문 뒤 | 실행 중. 경로·압축·캐시 수명은 [전달 계층](./architecture/edge-delivery.md) |
| Catalog publish / Foundation | 기준은 dev R2 + local Postgres지만 출시 전 private 설정은 production R2/catalog 공유 | logging/protected smoke | staging R2/Postgres | production R2/Postgres | code path 실행 중, production rollout gate 필요 |
| normalization proposal / Intelligence | local PostgreSQL workflow + mock/provider gateway | mock or explicit protected LLM lane | LLM provider credentials 필요 | LLM provider/quotas/approval policy 필요 | proposal adapter/worker 존재, provider standard 미선정 |
| normalization review/apply / Foundation | review/apply against local Postgres | fixture DB | staging approval gate | production approval gate | Foundation write authority; Intelligence write 권한 없음 |
| C2 event broker / Foundation | 개발·검증은 Redpanda; 운영은 관리형 Kafka 호환 브로커 | Redpanda/Karapace 실브로커 계약 테스트 + Postgres outbox live gate | 운영 브로커 주소·인증·주제 권한 필요 | 운영 브로커·보존·권한 정책 필요 | 로컬 Redpanda는 운영 대체가 아니며 Foundation 전달기는 선택형; Kafka 원장은 Postgres outbox |
| C2 schema registry / Foundation | 개발·검증은 Karapace; 운영은 관리형 호환 등록소 | Karapace 계약·실등록 테스트 | 운영 등록소 주소·인증 필요 | 운영 등록소와 호환성 정책 필요 | 개발용과 운영용을 같은 이름으로 섞지 않음 |
| Identity / Auth | Zitadel + PostgreSQL + Valkey Compose | mock/protected identity tests | Zitadel deployment/issuer 필요 | Zitadel deployment/issuer 필요 | local IdP 실행, production 배선 미완료 |
| App cache/session / Gongzzang | Valkey; code env is `REDIS_URL` | test fixture or isolated cache | managed Valkey endpoint | managed Valkey endpoint | runtime version 통일, endpoint만 변경 |
| Search | PostgreSQL 전문검색(`simple`) 신호 3종(형태소·원문·제목) + `lindera` `5.1` 한국어 형태소(mecab-ko-dic), RRF(k=60) 융합; Meilisearch ADR only | 인메모리·Postgres 공유 계약 테스트 | provider 미선정 | provider 미선정 | 비계 테넌트 한정. HTTP route 없음. 벡터·재순위 없음. 결과 조립은 출처별 상한 3 + 이웃 문맥. 근거는 [ADR-0003](../platforms/intelligence-platform/docs/adr/0003-korean-morphology-in-rust.md)·[ADR-0004](../platforms/intelligence-platform/docs/adr/0004-retriever-fusion-over-a-single-scorer.md)·[ADR-0005](../platforms/intelligence-platform/docs/adr/0005-result-assembly-diversity-and-context.md) |
| Embedding/LLM | developer-owned gateway/Ollama tools | mock/protected lane | provider credentials 필요 | provider/모델/비용 정책 미선정 | 계획·미연결 |
| Metrics/alerts | Prometheus + Alertmanager Compose | CI smoke/metrics checks | managed scrape/alert target 필요 | managed scrape/alert target 필요 | local Compose 실행, production target 별도 |

## 3. 제품·플랫폼 소유권

| 소유자 | 애플리케이션 | canonical data/backend |
|---|---|---|
| Gongzzang | Rust/Axum API·worker, Next.js web | PostgreSQL/PostGIS, Valkey, listing R2 namespace |
| Foundation | collection, Bronze, Catalog, normalization apply, lakehouse control | PostgreSQL/PostGIS ledger, R2 raw/object, Iceberg/Spark/Trino contracts |
| Identity | identity-api, policy worker, provisioner/migrator | PostgreSQL identity schema, Zitadel issuer contract |
| Intelligence | intelligence-api/worker, proposal normalization | PostgreSQL workflow state, Valkey-compatible rate-limit adapter, Foundation proposal contract |

플랫폼 간 직접 DB/Cargo path 결합은 금지하고 published HTTP/event contract만 사용한다.

## 4. 현재 남은 미통합·미선정 항목

전체 실행 순서와 완료 조건은
[`production-readiness.md`](./roadmap/production-readiness.md)를
SSOT로 사용한다. 이 표는 기술 현황을, 로드맵은 실제 다음 작업과 운영 게이트를 관리한다.

버전 혼용은 현재 canonical 기준으로 정리했지만 다음은 “버전 문제”가 아니라 아직 운영
선택·배선이 끝나지 않은 항목이다.

1. Production Kafka broker, schema registry, topic ownership, ACL, deployment가 없다.
   Redpanda/Karapace local compose가 운영 Kafka 생산을 의미하지 않는다.
2. (지움) dbt 프로젝트는 아무도 돌리지 않아 루트 ADR-0588 로 지웠다.
3. R2/Iceberg Compose는 credential-less shell을 띄울 수 있을 뿐 실제 catalog backend 연결을
   증명하지 않는다.
4. Production Zitadel/LLM/search provider는 issuer, model, quota, secret wiring이 확정되지 않았다.
5. `Postgres 16`에서 17로 바뀐 기존 로컬 데이터 볼륨은 자동 재사용하지 않는다. 백업 후
   disposable volume 또는 공식 major-upgrade 절차를 사용한다.

## 5. 기계적 가드·변경 절차

- `scripts/guard/technology-version-consistency.sh`가 tracked Compose/Dockerfile/package
  정의의 canonical DB/cache/frontend runtime 버전을 검사한다.
- 같은 guard가 `tools/technology-versions.contract.json`의 `rust_toolchain` 하나를 읽어
  `rust-toolchain.toml`, 모든 Cargo.toml `rust-version`, Docker builder의 `rust:` 태그를 검사한다.
- 같은 guard가 `cargo_version_requirements`(여러 Cargo 워크스페이스가 함께 쓰는 크레이트, 예: `utoipa`)를 읽어
  모든 Cargo.toml의 리터럴 요구 버전이 그 값과 같은지 검사한다(루트 ADR-0256).
- Biome `noRestrictedImports`([`tools/biome/one-library-per-role.jsonc`](../tools/biome/one-library-per-role.jsonc))가
  canonical 유틸리티 라이브러리 옆에 같은 역할의 두 번째 라이브러리를 import 하는 것을 거부한다.
  gongzzang은 `pnpm biome check .`(frontend CI), 더니어 화면과 Foundation 게이트웨이는 각 패키지의
  `lint` 스크립트(`cargo xtask verify`)가 돌린다. 산문·주석·manifest 값에는 반응하지 않으므로 이
  문단처럼 이력을 적을 수 있다. 손으로 쓴 `debounce`를 라이브러리 것으로 바꾸라는 쪽은 기계가
  판정할 수 없어 리뷰 규칙으로 남는다 — **새 유틸리티가 필요하면 직접 구현하기 전에 es-toolkit에
  있는지 먼저 본다.**
- `technology-version-consistency` guard와 self-test는 `scripts/guard/monorepo-guard.sh`를 통해 기존 CI 검증 SSOT에 포함된다.
- 새 버전 도입은 이 문서 갱신 → ADR/마이그레이션 → local/CI/staging 검증 → production rollout
  순서로 한다. Compose에 임의의 두 번째 버전을 추가하지 않는다.
- Foundation의 환경/bucket policy는
  [`ADR 0029`](../platforms/foundation-platform/docs/adr/0029-runtime-environment-backend-separation.md)와
  [`runtime_environment.rs`](../platforms/foundation-platform/crates/publisher/foundation-publisher-core/src/runtime_environment.rs)가 소유한다.

## 근거 파일

- [`docs/adr/0001-monorepo-governance-and-conventions.md`](./adr/0001-monorepo-governance-and-conventions.md)
- [`products/gongzzang/package.json`](../products/gongzzang/package.json), [`products/gongzzang/pnpm-lock.yaml`](../products/gongzzang/pnpm-lock.yaml)
- [`platforms/foundation-platform/docker-compose.yml`](../platforms/foundation-platform/docker-compose.yml)
- [`platforms/foundation-platform/compose.lakehouse.yml`](../platforms/foundation-platform/compose.lakehouse.yml)
- [`platforms/foundation-platform/docker/kafka-live.compose.yml`](../platforms/foundation-platform/docker/kafka-live.compose.yml)
