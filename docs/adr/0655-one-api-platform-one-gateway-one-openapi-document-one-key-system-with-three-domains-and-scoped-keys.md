# ADR 0655: API 플랫폼 하나 — 게이트웨이·OpenAPI 문서·키 체계가 하나, 그 안에 도메인 셋(공개 데이터·매물·회원과 고객), 키는 범위를 가진다

- Status: Accepted — 설계 승인 코디네이터 2026-12-16(W143). 짓기는 2단계(12-24) 뒤, SSOT 다음(사장 우선순위 3).
- Date: 2026-12-16
- 근거: 사장 승인 방향(2026-12-09); 사장 12-16 "대기업은 어떻게 하나" → API-first, 공짱 매물이 CRM 에도 있어야 하고 CRM 은 모회사(새날)·중개법인 두 별도 법인이 쓴다 → 플랫폼 하나에 도메인 셋(코디네이터 전달). AWS 운영 공짱 배포는 건드리지 않는다(설계만).
- Builds on: [ADR-0646](./0646-every-parcel-source-reaches-a-place-in-three-steps-a-pnu-as-of-its-own-date-one-bridge-to-place-id-and-joins-on-place-id-only.md)(place_id), [ADR-0147](./0147-by-pnu-documents-are-served-from-section-packs.md)(묶음), [ADR-0024](./0024-the-serving-projection-carries-only-what-the-tile-contract-names.md)(타일은 계약이 지명한 속성만), [ADR-0256](./0256-gongzzang-web-listing-value-lists-are-generated-from-the-rust-openapi.md)(값 목록은 Rust OpenAPI 에서)

## 플랫폼과 도메인

Stripe 의 API 하나처럼 플랫폼은 하나다: 게이트웨이 하나, OpenAPI 문서 사이트 하나, 키 체계 하나. 그 안에 도메인이 셋이고, 키는 범위(scope)를 가진다. 별도의 "공짱 API" 제품은 없다 — gongzzang-api 의 매물·회원 경로는 도메인 2·3 이 된다.

| 도메인 | 무엇 | 읽기·쓰기 | 경계 | 이 ADR |
|---|---|---|---|---|
| 1. 공개 데이터 | 필지·건물·거래·산단·타일 | 읽기만 | 레이크하우스 정본에서 구운 출력만 내준다 | 자세히 정한다(아래 결정) |
| 2. 매물 | 공짱(소유자)과 CRM(중개사)이 함께 등록하는 매물 저장소 하나 | 읽기·쓰기. 게시된 매물은 공개 | 아래 "매물 도메인의 경계" | 이름·경계·범위만. 설계는 나중 |
| 3. 회원과 고객 | 개인정보 | 읽기·쓰기 | 격리된 서비스·DB, 받는 회사(법인)마다 동의로 열리고, 모든 접근은 감사 기록 | 이름·경계·범위만. 설계는 나중 |

### 세 도메인은 세 서비스다

게이트웨이 하나 뒤에 서비스 셋(공개 데이터·매물·회원과 고객)이다. 더 쪼개지 않는다.

### 매물 도메인의 경계 (사장 결정 2026-12-16)

- **두 쪽에서 등록한다.** 소유자는 공짱에서, 중개사는 CRM 에서, 같은 매물 저장소 하나에 넣는다.
- **누가 무엇을 고치나.** 소유자는 자기 매물을, 중개사는 그 중개법인에 맡겨진 매물을 고친다. 그 밖은 `403`.
- **매물의 생애.** 초안 → 검토 → 게시 → 닫힘. 게시된 매물만 공개 읽기에 나온다.
- **바뀐 기록은 덧붙이기만 한다.** 매물의 모든 변경은 지우지 않는 변경 기록으로 남는다.
- **소유자 연락처는 회원과 고객 도메인에 있다.** 매물은 그 id 만 가리킨다. 연락처를 매물에 복사하지 않는다.

### 키와 범위 (예)

| 키 | 범위 |
|---|---|
| 제휴사 서버 | `public:read` |
| 중개법인 CRM | `public:read`, `listings:read`, `listings:write`, `customers:read`(그 법인에 동의한 고객만) |
| 모회사(새날) CRM | 같은 모양, 그 법인에 동의한 고객만 |
| 공짱 웹(브라우저 공개 키) | `public:read`, 게시 매물 읽기 + 로그인한 회원의 자기 데이터와 자기 매물 쓰기(신원 토큰) |
| AI(코드 모드) | 그 키 주인의 범위 그대로(더 넓어지지 않음) |

