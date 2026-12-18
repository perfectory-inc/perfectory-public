# ADR 0658: 매물 필드는 매물 계약 하나에 선언하고, 저장소·필터·API 스키마가 그것을 따른다 (데이터 API 2영역)

- Status: Accepted — 사장 2026-12-17. 기본안 승인: 플랫폼 쪽 매물 서비스, 플랫폼 Postgres, 공짱 매물 코드는 옮기고 공짱은 BFF, 첫 조각 `GET /v1/listings/{id}`, 실데이터 확인은 옛 공짱의 게시 매물을 읽기 전용으로. 사장 덧붙임 ① 매물 필드는 앞으로 더 고도화·개편된다 → 필드를 코드에 박지 말 것. ② Postgres 는 쓰기 정본, 레이크하우스는 이력·분석 정본, 변경은 outbox 로. ③ 겹치는 데이터는 복사하지 않고 참조한다(place_id, 해석기). ④ 끝 모습을 대기업 수준으로 다 그리고, 얇은 조각을 끝 모습 그대로 하나씩 이어 붙인다(임시 구조 금지).
- Date: 2026-12-17
- Builds on: [ADR-0655](./0655-one-api-platform-one-gateway-one-openapi-document-one-key-system-with-three-domains-and-scoped-keys.md)(API 플랫폼 하나, 도메인 셋, 범위 키), [ADR-0646](./0646-every-parcel-source-reaches-a-place-in-three-steps-a-pnu-as-of-its-own-date-one-bridge-to-place-id-and-joins-on-place-id-only.md)(PNU 는 장소 해석기를 지나 place_id 로만 조인), [ADR-0636](./0636-the-catalog-outbox-stays-a-postgres-table-and-a-dagster-asset-on-aws-delivers-it.md)(catalog outbox), [ADR-0569](./0569-every-change-to-the-platform-is-one-hash-chained-audit-event-keyed-by-the-staff-account-and-dawneer-shows-it-and-proposes-config-changes-as-pull-requests.md)(감사 사슬)

## 맥락

| 사실 | 근거 |
|---|---|
| 공짱 저장소의 매물은 고정 열 15개짜리 표 하나다(유형 6·거래 3·가격·보증금·월세·면적·제목·설명). 필터 목록(`filter-catalog.contract.json` 의 `listings`)과 Rust 엔티티가 그 열을 따로 적는다 | `products/gongzzang/migrations/20260719000102_core_tables.sql`, `crates/listing-domain/src/entity.rs` |
| 운영 중인 옛 공짱(673325085549)의 게시 매물 108건은 훨씬 넓다: 매물 하나에 자산(건물·토지·호실) 1~5개, 자산마다 건물 설비 40여 개(천장 높이·호이스트·전력·오폐수·진입 차량…), 점유 상태, 입주 시기, 태그, 사진, 서식 있는 설명. 107건은 매매, 1건은 임대(보증금·월세) | 2026-12-17 공개 API 를 읽기 전용으로 셈(지도 표지 100필지 → 필지별 매물 108건) |
| 그 자산들은 공식 사실을 복사해 들고 있다: 주소, 토지·대지·건축·연면적·전용 면적, 층수, 건물 이름, 동·호 | 같은 108건 |
| 옛 공개 API 는 로그인 없이 담당자·매도인·중개사의 이름과 휴대폰 번호를 내준다 | 같은 108건: `contactPhone`·`externalSellerPhone`·`brokerOfficeInfo.phoneNumber` 등 |
| 공식 사실은 이미 장소마다 한 곳에 있다: 장소 등록부(place_id), 필터 속성 `gold.place_filter_attributes`, 주소 `gold.place_address` | ADR-0646, ADR-0655 E1·E5 |

필드를 표 열·Rust 구조체·필터 목록·OpenAPI 에 각각 적으면, 필드 하나를 바꿀 때마다 마이그레이션과 네 군데 수정이 따라온다. 공식 사실을 매물에 복사하면, 공식 값이 바뀔 때 매물이 낡는다. 지금 공짱이 둘 다 그렇다.

## 결정 — 끝 모습

