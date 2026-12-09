# ADR 0145: 지역 코드 변경의 정본은 하나다 — 코드 변경표와 필지 계보, 나머지는 거기서 파생한다

- Status: Accepted — 2026-12-08 덧붙임(30527 짝·격리 후보 검토)은 [ADR-0645](./0645-parcel-lineage-carries-only-official-pairs-and-inference-grades-review-queues-and-the-bake-gate-are-shelved.md)가 대체(Superseded in part by ADR-0645)
- Date: 2026-10-04
- Supersedes:
  - [ADR-0103](./0103-place-identity-outlives-administrative-code-changes.md) ②③ (시간 사전 `reference.legal_dong_code` 와 seed 부트스트랩)
  - [ADR-0105](./0105-the-canonical-transition-table-is-produced-from-the-derived-crosswalk.md) (전이표의 생산 경로)
  - [ADR-0113](./0113-parcel-lineage-absorbs-reorganizations-and-gates-every-map-bake.md) §5·§9 (계보 안의 동 짝 계산, 선행 코드 지도 CLI 파일)
  - [ADR-0143](./0143-legal-dong-code-changes-come-from-code-go-kr.md) §5 (저장된 시군구 대응표와 seed 대조)
- Amends: [ADR-0142](./0142-hub-register-pnu-loss-is-refused-at-derivation-and-at-load.md) (seed 의 역할)

## Context

"지역 코드 X 가 Y 로 바뀌었다(언제, 왜)"라는 같은 사실이 2026-10-04 기준 13곳에 있다(전수 조사). 운영 카탈로그를 실측한 결과는
다음과 같다.

| 보관처 | 단위 | 쓰는 곳 | 운영 행 |
|---|---|---|---|
| `reference.legal_dong_code` (ADR-0103) | 코드 이력 | 수동 실행만 | 표 없음, 읽는 코드 없음 |
| `sigungu-canonical-crosswalk.contract.json` | 시군구 27쌍 (손으로) | — | 파일 |
| `reference.sigungu_canonical_crosswalk` | 시군구 짝 | 쓰는 곳 **둘** | 표 없음 |
| `catalog.administrative_unit_transition` (ADR-0105) | 단위 전이 | 없음 | 행 없음으로 추정 |
| `reference.legal_dong_code_change` (ADR-0143/0144) | 동·시군구·시도 짝 | 계보 관리 작업(꺼짐) | 표 없음 |
| `legal_dong_predecessor_map.py` 산출 파일 | 동 짝 | 수동 CLI | 파일 |
| `silver.parcel_lineage` (ADR-0113) | 필지 짝 (동 짝은 매번 다시 계산) | 수동 | 표 없음 |
| `reference.legal_dong_code_snapshot` | code.go.kr 원본 목록 | 수동·계보 관리 | **53,387행** |
| `gold.place_id_registry` 등 | 장소 ID | 수동 | **5,067행** |

조사에서 결함 넷이 나왔다.

1. 시군구 짝 표에 쓰는 곳이 둘이다. 멱등 키가 달라 같은 짝이 두 번 기록될 수 있다.
2. 동 짝을 만드는 알고리즘이 둘이다(`parcel_lineage.pair_legal_dongs`, `code_go_kr_legal_dong.pair_changes`). 둘의 결과가 어긋날 수 있다.
3. 변경표는 필지 계보를 증거로 읽고, 필지 계보는 동 짝을 따로 계산한다. 서로가 서로를 읽는다.
4. 방향이 섞여 있다. 시군구 짝 표는 새 → 옛, 전이표와 ADR-0103 은 옛 → 새다.

운영에 데이터가 거의 없는 지금이 정리 비용이 가장 낮은 때다.

## Decision

1. **코드 단위(시도·시군구·동)의 정본은 `reference.legal_dong_code_change` 하나다.**
   - 원본 증거는 `reference.legal_dong_code_snapshot`(code.go.kr 전체 코드 표)이다.
   - 짝을 만드는 알고리즘은 하나(`pair_changes`, ADR-0144 순서)다.
   - 방향은 옛 → 새로 통일한다.