- 범위 밖 조작은 게이트웨이(또는 엣지)가 `403`. 도메인 3 은 범위만으로 열리지 않는다: 고객별 동의(받는 법인)가 서비스 안에서 한 번 더 걸린다.
- 회원의 자기 데이터는 키가 아니라 로그인(Zitadel 토큰)으로 연다. 키는 "어느 고객 앱인가", 토큰은 "누구인가".

## Context

### 지금의 모습 (코드 대조, 2026-12-16)

| 사실 | 근거 |
|---|---|
| 필지·건물 문서는 구운 묶음(R2)을 Cloudflare Worker 가 PNU 로 내준다. 화면은 이것만 읽는다 | `services/foundation-by-pnu-gateway`(packs.ts), 공짱 `lib/api/parcels.ts` |
| place_id 는 Gold 에 있다: 등록부(현재 코드·redirect_to)·다리(코드↔place_id 기간)·변경 기록 | `gold.place_id_registry`·`gold.place_id_bridge`·`gold.place_id_changelog` |
| place_id → PNU 를 내주는 서빙 출력은 없다 | 서빙 노드·묶음 레인 목록 |
| 필지 타일은 `pnu` 와 도형만 싣는다. 레이어별 공개 속성의 정본은 `vector_tile_feature_filter_properties` 하나다 | `catalog-domain/src/vector_tile.rs`, ADR-0024 |
| OpenAPI 는 utoipa 가 코드에서 만든다(문서 4개). 웹·더니어는 `openapi-typescript` 로 타입을 만든다 | `docs/openapi/*.v1.json`, 두 `package.json` |
| 공짱 매물 필터가 네 벌이고 서로 다르다. 목록 SQL(`card_summaries.rs`)만 행정구역(`admin_code` 접두)·지목(`land_use_type`)을 걸고, 지도 식(`listing-marker-filter.ts`)·마커 개수(`marker_count.rs`)·마커 가림(`marker_mask.rs`)은 무시한다. 같은 필터에서 지도와 목록이 다른 매물을 보인다 | 네 파일 |
| 공짱 웹에 nuqs 는 아직 없다(TanStack Query·es-toolkit·zod 는 있다) | `products/gongzzang/apps/web/package.json` |
| AWS API Gateway 에서 API 키·고객별 한도·개발자 포털은 REST API 에만 있다(HTTP API 에는 없다) | AWS 문서 "Choose between REST APIs and HTTP APIs" |

### cql2-rs 의 SQL 출력 (실측, cql2 0.6.1 Python 바인딩 = 같은 Rust 코어, DuckDB 2.0.0)

| CQL2 | `to_sql()` (PostgreSQL 방언) | DuckDB 에서 |
|---|---|---|
| `sigungu_code = '99999' AND jimok IN ('공장용지','대') AND area_m2 BETWEEN 1000 AND 5000` | `… jimok = SOME(ARRAY['공장용지', '대']) …` | 돈다 |
| `zone_code = 'UQA320' AND price_per_m2 <= 500000 AND last_trade_ym >= '2026-01'` | 그대로 | 돈다 |
| `name LIKE 'a''b%'` | `name LIKE E'a\\'b%' ESCAPE '\\'` | 돈다 |
| `s_intersects(geom, BBOX(…))` | `st_intersects(geom, st_makeenvelope(…))` | spatial 확장 이름과 같다(이 행은 안 돌려 봄) |
| `"drop table x" = 1` | `"drop table x" = 1` — **속성 이름을 거르지 않는다** | — |

- 값은 바인드 변수가 아니라 이스케이프된 리터럴로 들어간다(소스 `sql.rs` 의 설명과 실측이 같다).
- 별도 `to_ducksql` 은 Rust 에만 있고 "실험적"이라 적혀 있다. 우리는 PostgreSQL 출력을 DuckDB 에 쓴다.
- 그래서 서버는 SQL 을 만들기 전에 식의 모든 속성이 필터 목록에 있는지 본다(아래 결정 4).

### 새 API 와 겹치는 foundation-api 데이터 읽기 (접어 넣는다)