### 1. 정본의 경계

| 무엇 | 정본 | 이유 |
|---|---|---|
| 매물의 쓰기(초안·수정·검토·게시·내림) | Postgres: 플랫폼 RDS `foundation` 의 `listing` 스키마 | 사람이 실시간으로 쓰고 곧바로 다시 읽는다: 트랜잭션, 상태 흐름, 선조건(If-Match) |
| 매물의 이력과 분석 | 레이크하우스: Iceberg `silver.listing_version`(판마다 한 행, 덧붙이기만) | 레이크하우스가 중심이고 모든 데이터는 쌓는다 |
| 검색·지도·목록·개수·분석이 읽는 것 | 레이크하우스와 거기서 만든 사본(검색 색인, 필터 사본) | 1영역과 같은 읽기 길(ADR-0655) |
| 매물 하나 읽기 `GET /v1/listings/{id}` | Postgres | 쓴 사람이 곧바로 자기 쓰기를 본다 |

- Postgres 도 덮어쓰지 않는다. 판(`listing.listing_version`)을 덧붙이기만 한다. 런타임 역할은 SELECT·INSERT 권한만 갖는다.
- 판 하나를 쓰는 문장이 같은 문장 안에서 outbox 사건 `listing.version.appended.v1` 을 쓴다(`catalog.outbox_event`, ADR-0636). 사건은 판 전체(계약 모양 문서, 계약 id, 기록 시각)를 싣는다. 그래서 레이크하우스 적재는 Postgres 를 다시 읽지 않는다.
- `silver.listing_version` 적재 레인이 그 사건을 받아 Iceberg 에 덧붙인다. 그 뒤로 검색 색인과 지도·필터 사본이 Silver 에서 나온다. 게시된 판만 공개 사본에 들어간다.

### 2. 매물 계약 하나 — 매물 고유 필드만

- 정본은 `platforms/foundation-platform/config/listing.contract.json` 이다. JSON Schema 2020-12 문서이고, 속성마다 뜻(한글 설명)·타입·값 목록·단위를 적는다. `x-listing` 은 저장 위치(`store: column`)와, 필터 조각부터 필터 정보(`filter`)를 적는다.
- 계약에는 매물 고유 필드만 있다: 가격(매매가 또는 보증금·월세)과 거래 종류, 거래 방식, 점유·입주, 설명·사진·태그, 판매자가 밝히는 설비(천장 높이·호이스트·전력·오폐수 등).
- 생성물은 이 계약을 따른다.
  - **API 스키마:** OpenAPI 3.1 은 JSON Schema 2020-12 를 그대로 쓴다. 그래서 `platforms/foundation-platform/docs/openapi/listing.v1.json` 의 `Listing` 은 계약 그 자체다(`x-` 키와 메모만 빼고, `$defs` 는 components 로 올린다). 서비스의 `export-listing-openapi` 가 쓰고, 시험이 커밋된 문서와 견준다. 웹·CRM 의 TS 타입은 거기서 나온다.
  - **쓰기 검증:** 서버는 쓰기마다 같은 계약으로 본문을 검증한다(`jsonschema` 크레이트, 형식 검사 포함).
  - **필터:** 매물 고유 필드의 필터는 `x-listing.filter` 가 붙은 속성에서 생성되어, 1영역과 같은 필터 카탈로그(`config/filter-catalog.contract.json`)의 `listings` 칸이 된다. 지금 그 칸은 공짱의 옛 매물 표를 위한 손 선언이다. 공짱이 이 서비스로 옮겨 올 때 생성물로 바뀐다. 지역과 공식 사실(지목·면적·용도지역·공시지가)의 필터는 매물 칸에 다시 적지 않는다. 1영역의 `places` 칸이 정본이고, 매물은 place_id 로 그 값에 조인해 걸러진다.

### 3. 겹치는 데이터는 참조한다