2. **필지 단위의 정본은 `silver.parcel_lineage` 하나다.**
   - 동 짝은 직접 계산하지 않고 1의 정본에서 읽는다.
   - 변경표는 필지 계보를 증거로 읽지 않는다. 필지고유번호변동연혁 같은 원천에서 직접 읽는다. 순환을 끊기 위해서다.
3. **나머지는 정본에서 파생하거나 폐기한다.**

   | 보관처 | 처리 |
   |---|---|
   | 시군구 대응표 (적재 프로그램이 읽는 것) | 1의 정본에서 `level='sigungu'` 를 뽑은 **파생 투영**. 저장된 표 `reference.sigungu_canonical_crosswalk` 는 폐기 |
   | 동 선행 코드 지도 (행정경계 ID 발행이 읽는 것) | 1의 정본에서 `level='dong'` 을 뽑은 파생. CLI 파일 폐기 |
   | 장소 ID 등록부 | 그대로. 동 짝은 1에서 읽음 |
   | `reference.legal_dong_code` 와 그 작업 | 폐기 (읽는 곳 없음) |
   | `catalog.administrative_unit_transition` | 소비자가 생기기 전까지 생산하지 않음. 필요해지면 1의 파생 |
   | 손으로 만든 27쌍 목록 | 시험 자료로만 남김. 운영 대조는 첫 실운영에서 1이 27쌍을 재현한 뒤 뺀다 |
   | 허브 임시값 코드·부재 시도 상한 | 코드 변경 사실이 아니라 허브 원천의 특성이다. 허브 원천 계약으로 옮김 (ADR-0142 검사는 유지) |

4. **가드.** 같은 짝을 두 곳 이상에 저장하는 코드가 다시 생기지 않게, 저장소 검사가 위 폐기 대상의 쓰기를 거부한다.
   검사가 정의 파일을 가리키게 하고, 형태를 문장으로 옮겨 적지 않는다.

## Consequences

- 지역 코드 변경 하나에 대해 "어디가 맞나"를 묻는 곳이 두 군데(코드·필지)로 줄어든다.
- 리더 다섯 곳을 바꿔야 한다: 필지 계보, 변경표 짝 만들기, 행정경계 ID 발행, 허브 적재 대응표, 관련 시험.
- 운영에 옮길 데이터는 거의 없다(정본 후보 표가 아직 없음). 원본 스냅숏 53,387행과 장소 ID 5,067행은 그대로 둔다.

## 2026-12-08 덧붙임: §2 — 짝이 없는 동 코드는 묶음을 거절하지 않고 필지 하나씩 격리한다 (W121g, 코디네이터 결정)

§2 는 동 짝을 계보가 계산하지 않고 변경표에서 읽게 했고, 그 구현은 "앞 판에 필지가 있고 뒤 판에 없는데 창 안에 짝이 없는 코드"를 보면
그 묶음(시도 하나)을 통째로 거절했다. 202610→202611 에서 필지 둘 때문에 경기(41)·충남(44) 전체의 계보가 서지 않았다(AWS `lineage_derive`,
12-05 부터): V-World 가 옛 코드로 남겨 두었다가 202611 판에서 고친 필지 4119010100101190002(부천 옛 동, 공식 지번이력의 짝
→4119210100 은 2024-01-01 효력)와 4450036029101900007(짝 기록 없음). 필지 하나가 시도 하나를 멈추는 것은 잘못이다.

- **창보다 먼저 효력이 생긴 공식 짝을 따른다.** 남아 있던 코드(창 안 짝도 분할도 없음)에 출처가 `official:parcel-history` 인 짝이 하나뿐이고
  그 효력일이 창의 시작보다 앞이면, 그 짝이 창 안의 짝처럼 그 코드의 필지를 옮긴다(`code_derived`, 증거 참조는 그 출처). 공식 자료에서 나온
  일반 규칙이고 그 밖의 출처(파생·스튜어드)의 옛 짝은 이 일을 하지 않는다.