| 경로 | 처리 |
|---|---|
| `/catalog/v1/complexes`, `/{id}`, `/{id}/notices`·`attachments`·`blueprints`·`spatial-layers`·`digital-twin-assets` | 새 API 의 산단 자원으로 |
| `/catalog/v1/industry-groups` | 새 API 의 코드 목록으로 |
| `/catalog/v1/parcels/{id}/industry-assignments` | 새 API 의 장소 하위 자원으로 |

남기는 문(겹치지 않음): 묶음·타일(`vector-tiles/runtime-manifest`)·지도 편집(`map-edits`)·마커 타일·직원용(`data-catalog`·`lineage-review`·`normalization`·`pipeline-graph`·`lakehouse/batch-runs`)·`complexes/{id}/archive`(쓰기)·신원(Zitadel)·AI(LiteLLM). gongzzang-api 의 매물·회원 경로는 따로 남지 않고 도메인 2·3 으로 들어온다(그 설계 때).

## Decision (도메인 1: 공개 데이터)

0. **API 가 먼저다(API-first).** 계약은 OpenAPI 하나다. 공짱 웹·CRM·제휴사·AI 가 모두 같은 계약을 쓰는 고객이고, 다른 것은 키의 범위와 한도뿐이다. 응답 모양이 웹에도 계약이다: 화면에 맞춘 다듬기는 웹 코드가 하고, 화면 때문에 API 를 바꾸지 않는다.

1. **문서는 묶음 그대로다.** `GET /v1/places/{place_id}` 는 화면이 오늘 읽는 그 구운 문서(ADR-0147)를 바이트 그대로 돌려준다. Gold 에서 문서를 따로 짓지 않는다. 이 조작은 모든 고객에게 Cloudflare 엣지 캐시에서 나간다 — 웹은 오늘 속도 그대로다.
2. **PNU 는 입구다.** `GET /v1/places:lookup?pnu=…` 는 `303` 으로 `/v1/places/{place_id}` 를 가리킨다(Google Place ID·영국 UPRN). place_id ↔ 현재 PNU 는 등록부에서 굽는 **장소 색인 묶음**(E3)이 답하고, 문서와 같은 Worker·R2 가 내준다. 코드가 바뀐 장소는 `redirect_to` 로 `301`, 합병·분할은 승계하지 않는다(사장 12-09).
3. **목록·개수·검색은 상시 작업 하나가 한다.** `GET /v1/places?filter=<CQL2>&limit=&cursor=`, `GET /v1/places:count?filter=`, `GET /v1/search?q=`. 작업 하나(Fargate ARM, 서울)에 컨테이너 셋이 돈다: 검색 서비스(Rust: DuckDB 가 E1 Parquet 으로 목록·개수, 지번 번호는 E5 접두), Meilisearch(이름 색인), cloudflared(ADR-0641 과 같은 터널 — 들어오는 문·로드 밸런서 없음). 타자마다 결과가 바뀌는 검색은 0 으로 줄어드는 길로는 못 하므로(사장 12-16) 상시이고, 목록·개수도 같은 작업에 넣어 고정비를 나눈다. 최소 크기 0.5 vCPU·4 GB ≈ **$25.5/월**(계산, 측정 표).
4. **필터 목록은 한 곳에 선언한다**(`config/filter-catalog.contract.json`). 생성물: 서버의 CQL2 허용 속성·열 대응(목록 밖 속성은 400)·OGC API Features Part 3 `queryables`; 타일의 `vector_tile_feature_filter_properties("parcels")` 와 E2 열; 웹의 컨트롤·nuqs 파서·MapLibre 식·CQL2 문자열. 지도는 클라이언트가 즉시 거르고 목록·개수는 같은 CQL2 를 API 에 보낸다. 도메인 2(매물)의 필터도 같은 틀의 목록으로 선언하고, 공짱 매물 필터 네 벌(별도 발견)은 화면 작업 때 이 생성기로 만든다.
5. **와이어 언어는 OGC CQL2** 이고 파서는 cql2-rs 다. SQL 은 그 PostgreSQL 출력을 DuckDB 에 쓴다(실측). 우리 문법·파서는 없다.
6. **키 체계는 하나, 들어오는 길은 고객 종류로 둘이다**(코디네이터 결정 2026-12-16). 두 길 모두 같은 OpenAPI 조작을 내준다.

   | 고객 | 키 | 길 | 이유 (측정·계산) |
   |---|---|---|---|
   | CRM·제휴사·AI(서버) | 비밀 키 | AWS API Gateway REST(키 + 사용 계획: 초당 한도·월 할당량) → 문서·장소 색인은 엣지로 HTTP 프록시, 목록·개수는 VPC 링크로 API 서비스 | 서버에는 서울 왕복 한 번과 요청당 $3.50/백만이 괜찮다. HTTP API 에는 키·고객별 한도가 없다 |
   | 공짱 웹(브라우저) | 우리 도메인으로만 묶인 공개 키 | Cloudflare 엣지(Worker 가 키·출처 확인 + 레이트 리밋 규칙). 문서·색인·타일은 캐시에서, 목록·개수는 엣지가 API 서비스로 넘김 | 오늘 캐시와 속도를 지킨다. 지도 API 브라우저 키 방식 |

   - 키 원장은 하나다: 발급·폐기·등급을 한 곳에서 하고, API Gateway 의 키와 엣지의 공개 키 목록이 거기서 나온다.
   - 고정 월비용: 검색·목록·개수 작업 하나 ≈ $25.5/월(0.5 vCPU·4 GB, 계산). 터널이라 NLB·VPC 링크($20.8/월)가 없다. 비밀 키 길은 API Gateway REST 가 터널 주소로 HTTP 프록시한다(요청당 $3.50/백만은 서버 고객만).
   - 검색 요청은 API Gateway 를 지나지 않는다: 타자마다 요청이 늘어 요청당 과금이 곱해진다. 웹 → Worker(공개 키·출처·레이트 리밋, 인기 짧은 접두는 짧게 캐시) → 터널 → Meilisearch.
   - 외부 고객은 계약한 제휴사뿐이다(사장 12-16). 누구나 가입하는 공개 셀프서비스는 한참 뒤다.
