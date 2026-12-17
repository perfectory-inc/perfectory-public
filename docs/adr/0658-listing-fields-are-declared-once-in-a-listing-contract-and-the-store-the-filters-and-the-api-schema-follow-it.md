# ADR 0658: 매물 필드는 매물 계약 하나에 선언하고, 저장소·필터·API 스키마가 그것을 따른다 (데이터 API 2영역)

- Status: Accepted — 사장 2026-12-17 (스레드 4 기본안 승인: 플랫폼 쪽 매물 서비스, 플랫폼 Postgres, 공짱 매물 코드는 옮기고 공짱은 BFF, 첫 조각 `GET /v1/listings/{id}`, 실데이터 확인은 옛 공짱의 게시 매물을 읽기 전용으로). 사장 덧붙임: 매물 필드는 앞으로 더 고도화·개편된다 → 필드를 코드에 박지 말 것.
- Date: 2026-12-17
- Builds on: [ADR-0655](./0655-one-api-platform-one-gateway-one-openapi-document-one-key-system-with-three-domains-and-scoped-keys.md)(API 플랫폼 하나, 도메인 셋, 매물 도메인의 경계), [ADR-0646](./0646-every-parcel-source-reaches-a-place-in-three-steps-a-pnu-as-of-its-own-date-one-bridge-to-place-id-and-joins-on-place-id-only.md)(PNU 는 장소 해석기를 지난다)

## 맥락

| 사실 | 근거 |
|---|---|
| 공짱 저장소의 매물은 고정 열 15개짜리 표 하나다(유형 6·거래 3·가격·보증금·월세·면적·제목·설명). 필터 목록(`filter-catalog.contract.json` 의 `listings`)과 Rust 엔티티가 그 열을 따로 적는다 | `products/gongzzang/migrations/20260719000102_core_tables.sql`, `crates/listing-domain/src/entity.rs` |
| 운영 중인 옛 공짱(673325085549)의 게시 매물 100건은 훨씬 넓다: 매물 하나에 자산(건물·토지·호실) 1~5개, 자산마다 건물 옵션 40여 개(천장 높이·호이스트·전력·오폐수·진입 차량…), 점유 상태, 입주 시기, 태그, 사진, 서식 있는 설명 | 2026-12-17 공개 API `GET /api/public/sale-properties/{id}` 100건을 읽어 셈 |
| 옛 공개 API 는 로그인 없이 담당자·매도인·중개사의 이름과 휴대폰 번호를 내준다 | 같은 100건: `contactPhone` 100, `externalSellerPhone` 5, `brokerOfficeInfo.phoneNumber` 5 |
| 사장: 매물 필드는 앞으로 더 고도화·개편된다 | 2026-12-17 |

필드를 표 열·Rust 구조체·필터 목록·OpenAPI 에 각각 적으면, 필드 하나를 바꿀 때마다 마이그레이션과 네 군데 수정이 따라온다. 지금 공짱이 그렇다.

## 결정

1. **매물 필드의 정본은 `platforms/foundation-platform/config/listing.contract.json` 하나다.** JSON Schema 2020-12 문서이고, 속성마다 뜻(한글 설명)·타입·값 목록·단위를 적는다. `x-listing` 이 저장 위치와 공개 여부를 적는다.
2. **생성물은 계약을 따른다.**
   - **API 스키마:** OpenAPI 3.1 은 JSON Schema 2020-12 를 그대로 쓴다. 그래서 `platforms/foundation-platform/docs/openapi/listing.v1.json` 의 `Listing` 스키마는 계약 문서 그 자체다(`x-` 키와 메모만 빼고, `$defs` 는 components 로 올린다). 서비스의 `export-listing-openapi` 가 쓰고, 시험이 커밋된 문서와 견준다. 웹·CRM 의 TS 타입은 거기서 `openapi-typescript` 로 나온다.
   - **필터:** CQL2 허용 속성과 OGC `queryables` 는 계약에서 `x-listing.filter` 가 붙은 속성이다. 지금 손으로 적은 `filter-catalog.contract.json` 의 `listings` 칸은 매물 필터 조각에서 이 생성물로 바뀐다.
   - **쓰기 검증:** 서버는 쓰기마다 같은 계약으로 본문을 검증한다(`jsonschema` 크레이트, 워크스페이스에 이미 있다).