- **그래도 짝이 없는 코드의 필지는 하나씩 격리한다.** 다른 규칙(이력 문장, 30527 번호 변동, 넓이·지목)이 잇지 못한 필지마다: 같은 시군구에
  같은 지번으로 새로 나타난 필지가 하나뿐이면 그것이 후보이고 `needs_review` 링크(증거 `same_lot_unrecorded_dong`)가 되어 스튜어드 검토
  큐에 항목 하나로 오른다. 스튜어드가 더니어에서 정한다(사장 단계 아님). 후보가 없거나 여럿이면 실행 요약(`quarantined.without_candidate`)과
  `parcel-lineage-quarantined` 줄, 레인의 경고가 그 필지를 이름으로 댄다. 묶음의 나머지는 그대로 서고 run 은 실패하지 않는다.
- 규칙 버전은 `parcel-lineage.v2` 그대로다: 바뀌는 것은 전에 거절된(행이 하나도 없는) 묶음뿐이고, 이미 선 묶음은 같은 입력에서 같은 행을
  낸다(픽스처의 행이 바뀌지 않음). 버전을 올리면 보관 확인이 모든 묶음을 다시 파생한다.
- 구현: `parcel_lineage_stage/derive.sql`(`late_pairs`, `quarantined`, `quarantine_links`), 요약의 `Quarantine`, 파생 명령과 레인의 보고;
  기준 커널 `parcel_lineage.py` 도 같은 규칙(`late_official_pairs`, `quarantine_links`)이다.

## 2026-12-09 덧붙임: §2 — 계보를 읽는 곳은 모두 한 읽기(`current_lineage`)를 거친다 (W134, 코디네이터 결정)

`silver.parcel_lineage` 는 모든 도출을 쌓는다. 규칙 판이 바뀌면 같은 묶음에 옛 규칙의 행과 새 규칙의 행이 함께 남는다(root ADR-0645 의
`parcel-lineage.v3` 가 그렇게 된다). 원 표를 그대로 읽는 곳은 두 규칙을 섞는다. 2026-12-09 운영 표는 v2 행만 있다(6,443,853 행, 판 쌍 3,
묶음 44). 그래서 지금은 섞이지 않지만, v3 가 첫 묶음을 쓰는 순간부터 섞인다.

- **한 읽기.** `parcel_lineage_stage::current_lineage` 가 판 쌍과 후계 시도마다 그것을 도출한 가장 새 규칙의 행을 낸다. 스튜어드 행은 함께
  낸다. 새 규칙이 아직 닿지 않은 묶음은 옛 규칙으로 읽힌다. 그래서 새 규칙이 묶음을 차례로 다시 도출하는 동안에도 읽는 쪽에 빈 묶음이 생기지
  않는다.
- **실행 표지(같은 날, root ADR-0645 덧붙임).** 도출은 한 번마다 묶음에 표지 한 줄을 `silver.parcel_lineage_run` 에 쓴다(0 행 포함).
  `current_lineage` 는 표지를 함께 읽어, 묶음마다 계보가 행을 다 가진 표지 가운데 가장 새 것의 실행 행만 낸다. 위의 "가장 새 규칙" 읽기는
  표지가 아직 없는 묶음에만 쓴다. 그래서 유일한 방법을 끈 묶음은 링크가 없다.
- **읽는 곳.** 법원경매·공매 배치(`court_kind_stage`, `onbid_kind_stage`), 실거래 배치(`real_transaction_versions_stage`), 필지 ID
  등록부(`parcel_registry_stage`). 표 이름은 `parcel_lineage_stage::LINEAGE_TABLE` 하나이고, 나머지 상수는 그것을 가리킨다. by-PNU 패널은
  계보를 읽지 않는다(`lineage_json` 은 비어 있다).
- **가드.** `parcel_lineage_stage/reader_tests.rs` 의 `every_lineage_reader_goes_through_current_lineage` 가 이 크레이트·by-PNU 크레이트·
  출판 서비스의 소스에서 `current_lineage` 를 거치지 않는 계보 읽기와, 표 이름을 다시 적은 곳을 거부한다. 예외는 도출 자신의 확인
  (`parcel_lineage_schedule.rs`)과, 스튜어드와 함께 빠지는 검토 큐·결정 접기다(root ADR-0645 §8).
- 실거래·경매·공매의 계보 걷기는 새 규칙의 `jibun_change`·`parcel_number_change` 도 같은 땅으로 본다(`lineage_carry::IDENTITY_RELATIONS`).