7. **OpenAPI 하나에서 SDK·문서가 나온다.** utoipa → `docs/openapi/data.v1.json` → `openapi-typescript`(+`openapi-fetch`) TS SDK, 같은 JSON 으로 정적 문서 사이트(R2/엣지). API Gateway 포털은 월 $144.30(서울, 공개 가격)이라 쓰지 않는다.
8. **코드 모드는 개념만 정한다.** AI 에게 SDK 의 타입 선언(d.ts)을 도구 설명으로 주고, AI 는 스크립트 하나를 쓴다. 읽기 전용 격리 실행기에서 돈다: 네트워크는 API 호스트만, 호출자의 키로, 파일·환경변수 없음, CPU·메모리·시간 상한. Cloudflare 실험 제품에 기대지 않는다.
9. **면적·가격은 슬라이더이고, 타일에는 단계 번호가 들어간다**(사장 12-16). 슬라이더는 약 100단계(가격은 로그 눈금)이고 타일 속성은 단계 번호 1바이트다 — 지도는 거의 정확하게 거르고 타일은 작다. 목록·개수는 서버가 원값으로 센다. 필지 타일은 z17 까지 자르고 z22 까지 확대한다(`tile-bake-containers.contract.json`) — 속성은 z13~z17 에만 넣는다. 단계 경계는 필터 목록(결정 4)에 선언하고 웹·타일·서버가 같은 표를 쓴다.
10. **텍스트 검색은 Meilisearch(자체 운영, MIT)이고 타자마다 결과가 바뀐다**(사장 12-16). 클라이언트는 약 100 ms 디바운스, 목표는 서울에서 끝까지 p95 100 ms 아래. 요청 하나(multi-search)가 종류별로 묶은 결과를 돌려준다: 산단·읍면동/리·도로·공장·매물, 각 몇 개, 지도 중심에서 가까운 것 먼저(`_geo` 정렬). 색인은 **이름만**(산단·공장·매물 제목·시군구·읍면동·리·도로명, 수십만 건)이다. 지번 번호는 Meilisearch 에 넣지 않는다: '남동 12' 는 같은 요청에서 Meilisearch 가 동을, 검색 서비스가 E5 접두(DuckDB 18 ms)로 번호를 찾는다. 한국어 설정(코디네이터 승인 2026-12-16): `minWordSizeForTypos.oneTypo = 2`(두 글자 오타), 초성 열 하나(초성 검색), 별칭 목록은 손으로 적지 않고 원천에서 만든다 — 산단 원천의 이름·약칭(예: 공단 → 산업단지, 남동공단 → 남동국가산업단지). Meilisearch 를 tantivy 보다 고른 이유: 오타·별칭·묶음·순위가 기본 기능이라 우리가 검색 접착 코드를 쓰지 않는다. 색인은 원천의 바뀐 행(E6)으로 채우는 읽기 모델이고 정본이 아니다 — 작업이 다시 뜨면 E6 에서 40초 만에 다시 짓는다(측정).
11. **장소 문서는 이력 목록을 담는다**(사장 12-16): 연도별 공시지가·거래 이력이 오늘 패널처럼 문서 안에 있다. "2019년 기준 이 장소"(as-of 조회)는 이름 붙인 나중 선택지다. 범위는 공개 데이터 전부다. 외부 판매가 아직 없어 원천별 이용조건 목록은 지금 필요 없다.

