---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2027-01-02
---

# Foundation 스튜어드십

자동 도출이 가르지 못한 항목을 사람이 결정하는 경계다. 항목은 두 종류(`unit`)다: 필지 계보(`parcel`)와
폐지된 법정동 코드의 짝(`legal_dong`). 화면은 더니어가 맡고, 이 영역은 결정의 규칙과
저장을 소유한다.

- `stewardship-domain` — 순수 규칙: 근거 지문, 결정 검사, 두 사람 승인, 멱등 키, 맡기 만료
- `stewardship-application` — 저장소 포트(`LineageStewardshipStore`)
- `stewardship-infrastructure` — `PostgreSQL` 구현 둘. 직원의 것은 결정을 한 번에 하나씩 하며 그때의 줄로 규칙을 다시 돌고,
  레인의 것(`lanes.rs`)은 목록을 바꿔 넣고 결정을 읽기만 한다
- 결정과 승인은 Bronze 에 먼저 한 줄씩 적는다(`perfectory__lineage_decision`, `perfectory__lineage_approval`). 못 적으면
  결정이 안 된 것이다. 파일의 이름이 그 결정의 번호라 한 번호에 한 줄만 선다: 결정의 번호는 누른 사람과 `Idempotency-Key`,
  승인의 번호는 그 결정으로 정해진다. 직원 서비스는 뜰 때와 결정할 때마다 두 쪽을 맞춰, 표에 없는 줄을 Bronze 에서
  넣는다. 그래서 적다가 끊긴 답을 다시 보내면 앞의 것이 답으로 온다. 맡기는 시간이 지나면 끝나므로 적지 않는다
- 표: 사람이 한 일은 `staff`(맡기·결정·승인), 레인이 다시 만드는 목록은 `lineage.review_item`. 레인의 역할은 `staff` 에
  쓰지 못한다. 결정·승인은 append-only, 자기 승인은 트리거가 거부.
  `20261016120000_steward_review_items_have_a_kind.sql` — unit 별 코드 형식·상태, 법정동 근거(`evidence_json`)
- 검증: `cargo test -p stewardship-domain`, Postgres 시험은 `-- --ignored`

## API (`services/foundation-api`, 직원 토큰만)

| 경로 | 권한 | 하는 일 |
|---|---|---|
| `GET /catalog/v1/lineage-review/items` | `foundation.lineage:review` | 목록(종류·상태·코드 앞자리·미결정만·커서) |
| `GET /catalog/v1/lineage-review/items/{id}` | `review` | 후보·근거 지문·맡은 사람·결정 이력 |
| `POST .../items/{id}/claim`, `.../release` | `review` | 30분 맡기, 반납 |
| `POST .../items/{id}/decisions[?dry_run=true]` | `review` | 결정. `Idempotency-Key` 필수(미리 검사 제외) |
| `POST /catalog/v1/lineage-review/decisions/{id}/approval` | `foundation.lineage:adjudicate` | 두 사람이 필요한 결정의 승인·거절 |

역할(`identity-platform` 정책): `LINEAGE_STEWARD` = review, `LINEAGE_ADJUDICATOR` = review + adjudicate,
`MASTER_ADMIN` = 전부. 요청·응답 타입은 `foundation-contracts::lineage_review` 이고 더니어가 그대로 쓴다.

## 레이크하우스로 접기

1. `foundation-outbox-publisher export-lineage-steward-fold` — 서 있고(대체 안 됨), 효력 있는(승인 불필요 또는 승인됨)
   결정을 계보 행 파일로 쓴다. 결정이 제 근거(후보의 관계, 앞뒤 판, 지문)를 가지므로 목록은 보지 않는다. 행 모양은 `stewardship_domain::fold::lineage_row`.
2. `foundation-outbox-publisher append-lineage-steward-fold` — 파일을 다시 검사하고, 발행기 안의 DuckDB 가 행을 준비해
   발행기가 `silver.parcel_lineage` 에 한 번의 Iceberg 추가 커밋으로 덧붙인다(Spark 세션을 열지 않는다).
   결정 id 로 만든 run id 라 재실행해도 두 번 쌓이지 않는다.

법정동 짝은 `export-legal-dong-steward-decisions` 가 서 있는 승인을 내보내고, 짝 맞추기
(`legal_dong_code_change_pairs.py --steward-decision-export`)가 다시 검사해 `silver.legal_dong_code_change` 에
쌓는다. 목록은 짝 맞추기의 `--review-handoff-output` 을
`load-lineage-review-items` 가 적재한다(AWS 레인 `lineage_stewardship`). 필지와 땅을 못 찾은 원천 행의 목록은 레인
`lineage_review_queue` 가 레이크하우스에서 셈해 바로 넣는다(원천 하나가 목록 하나라, 못 읽은 원천의 항목은 그대로 남는다).

계보를 읽는 넷(검토 목록·검문·패널 속성 붙이기·필지 ID 원장)은 모두 `lineage_review_queue.steward_resolved` 로 읽는다:
근거가 그대로인 결정은 그 필지의 도출 행을 대신하고, 근거가 바뀐 결정은 효력을 잃어 필지가 검토 목록에 다시 오른다.

