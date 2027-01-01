---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2027-01-01
---

# foundation-listing-api

매물 서비스입니다. 매물을 쓰고, 심사하고, 보이는 일을 모두 여기서 합니다. 매물의 정본은 플랫폼 DB `foundation` 의 `listing` 스키마입니다.

## 어디에 무엇이 있나

| 알고 싶은 것 | 정본 |
|---|---|
| 매물에 적는 칸, 중개 매물에 꼭 적을 것(`x-listing.advertised`), 필터, 한도, 사진 규칙, 신고의 까닭과 결정 | [`config/listing.contract.json`](../../config/listing.contract.json) |
| 길과 답의 모양 | [`generated/openapi/listing.v1.json`](../../generated/openapi/listing.v1.json) |
| 매물이 서 있는 자리와 한 걸음마다 갈 수 있는 곳 | `src/listing/state.rs` (순수 함수 하나) |
| 누가 할 수 있나, 다시 심사가 필요한가 | `src/listing/rules.rs` |
| 저장: 판을 하나 더하고 지금 한 줄을 바꿈 | `src/listing/store.rs` |
| 지금 누구에게 보이나 | `src/visible.rs` (SQL 조각 하나, 읽는 곳이 모두 이것을 씀) |
| 공개된 매물에 대한 답을 언제까지 다시 쓰나 | `src/edition.rs` |

## 매물은 두 마디로 서 있다

`publication`(무엇이 나가 있나: `unpublished`, `published`, `closed`)과 `revision`(무엇을 고치는 중인가: `none`, `draft`, `in_review`, `rejected`)을 따로 적습니다. 그래서 공개된 매물을 고치는 동안에도 공개된 판은 그대로 보입니다.

- 쓰기는 `listing.listing_version` 에 판을 하나 더하고 `listing.listing` 의 한 줄을 바꿉니다. 판은 고치거나 지우지 않습니다.
- 고치는 쓰기는 `If-Match: "<판>"` 이 가장 새 판이어야 합니다. 없으면 428, 다르면 412 입니다.
- 영업정지·회원 정지·탈퇴는 매물에 아무것도 쓰지 않습니다. 매물을 읽을 때 회원 쪽 뷰에 묻기 때문에 풀리면 바로 다시 보입니다.
- 거절하는 답은 모두 `code` 와 한국어 `detail` 을 싣습니다. 화면은 `detail` 을 그대로 보입니다(`src/refusal.rs`).

## 사진은 줄인 크기로만 보인다

올린 파일은 비공개이고, 화면에는 필지 앞문이 볼 때 줄여 낸 크기만 나갑니다(`jobs/platform.definition.json` 의 `parcel_media.marked`). 누구나 보는 매물의 사진은 표시 객체가 있는 동안 그대로 열리고, 나머지는 볼 수 있는 사람의 답에 실린 짧은 표로 열립니다. 파일 그대로의 주소는 직원이 매물을 확인할 때만 나갑니다(`src/photo.rs`).

## 같은 답은 한 번만 만든다

목록·수·단지마다의 수·지도 조각은 주소, 누구의 눈인가(`visible::Eye`), 지금 나가 있는 것의 이름(`listing.out_edition`) 셋으로 정해집니다. 셋이 같으면 매물을 읽지 않고 앞의 답을 주거나 304 로 답합니다.

- 그 이름은 나가 있는 매물이 남에게 달리 보이게 하는 트랜잭션이 끝날 때 바뀝니다. 표의 트리거가 하는 일이라 쓰는 쪽은 신경 쓸 것이 없습니다. 매물 표에 칸을 더하면 저절로 남에게 말하는 것으로 셉니다. 아니면 `listing.told_alike` 에 적습니다.
- 아무도 쓰지 않는데 달라지는 것(계약의 마지막 날, 답할 기한, 정지가 풀리는 때)은 이름 뒤의 시각이 맡습니다. 그런 것을 더하면 `edition.rs` 의 `NOW` 에도 더합니다.
- 자기 것이 더 보이는 회원의 답은 기억하지 않습니다. 사업자 대표끼리, 그 밖의 모두끼리는 같은 답을 나눠 씁니다.

## 매물이 있는 곳

쓸 때 데이터 API 에 필지마다 `place_id` 를 한 번 묻습니다(`src/place.rs`). 답을 못 받으면 매물은 그대로 저장되고 뒤에서 다시 묻습니다. 장소를 짐작하지 않습니다.

필지 번호는 그 문에서 한 번 장소로 바뀌고, 그 뒤로 찾기(`?pnu=`), 지도의 점, "같은 땅인가" 는 모두 장소로 봅니다. 땅이 나뉘거나 합쳐져 끝나면 매물은 지금 그 자리에 선 필지에서 찾힙니다: 줄의 `now_at` 이 필지마다 그 자리의 장소입니다. 매물이 말하는 번호와 알던 면적, 용도지역은 그대로입니다.

점·주소·면적·지목·용도지역은 공개 문서에서 읽어 매물 줄에 적어 둡니다(`src/place/values.rs`). 쓸 때마다 읽고, 공개된 매물은 필지의 판이 바뀌면 바로, 그대로여도 하루에 한 번 다시 읽습니다. 답 가운데 하나라도 다른 판의 것이면 아무것도 적지 않고 다음 1분에 다시 읽습니다. 고치는 중에 땅을 옮긴 매물은 주소와 면적이 비어 있습니다. 서비스는 문을 열기 전에 밀린 것을 한 바퀴 읽습니다.

㎡당 값은 무엇의 값인지 알 때만 셉니다. 땅도 파는지 말하지 않은 건물 매매에는 값이 없습니다.

## 매일 도는 명령

| 명령 | 하는 일 | 부르는 곳 |
|---|---|---|
| `erase-owner` | 지워진 회원의 매물에서 그 사람을 뗀다. 조직의 매물은 조직에 넘기고 조직 없는 옛 매물은 닫는다. 보관이 끝난 매물과 신고를 지운다. 적은 줄이 하나도 남지 않은 사진은 `--photos` 가 키로 답하고, 파일을 지운 뒤 `--photos-left` 로 잊는다. | `orchestration/foundation_dagster/privacy.py` |
| `wind-up` | 폐업했거나 돌아올 사람이 없는 조직의 매물을 닫는다. | `orchestration/foundation_dagster/member_standing.py` |

두 명령은 저마다 다른 DB 역할로 돌고, 그 역할은 닫거나 넘기는 판만 쓸 수 있습니다.

## 돌리기

- 계약 문서를 다시 쓰기: `cargo run -p foundation-listing-api --bin export-listing-openapi -- generated/openapi/listing.v1.json`
- 시험은 PostGIS 가 든 빈 DB 가 있어야 하고 CI 가 돌립니다(`tests/service`).
- 살아 있는지: `/healthz`