### 파이프라인이 먼저 내야 할 것 (2단계 출력이 다시 지어지지 않게)

| | 출력 | 만드는 곳 | 비고 |
|---|---|---|---|
| E1 | `gold.place_filter_attributes` — 현재 장소마다 한 행: place_id, pnu, 시도·시군구·읍면동 코드, 지목 코드, 면적(㎡), 주된 용도지역 코드(+전체 목록), 공시지가(원/㎡)·구간, 최근 거래 년월, 건물 유무 | `run-gold-versions` 판 표(바뀐 키만, RowAccount·신선도 검사) | 열 목록 = 필터 목록(결정 4)이 정한다 |
| E2 | 필지 타일 속성 = E1 에서 타일 표시인 열 | 타일 굽기(`feature_filter_properties`) | 타일 크기 측정 뒤 줌 하한(사장 결정 3) |
| E3 | 장소 색인 묶음 — place_id → 현재 PNU·상태·redirect_to, PNU → place_id | `run-by-pnu-bake` 레인 하나(등록부에서) | Worker 가 문서와 같이 내줌 |
| E4 | `config/filter-catalog.contract.json` | 손 선언 하나, 나머지는 생성 | 생성물이 낡으면 `--check` 가 거부 |
| E5 | `gold.place_address` — 장소마다 지번 주소(필지에서, 4천만)와 도로명 주소(juso 건물, 약 600만)를 행정구역 코드·번지로 정렬 | 판 표(바뀐 키만) | 지번은 필지 정본에서: juso 는 건물이 있는 주소만 담아 빈 땅 지번이 없다 |
| E6 | 이름 색인 원본 — 산단·공장·매물 제목·행정구역·도로명 이름과 그 place_id·종류 | 판 표, 바뀌면 검색 서비스가 색인을 다시 지음 | 매물 제목은 도메인 2 의 변경 이벤트에서 |
| E7 | 지역 목록 경로 `GET regions?parent=<2\|5자리>` — 시도·시군구·읍면동 코드와 이름 | SSOT 1 의 법정동 현재 코드 읽기 모델 하나를 읽는다(silver.legal_dong_code 를 새로 읽지 않는다, 이름 사본 없음) | 공짱 필터 판의 `admin_code`(prefix) 지역 선택기가 이것을 기다린다(코디네이터 2026-12-16 msg_5af97ebcda6c) |

### 측정 (2026-12-16, 노트북·합성 데이터; 실데이터 재측정은 아래)

| 무엇 | 결과 | 어떻게 |
|---|---|---|
| E1 크기 | 행당 32 B(zstd Parquet) → 큰 시도 하나(500만 행) 162 MB, 전국(4천만) 1.29 GB | 측정: DuckDB 2.0 이 실제 열 모양·카디널리티로 만든 합성 표(place_id 는 UUID 글) |
| 개수 p95 | 시도 범위 38~45 ms, 전국 범위 97~228 ms | 측정: 스레드 2, 메모리 2 GB, 조건 무작위 30회 |
| 목록 첫 쪽(50행) p95 | 시도 46 ms, 전국 56~74 ms | 같음 |
| 타일 크기(gzip) | pnu 만 대비: 구간 5개 +19~24%, **100단계 번호 5개 +25~31%**, 원값 5개 +59~80% (z13~z17 꼴, 필지 100~3,600개) | 측정: 합성 다각형(꼭짓점 4~9)에 속성만 바꿔 MVT 인코딩. 실제 필지는 꼭짓점이 많아 비율은 더 작게 나올 것 |
| 0 으로 줄이기 | 쓰지 않음(타자 검색은 상시가 필요). 참고로 찬 시작 대리 측정: DuckDB 적재 약 200 ms + 첫 개수 70~275 ms | 측정(노트북) |
| 고정 월비용(검색·목록·개수 작업) | 0.5 vCPU·4 GB ARM ≈ **$25.5/월**, 1 vCPU·4 GB ≈ $39.1/월. 터널이라 로드 밸런서 $0 | 계산: 공개 가격표(서울) Fargate ARM $0.03725/vCPU-h·$0.00409/GB-h, 임시 디스크 20 GB 무료 |
| 요청 단가 | API Gateway REST $3.50/백만(첫 3.33억), 엣지 Workers $0.30/백만 | 공개 가격표 |
| 속도 목표 | 문서 = 오늘 엣지, 개수 p95 ≤ 300 ms, 목록 p95 ≤ 500 ms | 위 측정이 목표 안 |