3. **저장소는 고정 열 몇 개와 `attributes jsonb` 하나다.** 고정 열은 필드 개편과 무관한 것만이다: `listing_id`(UUID v7), `status`, `version`, 시각들, `owner_member_id`·`brokerage_id`(회원과 고객 도메인의 id, 공개되지 않는다), `primary_pnu`·`place_id`. 계약에서 `x-listing.store: column` 인 속성이 곧 공개되는 고정 열이고, 시험이 둘을 같게 지킨다. 읽기는 데이터베이스가 고정 열과 `attributes` 를 합쳐 계약 모양으로 낸다. 그래서 서비스 코드에도 필드 이름이 없다. 나머지 필드는 모두 `attributes` 에 계약 모양 그대로 들어간다. 그래서:
   - 필드 추가와 선택 필드 삭제는 계약 수정뿐이다. 마이그레이션이 없다.
   - 이름 바꾸기와 뜻 바꾸기는 계약 수정 + 이미 쌓인 판을 새 모양으로 옮기는 작업 하나다(계약의 `x-listing.renamed_from` 이 그 작업을 만든다. 첫 개편 때 짓는다).
   - 필터에 걸리는 속성은 계약에서 식 색인(expression index)을 생성한다(필터 조각 때). 지금 필터 목록의 `listings` 칸은 공짱의 옛 매물 표를 위한 것이라, 공짱이 이 서비스로 옮겨 올 때 함께 바뀐다.
4. **바뀐 기록은 덧붙이기만 한다.** `listing.listing_version` 이 판마다 한 행(고정 열 + `attributes` 전부)을 쌓는다. 새 판은 그 매물의 가장 새 판 + 1 일 때만 들어간다. 현재 상태는 각 매물의 가장 새 판이다(뷰 `listing.listing_current`). 지우거나 고치지 않는다: 런타임 역할은 읽기와 덧붙이기 권한만 갖는다.
5. **생애는 `draft → in_review → published → closed` 다.** 게시된(`published`) 매물만 공개 읽기에 나온다. 나머지는 `404` 다(있는지조차 알리지 않는다).
6. **매물에는 개인정보가 없다.** 소유자·담당자·매도인·중개사의 이름과 연락처는 회원과 고객 도메인(ADR-0655 도메인 3)에 있고, 매물은 그 id 만 가진다. 계약의 어떤 속성도 사람의 이름·전화·이메일을 담지 않는다(계약 시험이 막는다).
7. **서비스는 `platforms/foundation-platform/services/foundation-listing-api` 하나다.** ADR-0655 의 세 서비스 중 둘째다. 저장소는 플랫폼 RDS 의 `foundation` 데이터베이스 안 `listing` 스키마다. 새 인스턴스나 새 데이터베이스를 만들지 않는다. 같은 마이그레이션이 만들고(호스트 장부에도 빈 스키마가 생긴다), 첫 조각의 가져오기는 런타임 역할로 쓴다. 서비스를 배포하는 조각에서 그 스키마에만 권한이 있는 서비스 역할을 따로 만든다. 회원과 고객(도메인 3)은 따로 격리하지만, 매물은 공개 데이터라 그럴 필요가 없다.
8. **첫 경로는 `GET /v1/listings/{listing_id}` 다.** 게시된 매물 하나를 계약 모양 JSON 으로 돌려준다. 같은 게이트웨이와 터널 뒤에 선다(ADR-0655 결정 6).
9. **옛 공짱 매물은 읽기 전용으로 한 번 가져와 그림자로 맞춘다.** 옛 운영 계정의 설정과 배포는 건드리지 않고, 그 공개 API 로 게시 매물을 읽는다. 개인정보 필드는 읽은 자리에서 버리고, 계약 모양으로 옮겨 저장소에 쓴다. 그다음 새 경로의 응답과 옛 상세를 필드마다 견준다. 옮기는 대응표는 출시 때 데이터 이전에도 쓰고, 이전이 끝나면 지운다(`one-off: 옛 공짱 매물 이전 완료`).
10. **공짱의 매물 코드는 이 서비스로 옮겨 오고, gongzzang-api 는 BFF 로 줄어든다**(ADR-0655). 옮기는 일은 경로마다 하나씩 한다. 첫 조각에서는 공짱을 건드리지 않는다.

## 결과

- 필드가 바뀌어도 고치는 곳은 계약 하나다. API 스키마·필터·검증이 같이 따라간다. 저장소 열은 바뀌지 않는다.
- `attributes` 는 Postgres 가 열 타입으로 지켜 주지 않는다. 쓰기 길이 계약 검증 하나뿐이라, 쓰기는 서비스 한 곳만 한다(다른 쓰기 길이 생기면 그것도 같은 검증을 지난다).
- 옛 공개 API 의 개인정보 노출은 이 ADR 밖의 일이다. 옛 운영은 건드리지 않으므로, 사장에게 보고만 한다.
- 남은 조각: 쓰기 경로(초안·검토·게시, 범위 키와 로그인), 목록·개수(CQL2, 계약에서 생성한 필터), 장소 해석(PNU → place_id, ADR-0646), 공짱 웹이 이 경로를 읽게 바꾸기.