- **위치는 place_id 하나로만 잇는다.** 자산마다 `place_id` 를 갖고, 대표 자산의 것이 판의 `place_id` 열이다. 입력된 PNU(`pnu`, `primary_pnu`)는 장소 해석기(ADR-0646)의 입력일 뿐이다. 조인에는 쓰지 않는다. 주소로 들어온 것도 해석기를 지난다.
- **공식 사실은 저장하지 않는다.** 필지 면적·지목·용도지역·법정동 이름·주소, 건축물대장의 면적·층수·건물 이름·동·호는 매물에 없다. 읽는 쪽이 place_id(와 건축물대장 키)로 최신 공식 값을 조인해 보여 준다. 공식 값이 바뀌면 매물 화면도 따라 바뀐다.
- **사람은 id 로만 잇는다.** 소유자(`owner_member_id`)와 중개사무소(`brokerage_id`)는 회원과 고객 도메인(ADR-0655 도메인 3)의 id 다. 이름·전화·이메일은 매물에 없다. 계약 시험이 사람 같은 속성 이름을 막는다.

### 4. 저장소와 판

- `listing.listing_version`: 고정 열은 필드 개편과 무관한 것만이다. `listing_id`(UUID v7), `version`, `status`, `published_at`, `updated_at`, `recorded_at`, `owner_member_id`, `brokerage_id`, `primary_pnu`, `place_id`, 그리고 `contract`(그 판이 따른 계약의 `$id`). 나머지 필드는 모두 `attributes jsonb` 에 계약 모양 그대로 들어간다.
- 계약에서 `x-listing.store: column` 인 속성이 공개되는 고정 열이다. 시험이 둘을 같게 지킨다. 읽기는 데이터베이스가 고정 열과 `attributes` 를 합쳐 계약 모양으로 낸다. 서비스 코드에도 필드 이름이 없다.
- 새 판은 그 매물의 가장 새 판 + 1 일 때만 들어간다. 이것이 수정의 선조건이다: 쓰기 API 는 `If-Match: <판>` 으로 받고, 어긋나면 `412` 다.
- 가장 새 판은 주인이 편집하는 판이다(`listing.listing_current`). 공개 읽기는 `published`·`closed` 중 가장 새 판이 `published` 일 때 그 판을 낸다. 그래서 수정본이 검토 중이어도 게시본은 계속 보이고, 내리면 바로 사라진다. 나머지는 `404` 다(있는지조차 알리지 않는다).

### 5. 상태 흐름

| 지금 | 다음 | 누가 | 공개 |
|---|---|---|---|
| (없음) | `draft` | 소유자 또는 그 매물의 중개사 | 안 보임 |
| `draft` | `in_review` | 같은 사람(제출) | 안 보임 |
| `in_review` | `published` | 검토자(운영 직원) | 이 판이 보임 |
| `in_review` | `rejected` | 검토자(사유를 감사 기록에) | 이전 게시본이 있으면 그것 |
| `rejected` | `draft` | 소유자·중개사(고쳐 다시) | 같음 |
| `published` | `draft` → `in_review` | 소유자·중개사(수정) | 검토가 끝날 때까지 이전 게시본 |
| `published` | `closed` | 소유자·중개사·검토자(내림) | 안 보임 |
| `closed` | `draft` → `in_review` | 소유자·중개사(다시 올림) | 게시될 때까지 안 보임 |

모든 전이는 새 판 하나다. 판 사이의 차이가 곧 무엇이 바뀌었는지다.

### 6. 권한

- 공개 읽기: 범위 `listings:read`(공개 키·비밀 키). 게시된 판만.
- 쓰기: 키의 범위 `listings:write` 와 로그인(Zitadel 토큰, "누구인가")이 함께 있어야 한다(ADR-0655 결정 6). 소유자는 자기 매물(`owner_member_id`)을, 중개사는 자기 사무소의 매물(`brokerage_id`, 소속은 도메인 3 이 답한다)을 쓴다.
- 검토(`published`·`rejected` 로의 전이)는 운영 직원의 역할(Zitadel 표준 역할 claim)만 한다.
- 범위 밖은 게이트웨이가 `403`, 남의 매물은 서비스가 `404` 다.

### 7. 감사 기록