### 실데이터 측정 (2026-12-17, AWS 수락 작업 `lake-filter-attributes 28`, ECS 작업 6b752c82)

| 무엇 | 값 | 어떻게 |
|---|---|---|
| E1 크기 | 668,148 행, 18.1 MB(zstd Parquet), **행당 27.1 B** — 합성 32 B 보다 작다 → 전국 4천만 행 약 1.1 GB | 측정: 운영 Lakekeeper Silver 의 현재 행(계약의 current_rows_sql)으로 E1 을 지음 |
| E1 채움 | place_id 664,090 · 지목·면적 638,543 · 용도지역 668,100 · 공시지가 634,994 · 최근 거래 22,209 · 건물 있음 165,869 | 측정 |
| 개수 p50 / p95 | 시군구+지목+면적 1.9 / 3.8 ms, 시도+용도지역+공시지가 구간+최근 거래 3.7 / 11.2 ms | 측정: 스레드 2, 조건 무작위 30회(시도 하나 범위) |
| 목록 50 p50 / p95 | 시도+면적+건물 3.1 / 4.6 ms, 읍면동+지목 2.9 / 4.2 ms | 측정 |
| 타일 크기(gzip, 가장 빽빽한 z14 셋, 필지 10,809~17,216) | pnu 만 대비: 구간 5개 **+3.8~4.7%**, 원값 5개 +29~34% | 측정: 오늘 운영 필지 타일에 E1 속성을 붙여 다시 인코딩 |

실제 필지는 꼭짓점이 많아 속성 증가 비율이 합성(+19~24%)보다 훨씬 작다. 구간 속성을 타일에 싣는 결정 3 은 그대로 맞다.

### 텍스트 검색 (2026-12-16 측정, 노트북·합성 한국어 말뭉치; 사장 결정 = Meilisearch)

| 무엇 | 결과 | 어떻게 |
|---|---|---|
| 이름만 색인(24만 건) | 디스크 209 MB, RSS 245 MB, 짓기 40초 | 측정: Meilisearch 1.60.1(공식 바이너리, sha256 확인), 스레드 2 |
| 지번 200만 건(`_geo` 포함) | 디스크 약 2.8 GB(건당 1.4 KB), RSS 2.3 GB, 짓기 8.8분(묶음마다 느려짐) | 측정 |
| 지번 4천만 건을 넣으면 | 디스크 약 56 GB, 짓기 3시간+, 작업이 다시 뜰 때마다 다시 짓거나 디스크를 붙여야 함, 2 vCPU·8 GB + 60 GB ≈ $82/월 | 계산(위 측정에서 선형) |
| 묶음 검색 지연(5종 multi-search, `_geo` 정렬) | p50 6~10 ms, p95 30~74 ms | 측정: 노트북 localhost, 다른 작업자와 함께 도는 부하 아래 |
| 지번 질의 '남동구 고잔동 123' (Meilisearch 지번 색인) | 4~5 / 31~35 ms, 단 결과가 123 으로 시작하지 않음(말 맞춤이 번호 접두보다 앞섬) | 측정 → 번호는 E5 접두가 맞다 |
| 번호 접두 DuckDB(E5, 4천만 행) | 18 / 20 ms | 측정 |
| 엣지 캐시 응답(서울) | 첫 연결 TTFB 62~137 ms(ICN HIT, 새 TLS 연결마다) | 측정: web-preview 정적 파일 12회 |

