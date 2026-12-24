---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-12-20
---

# foundation-listing-api

API 플랫폼 도메인 2(매물)의 서비스입니다. 경로는 게시된 매물 하나 `GET /v1/listings/{listing_id}`(저장소에서 읽어 쓴 사람이 곧바로 봄)와 게시된 매물 목록·개수 `GET /v1/listings`(저장소에서 읽어 쓰기 직후 보임, `filter` 는 CQL2-JSON), 그 필터가 말할 수 있는 속성 `GET /v1/listings/queryables`(계약의 `x-listing.filter`) 입니다.

- 필드 정본: [`config/listing.contract.json`](../../config/listing.contract.json) — 쓰기 검증·API 스키마·(필터 조각에서) 필터가 모두 여기서 나옵니다. 필드는 코드에 없습니다.
- 계약 문서: [`generated/openapi/listing.v1.json`](../../generated/openapi/listing.v1.json) — `cargo run -p foundation-listing-api --bin export-listing-openapi -- generated/openapi/listing.v1.json`
- 저장소: 플랫폼 RDS `foundation` 의 `listing` 스키마. 판은 덧붙이기만 하고(`listing.listing_version`), 현재 판은 `listing.listing_current` 입니다.
- 목록(`src/lib.rs` `page`): 저장소의 판에 공개 규칙(`shown`, 하나 읽기와 같은 문장)을 돌려 읽고, 점·장소 속성은 매물의 `place_id` 로 레이크하우스에서 붙입니다(`src/places.rs`: 장소 등록부·필지 경계·장소 속성 표의 머리를 30초마다 묻고, 장소마다 기억했다가 머리가 움직이면 버림). 카탈로그는 서비스 주체의 것(`FOUNDATION_PLATFORM_LAKEHOUSE_*`)이고, 없거나 늦으면 점만 비고 목록은 그대로입니다. 레이크하우스 사본 `silver.listing_version` 은 이력·분석 기록으로 남습니다.
- 장소(`src/placing.rs`): 쓸 때 대표 PNU·자산 PNU 마다 데이터 API `GET /v1/places:lookup`(`FOUNDATION_PLATFORM_LISTING_API_DATA_API_URL`, VPC 안 이름)를 300ms 안에 한 번 묻는다. 찾으면 `place_id`, 그 PNU 의 장소가 없으면 `place_unresolved_reason: no_place_id`, 답을 못 받으면 `pending`. 필지가 그대로면 앞 판의 장소를 그대로 둔다(가격만 고친 공개 직거래가 재검토로 가지 않게). 서비스가 시작할 때와 5분마다 `pending`(그리고 사유 없는 옛 판)을 다시 묻고 `no_place_id` 는 하루에 한 번 다시 물어, 알게 되면 같은 상태의 새 판(계약의 `place`, by system, 감사 출처 `listing`·주체 system)을 붙인다. 장소를 추정하지 않는다.
- 쓰기(`src/write.rs`): `POST /v1/listings`(새 초안, 부른 회원이 소유자(중개보조원이면 사무소 대표), `brokerage_id` 는 그 소속일 때만), `PUT /v1/listings/{id}`(고친 새 초안), `POST /v1/listings/{id}:{submit|publish|reject|close}`. 전이와 누가 하는지는 계약의 `x-listing.transitions`·`reviewers` 가 정본입니다. 쓰기마다 `If-Match: "<판>"` 가 가장 새 판이어야 하고(없으면 428, 다르면 412), 새 판·outbox 사건·감사 사건(출처 `listing`)을 한 트랜잭션에 씁니다. 로그인은 Zitadel 토큰(`..._OIDC_ISSUER`·`..._OIDC_AUDIENCE`), 회원 id·사무소 소속은 회원 서비스(`..._MEMBER_API_URL`, VPC 안 사설 이름)가 답합니다. 셋 중 하나라도 없으면 쓰기는 `503` 입니다.
- 사무소 활동(`src/activity.rs`): 판마다 쓴 회원(`written_by`, 직원·시스템이면 없음)·무엇으로(`written_as`: representative·broker·assistant·business·staff·system)·동작(`action`)을 남기고, 감사 사건의 `after` 에도 같은 두 값을 넣습니다. 그 사무소의 대표만 `GET /v1/listings/activity?brokerage_id&limit&cursor` 로 사무소 매물의 판을 최근 것부터 읽습니다(아니면 403). 이름은 없습니다.
- 검토자 읽기(`src/write.rs`): `GET /v1/review/listings?limit&cursor`(검토 중인 매물, 오래 기다린 것부터, `{"listings":[…],"next_cursor"}`)와 `GET /v1/review/listings/{id}`(상태와 상관없이 가장 새 판). 토큰 역할이 계약의 `reviewers` 일 때만(아니면 403), 회원 서비스는 묻지 않습니다. GET 의 ETag 는 본문 해시라서, 게시·반려의 `If-Match` 는 문서의 `version` 으로 적습니다.
- 신고(`src/report.rs`): 회원이 게시된 매물을 `POST /v1/listings/{id}/reports`(`{reason, memo}`, 사유는 계약 `x-listing.report.reasons`)로 신고한다. 자기 매물은 403, 결정을 기다리는 같은 매물 신고가 있으면 409, 하루 `per_member_per_day` 를 넘으면 429. 검토자는 `GET /v1/review/reports`(결정 없는 신고, 오래된 것부터)·`GET /v1/review/reports/{id}`(매물 가장 새 판, 같은 매물의 다른 신고, 소유자의 게시 제한)를 읽고 `POST /v1/review/reports/{id}:decide`(`{decision, note, days}`)로 한 번 결정한다. `take_down` 은 게시 중인 매물을 같은 트랜잭션에서 닫고(`listing.close`) 그 매물은 다시 올리지 못하며(403 `taken_down`), `restrict` 는 소유자와 매물의 사무소가 그 일수 동안 새 매물·제출을 못 한다(403). 신고·결정은 덧붙이기만 하고(`listing.listing_report`·`listing_report_decision`), 각각 outbox 사건(`listing_report.filed.v1`·`decided.v1`)과 감사 사건(출처 `listing`, 메모 본문은 빼고)을 같은 트랜잭션에 쓴다. 결정된 신고는 결정한 날부터 `dispute_record` 날수가 지나면 `erase-owner` 가 `listing.listing_reports_past_retention` 으로 결정·사건과 함께 지운다. 결정이 없는 신고는 접수한 날부터 같은 날수를 센다.
- 탈퇴 회원 매물 닫기·보관 끝난 매물 지우기(`src/erase.rs`): `foundation-listing-api erase-owner --keep dispute_record=<일> --keep listing_advertisement=<일> [member_id…]` — 매일 삭제 run 이 개인정보 보관 계약의 일수를 넘겨 부릅니다(탈퇴 회원이 없는 날도). 닫은 뒤 그 일수가 지난 매물(가장 새 판이 closed)은 `listing.listings_past_retention` 이 모든 판과 그 outbox 사건을 지웁니다. 그 전에 삭제 run 이 `--photos` 로 그 매물들만 부르는 사진 키를 받아(`listing.photos_past_retention`, 아무것도 안 바꿈) 사진 저장소와 사본에서 먼저 지웁니다. 그 회원들이 소유한 매물 중 가장 새 판이 closed 가 아닌 것마다 그 판을 그대로 닫은 새 판(계약의 `erase` 전이, `by: system`, 경로 없음)을 outbox 사건·감사 사건(출처 `erasure`, id·판·상태만)과 한 트랜잭션에 씁니다. 연결은 `FOUNDATION_PLATFORM_LISTING_ERASE_DATABASE_URL`(역할 `foundation_listing_eraser`, 비밀번호는 `PGPASSWORD`)뿐이고, 결과는 JSON 한 줄 `{"owners","listings_closed","already_closed","listings_expired","reports_expired"}`, 다시 돌려도 바뀌는 것이 없습니다.
- 헬스: `/healthz`