모든 전이는 판과 같은 트랜잭션에서 감사 사슬(`audit.append`, ADR-0569)에 한 사건을 쓴다: 출처 `listing`, 행위자(회원·중개사·직원 id), 매물 id, 판, 전이, 사유. 감사 행을 쓰지 못하면 판도 들어가지 않는다.

### 8. 필드 진화

- 선택 필드 추가·삭제: 계약 수정뿐이다. 마이그레이션이 없다.
- 이름·뜻 바꾸기: 계약을 고치고, `x-listing.renamed_from` 이 옮기기 작업을 만든다. 그 작업은 이미 있는 판을 새 모양의 **새 판**으로 덧붙인다(행위자는 시스템). 옛 판은 그대로 남는다.
- 판마다 `contract` 열이 그 판의 계약을 적는다. 그래서 이력(Postgres·Iceberg 모두)은 언제나 자기가 쓰인 계약으로 읽힌다.
- 출시 전에는 계약 판이 하나다(v1 을 고친다). 출시 뒤에는 v1 안에서 더하기만 하고, 깨는 변경은 `listing.v2` 계약과 `/v2` 조작으로 낸다(ADR-0655 의 판 규칙).

### 9. 서비스

- `platforms/foundation-platform/services/foundation-listing-api` 하나다. ADR-0655 의 세 서비스 중 둘째다. 같은 게이트웨이·터널 뒤에 선다.
- 저장소는 플랫폼 RDS 의 `foundation` 데이터베이스 안 `listing` 스키마다. 새 인스턴스나 새 데이터베이스는 없다. 같은 마이그레이션이 만든다(호스트 장부에도 빈 스키마가 생긴다). 서비스를 배포하는 조각에서 그 스키마와 outbox 에만 권한이 있는 서비스 역할을 따로 만든다.
- 공짱의 매물 코드는 이 서비스로 옮겨 오고, gongzzang-api 는 BFF 로 줄어든다(ADR-0655). 옮기는 일은 경로마다 하나씩 한다.

## 결정 — 짓는 순서

각 조각은 위 끝 모습의 일부를 그대로 짓는다. 뒤 조각이 앞 조각의 구조를 바꾸지 않는다.

| 조각 | 짓는 것 | 끝 모습에서 |
|---|---|---|
| 1 (이 ADR 과 함께) | 계약, `listing` 스키마(판·현재 판·`contract` 열), 판과 outbox 사건을 한 문장으로 쓰는 덧붙이기, `GET /v1/listings/{listing_id}`(공개 규칙), OpenAPI 문서, 옛 공짱 가져오기와 그림자 대조 | §1 Postgres 쪽, §2, §3(입력 PNU 보존·place_id 열), §4, §5 의 공개 규칙 |
| 2 | `silver.listing_version` 적재 레인(outbox 사건 → Iceberg) | §1 레이크하우스 쪽 |
| 3 | 장소 해석: 쓰기와 가져온 판의 PNU → place_id(해석된 판을 새 판으로) | §3 |
| 4 | 쓰기 경로(초안·제출·검토·게시·내림), 로그인·범위·소유 확인, 감사 사슬, `If-Match` | §5·§6·§7 |
| 5 | 목록·개수(CQL2, 계약에서 생성한 필터 + place_id 조인), 검색 색인 | §2 필터 |
| 6 | 서비스 배포(서비스 역할, 게이트웨이), 공짱 웹이 이 경로를 읽게 바꾸기, 공짱 매물 코드 옮기기 | §9 |

**옛 공짱 가져오기(조각 1, 일회성).** 옛 운영 계정의 설정과 배포는 건드리지 않는다. 그 공개 API 만 읽는다(지도 표지 → 필지마다 매물 목록). 개인정보 필드는 읽은 자리에서 버리고, 공식 사실의 복사본도 버린다. 무엇을 버리고 무엇의 이름을 바꾸는지는 `config/gongzzang-listing-import.contract.json` 하나에 있다. 계약이 거절하는 필드가 하나라도 있으면 실행이 실패한다. 쓴 뒤에는 공개 읽기로 다시 읽어 필드마다 견준다. AWS 레인 `gongzzang_listing_import` 가 돌린다. 입력이 없는 레인이라 처음 한 번과 코드가 바뀔 때만 돈다. 출시 때 데이터 이전에도 쓰고, 이전이 끝나면 지운다(`one-off: 옛 공짱 매물 이전 완료`).