| 질의 | 결과(종류별 첫 결과) | 판정 |
|---|---|---|
| 남동 | 산단 남동국가산업단지 · 동 남동 · 도로 남동대로 · 공장 남동○○ · 매물 남동구 … | 목표 모양 |
| 남동공단 | 남동국가산업단지 | 별칭으로 |
| 남동국가산업딘지 | 남동국가산업단지 | 긴 말 오타 OK |
| 남똥 | 기본 설정: 못 찾음 → `oneTypo=2`: 남동국가산업단지·남동 | 설정으로 해결 |
| 향남 공장 | 향남제약공단 · 향남 공장 매매 300평 | OK |
| ㄴㄷㄱㄱ | 남동국가산업단지 1위 | 초성 열로(기본 기능 아님) |
| 항남 | 하남… 다음에 향남읍 | 한 글자 오타 |

- 비교한 다른 안(측정): tantivy 이름만 22 MB·0.1~1 ms·자모 n-gram 으로 오타 OK — 성능은 같으나 서버 쪽 조립을 우리가 짓는다. DuckDB FTS 는 이름만에도 0.3~0.7초이고 bigram 이 순서를 몰라 '남동' 에 동남이 먼저 나온다. 미리 구운 접두 묶음은 2음절 샤드 3,043개(gz p50 3 KB, p95 9.5 KB, 최대 113 KB, 합 10 MB)로 가장 싸지만 사장이 Meilisearch 로 정했다. 관리형 OpenSearch(nori)는 r7g.large 2대 + gp3 ≈ $324/월.
- lindera 한국어 토크나이저: 공식 Windows 바이너리로 잰 위 결과가 기본 토크나이저(charabia, 한글은 lindera ko-dic)다. 별도 빌드 없이 쓴다.

- AWS 위 실데이터 재측정: 수락 작업(acceptance task)의 측정 단계(`infra/aws-lakekeeper/probes/measure.py`)에 `lake-filter-attributes <시도>` 를 더해 실제 Silver 로 E1 을 짓고 같은 질의를 잰다. 같은 단계가 오늘 필지 타일 몇 장을 읽어 속성을 붙인 크기를 잰다. 측정만 하는 PR 하나 + 수락 작업 한 번(5달러 아래).

## Alternatives

| 안 | 왜 아닌가 |
|---|---|
| Gold 에서 API 응답을 따로 짓는다 | 문서가 둘이 되어 화면과 API 가 갈라진다(제약 1) |
| 목록·개수를 Postgres/PostGIS 서빙 표로 | 4천만 행 인덱스 설계·적재가 필터마다 늘고, 정본은 레이크하우스다. DuckDB 측정이 목표를 못 맞추면 다시 본다 |
| OpenSearch(nori) | 월 약 $324~, 사장이 Meilisearch 로 정함 |
| 지번 4천만을 Meilisearch 에 | 디스크 56 GB·짓기 3시간+·월 $82, 번호 접두는 DuckDB 가 더 맞다(측정) |
| 미리 구운 접두 묶음 + DuckDB FTS | 가장 싸지만(합 10 MB) 사장 결정과 다름. DuckDB FTS 는 한국어 순위가 틀림(측정) |
| NLB/VPC 링크로 작업에 닿기 | 월 $20.8 고정. 터널(ADR-0641)로 0 |
| 필터를 각자 손으로(지금) | 네 벌이 이미 어긋났다 |
| CEL·OData·JSON Logic | 공간 뜻이 없다. CQL2 는 OGC 표준(2024)이고 파서가 있다 |
| API Gateway HTTP API | 키·고객별 한도·포털이 없다 |

## 측정하지 않은 것

- 실데이터 위 100단계 번호 타일 크기(측정 단계에 아직 없다), 시도 28 밖의 시도·전국 범위 개수 지연.
- 서울 끝까지(브라우저 → Worker → 터널 → 작업) p95: 만들지 않아 못 잼. 노트북 localhost 와 엣지 캐시 TTFB 만 잼.
- 실제 한국어 상호·주소로 잰 품질(합성 말뭉치는 음절을 무작위로 지음). OpenSearch·Typesense 실측(노트북 Docker 꺼짐).
- API Gateway 를 지나는 지연(만들지 않아 못 잼). `s_intersects` 의 DuckDB 실행, CQL2-JSON 입력.
- 코드 모드 실행기의 격리 수준.