**조각 5 설계(2026-12-18, 코디네이터 결정 A).** 목록·지도·개수는 같은 질의 하나를 쓴다(OGC API Features 식).

- `GET /v1/listings?filter=…&filter-lang=cql2-json&bbox=…&limit&after`. `f=geojson` 이면 같은 결과를 FeatureCollection 으로 준다(지물 id = listing_id, 위치 = 대표 장소 필지의 중심점, 속성 = 매물 문서). `number_matched` 는 걸러진 건수다. `GET /v1/listings/queryables` 는 거를 수 있는 속성의 JSON Schema 다(OGC API Features Part 3).
- 필터는 계약 속성의 `x-listing.filter`(`op`: `in` | `range` | `eq`, 슬라이더는 `slider`)에서만 나온다. queryables 와 카탈로그 `listings` 칸이 그 생성물이다. 그 밖의 속성은 400 이다.
- CQL2 는 JSON 인코딩, Basic CQL2 와 `in`(and·or·not, 비교 6개, `isNull`, `in`)만 받는다. 판정은 목록 사본의 공개 문서 위에서 서비스가 직접 한다. 오픈소스 해석기를 쓰지 않는 이유: `cql2` 크레이트는 `serde_json` 의 `preserve_order` 를 켜서 작업공간 전체(workspace-hack)의 JSON 키 순서를 바꾸고, `ogc-cql2` 는 GEOS·PROJ C 라이브러리를 요구한다.
- 위치는 place_id 로만 잇는다(§3). 사본을 지을 때 장소 등록부의 현재 번호로 `gold.parcel_boundary_served` 의 중심점을 읽는다(둘 다 동반 표로, ADR-0656 §7). 위치가 없는 매물은 `bbox` 에 걸리지 않고, GeoJSON 의 geometry 가 null 이다.
- 건수가 늘면 같은 필터로 타일을 낸다. 서버 쪽만 바뀌고 질의 계약은 그대로다.
- 장소 쪽 필터(지역·지목·면적·용도지역·공시지가·최근 거래·건물 유무)는 1영역 `places` 칸이 정본이고 `gold.place_filter_attributes`(표 이름은 단수 규칙으로 `gold.place_filter_attribute`)에 place_id 로 조인한다(2026-12-18, 코디네이터). 목록 사본이 매물의 place_id 로 그 표의 현재 표 행을 읽어 매물 옆에 두고(문서에는 넣지 않는다), 장소 필터는 그 행만 본다. 필터마다 주인은 하나다: 매물 계약의 필터와 이름이 겹치면 queryables·웹 필터 목록 생성이 거부한다. 지역(`admin_code`, `op: prefix`)은 CQL2 `like` 에 '숫자…%' 꼴만 받는다. 표가 아직 비면 장소 필터는 아무 매물도 남기지 않는다(채우기는 1월 전국 실행).
- 공짱 웹의 필터 바·목록·지도가 이 질의로 옮겨 가는 변경에서, 옛 서버의 매물 필터·지도 표시 타일·마커 필터 등록부(마이그레이션 포함)를 지우고 카탈로그 `listings` 칸을 계약 생성물로 바꾼다.

## 결과

- 필드가 바뀌어도 고치는 곳은 계약 하나다. API 스키마·필터·검증이 따라가고, 저장소 열은 바뀌지 않는다.
- 공식 사실은 한 곳에만 있다. 매물 화면은 늘 최신 공식 값을 보여 준다.
- `attributes` 는 Postgres 가 열 타입으로 지켜 주지 않는다. 쓰기 길이 계약 검증 하나뿐이라, 쓰기는 이 서비스의 덧붙이기 한 곳만 한다.
- 옛 공개 API 의 개인정보 노출은 이 ADR 밖의 일이다. 옛 운영은 건드리지 않으므로 사장에게 보고만 한다.
