# ADR 0647: 받아들임 관문은 목록 하나의 ODCS 품질 항목이고, 관문은 그 숫자를 읽어 쓰기 전에 판정한다

- Status: Accepted
- Date: 2026-12-09
- Builds on: [ADR-0123](./0123-data-contracts-are-generated-odcs-from-the-two-sources-that-already-own-the-facts.md)(데이터 계약은 ODCS),
  [ADR-0415](./0415-every-dataset-group-is-one-declared-definition-and-every-copy-is-generated-from-it.md)(definitions 가 자산 검사를 붙인다),
  [ADR-0001](./0001-monorepo-governance-and-conventions.md)(지킴이 정책)

## Context

데이터를 받아들이거나 거절하는 문턱(받아들임 관문)이 흩어져 있다. 2026-12-09 origin/main 을 쟀다(숨은 규칙 목록 3번).

1. **코드에 박힌 숫자 9개, 파일 6개.**

   | 파일 | 숫자 | 무엇 |
   |---|---|---|
   | orchestration/dagster/place_identity_checks.py | 0.01, 50, 4 | 원천 행의 필지 해석률이 떨어진 폭, 최소 건수, 잡음 폭 |
   | infra/lakehouse/spark/jobs/rt_molit_real_transaction.py | 50 | 실거래 미해석률을 읽는 최소 지번 수 |
   | crates/publisher/foundation-publisher-silver/src/rt_molit_silver_stage.rs | 50 | 같은 규칙의 Rust 사본(목록에 없던 것) |
   | services/foundation-outbox-publisher/src/gold_versions_support.rs | 0.5 | Gold versions 한 커밋이 바꿀 수 있는 키 비율 |
   | scripts/ops/shape-ledger-check.py | 10, 0.01 | 쓰기 증폭 배수와 키 비율 바닥 |
   | infra/lakehouse/spark/jobs/table_layout.py | 0.5 | 한 지역 읽기가 여는 파일 비율(목록에 없던 것) |

   실거래 최소 지번 수는 Python 적재와 Rust 적재에 따로 적혀 있었다. 둘을 같은 값으로 묶는 것이 없었다.
2. **계약 파일에 선언된 문턱 약 57개, 파일 7개.** gold-panel-rebuild(9), 실거래 silver_load(4), 법정동(4),
   지번 변경 이력(4), 연속지적도 판(5), r2 컷오버(1), 공공데이터 파일 bounds(30). 칸 이름이 파일마다 다르고
   (`max_row_loss_fraction`, `max_shrink_share`, `max_share`…), 이유가 적히지 않은 것이 20개가 넘는다.
3. **형식 후보.**

   | 후보 | 주는 것 | 안 맞는 점 |
   |---|---|---|
   | Dagster asset check(1.13.27 소스 확인) | 실행, 심각도, blocking, Pipes `report_asset_check`, 검사 `metadata` | 문턱을 선언하는 형식이 없다. `build_metadata_bounds_checks`(beta)는 물질화가 끝난 뒤 메타데이터 한 값의 상하한만 보고, 이유 칸도 이전 평가와의 비교도 없다 |
   | Soda Core(SodaCL) | 검사 선언과 SQL 스캔 | 쓰기 뒤 스캔뿐이라 쓰기 전에 막는 관문을 대신하지 못한다. 이전 값과의 비교는 Soda Cloud 몫이다. 엔진이 하나 더 생긴다 |
   | ODCS v3.1.0 `DataQuality`(공식 JSON 스키마 확인) | id, 이름, 설명, dimension, 심각도, businessImpact, 근거 링크, 연산자 이름. 저장소의 계약 표준이다 | 우리 관문은 library 지표로 표현되지 않아 `type: custom` 이고, custom 에는 연산자 칸이 없다 |

4. **판정 시점.** 쓰기는 append-only 다. 사후 검사가 실패해도 이미 붙은 버전은 지워지지 않고, blocking 검사는 아래 자산만
   멈춘다. 지금 관문은 커밋 전에 실행을 멈추거나(Gold versions 바뀐 키), 다 쌓은 뒤 실패로 드러낸다(실거래 미해석률).

## Decision

1. **목록 하나.** `platforms/foundation-platform/infra/lakehouse/contracts/acceptance-gates.contract.json` 이 모든 받아들임
   관문을 적는다. 관문 하나는 ODCS v3.1.0 `DataQuality` 항목 하나다(`type: custom`, `engine: foundation`).
   - 무엇을 재는지는 `description`, 실패하면 생기는 일은 `businessImpact`, 결정은 `authoritativeDefinitions`(ADR)에 쓴다.
   - 문턱은 `implementation.thresholds` 에 둔다. 하나마다 ODCS 연산자 이름 하나(`mustBeLessThan`,
     `mustBeLessOrEqualTo`, `mustBeGreaterThan`, `mustBeGreaterOrEqualTo`)와 `measure`, `unit`, `reason` 을 쓴다.
   - 재는 법의 숫자(바닥, 최소 표본)는 `implementation.arguments` 에 `value`, `unit`, `reason` 으로 쓴다.
   - 잰 근거가 없는 숫자는 이유를 지어내지 않는다. 그 값을 넣은 커밋을 `reason` 에 적고 `measured: false` 로 둔다.
   - 그 숫자를 읽는 파일은 `implementation.evaluatedBy` 에 적는다.
2. **판정은 지금처럼 실행 안에서, 쓰기 전에 한다.** 숫자만 목록에서 읽는다.
   - Python: `infra/lakehouse/spark/jobs/acceptance_gates.py`(표준 라이브러리만). `threshold(gate, name)` 은
     `Bound`(`admits`), `argument(gate, name)` 은 값을 준다.
   - Rust: `foundation_publisher_core::acceptance_gates`(`include_str!` 한 곳), 같은 두 함수.
   - 목록에 없는 관문이나 숫자는 오류다. 기본값은 없다.
3. **Dagster 에서 보인다.** asset_checks.py 의 검사 종류가 관문이면(`Kind.gate`) 그 검사의 metadata 에 관문의 문턱,
   인자, 이유를 싣는다. 실행 안에서 판정하는 관문은 Pipes `report_asset_check` 로 결과를 보내고, 검사가 그것을 다시
   보여 준다(load_checks·contract_checks 와 같은 길). 어느 자산이 어느 검사를 지는지는 계속 definitions 의
   `asset_checks` 가 정한다(ADR-0415). 목록은 관문의 내용(측정, 문턱, 이유)만 맡는다.
4. **지킴이.** `scripts/guard/acceptance-gates-come-from-the-list.sh` 가 세 가지를 지킨다.
   - 목록의 모양: ODCS DataQuality 칸만, 고유한 id, ODCS dimension, 문턱마다 숫자 연산자 하나와 이유.
   - 목록과 코드의 일치: `evaluatedBy` 파일이 있고 관문 id 를 쓰며, 선언된 숫자 이름을 그 파일 중 하나가 읽는다.
   - 관문 코드(`evaluatedBy` 파일과 `orchestration/dagster/*_checks.py`, 시험 밖)에 숫자로 쓴 문턱이 없다:
     문턱 이름(`MAX`·`MIN`·`LIMIT`·`FLOOR`·`SHARE`·`FRACTION` 등)의 상수에 숫자를 쓰지 않고, 0.0·1.0 이 아닌
     소수와 비교하지 않는다. 관문이 아닌 숫자는 `acceptance-gates: <왜>` 표시를 단다.

   실패가 막는 사고: 2026-12-09 관문의 숫자가 6개 파일에 박히고 5곳에 따로 선언되어, 실거래 최소 지번 수가
   Python 과 Rust 에 두 번 적혔다. 한쪽만 바꾸면 다른 쪽은 옛 값을 지키고, 데이터가 무엇에 왜 묶였는지 한 곳에서 말할 수 없었다.
5. **관문이 아닌 한도는 목록에 넣지 않는다.** 파일·행 크기, 실행당 개수, 재시도, 동시성, canary 요청 수, 증분과 전체를
   가르는 비율(`max_changed_key_fraction`), 컴팩션 계기, 실패 메시지의 예시 수.
6. **단계.** PR 하나씩, 값은 바꾸지 않는다.
   1. 목록, 읽기 함수 둘, 코드의 숫자 9개, Dagster 검사 metadata, 지킴이(이 ADR 과 함께).
   2. gold-panel-rebuild 의 9개.
   3. 실거래, 법정동, 지번 변경 이력, 연속지적도 판, r2 컷오버의 18개.
   4. 공공데이터 파일 bounds 의 30개(이유 출처 표시).
   5. 실행 안 관문의 Pipes 보고, definitions 의 연결.

   목록 말고 다른 곳에 문턱이 하나라도 남아 있으면 끝나지 않은 것이다.
7. **범위 밖.** 표 계약의 `quality_gates` 는 숫자 없는 규칙 이름(unique, not null)이다. ODCS library 지표
   (`duplicateValues`, `nullValues` mustBe 0)로 바꾸는 일은 따로 한다.

## Consequences

- 문턱을 바꾸는 것은 목록의 한 줄을 고치는 일이다. 이유가 그 옆에 있고, Python 과 Rust 가 같은 값을 읽는다.
- Rust 는 목록을 컴파일 때 싣는다(`tools/build-coupling/compile-time-reads.txt` 한 줄). 목록이 바뀌면 그 크레이트를
  다시 짓는다. 다른 계약 파일과 같다.
- 호스트가 `python3 -I` 로 돌리는 작업(실거래 적재의 `tables`)은 작업 폴더가 sys.path 에 없다. 그런 모듈은
  `acceptance_gates` 를 모듈 맨 위가 아니라 숫자가 필요한 함수 안에서 가져온다.
- 계약 파일에 남은 문턱은 2~4단계가 옮긴다. 그때까지 지킴이는 코드의 숫자만 막는다.

## 덧붙임 (2026-12-09, W137b 3단계): 서빙 SLO 는 이 목록에 넣지 않는다

- 결정 6 의 3단계에 적은 "r2 컷오버(1)" 는 덜 센 것이다. 서빙 SLO 의 문턱은 16개다. by-PNU 레인 컷오버 관문이 11개(가용성
  0.9995, 분석 범위 0.9, 지연 증가 6개, Worker CPU p99 10 ms 와 증가 4 ms, cold 읽기 중 R2 가 답하지 않은 몫 0.01)이고,
  canary 분석 범위 2개, 모니터 p95 2개, 레인 p95 1개가 더 있다.
- 이것들은 데이터의 받아들임이 아니라 서빙의 약속(지연, 가용성)이다. ODCS 에서는 DataQuality 가 아니라
  slaProperties 의 몫이다. 16개 모두 `definitions/platform.definition.json`(그 게이트웨이 산출물
  `config/r2-connections.contract.json`) 한 곳에 이유와 함께 있고, Rust 가 한 곳(`by_pnu_gateway_contract.rs`)에서
  읽는다. 정본이 이미 하나이므로 나누지 않는다. cold 몫 하나만 옮기면 한 SLO 가 두 곳으로 갈라진다.
- **경계.** 데이터의 받아들임 관문은 `acceptance-gates.contract.json`, 서빙 SLO 는 `platform.definition.json` 이다.
  다른 곳은 어느 쪽도 갖지 않는다.
- **지킴이 규칙 4.** 서빙 SLO 를 이름으로 읽는 파일(시험 밖)도 결정 4 의 셋째 규칙(코드에 숫자로 쓴 문턱이 없다)을
  지킨다. 이름은 정의 파일에서 읽는다: 게이트웨이 산출물의 서빙 구역(`cutover_gate`, `canary`, `monitor`,
  `by_pnu_lane_rule`)에서 문턱처럼 이름 붙은 숫자 칸이다. 결정 5 의 동시성, 요청 수, 재시도는 뺀다. 코드에 새 SLO
  숫자를 쓰면 CI 가 실패한다.
- 3단계가 옮긴 것: 법정동 3개(전체 표 행 바닥과 축소, 짝짓기의 다각형 아닌 경계 몫)와 지번 변경 이력 4개. 법정동의 넷째
  숫자 `pairing.jibun_overlap_min_share` 는 짝을 정하는 행 규칙이라 관문이 아니다. 실거래(4)와 연속지적도 판(5)의
  숫자는 Gold 의 code version 이 읽는 계약 칸이다. 그래서 계산에 들지 않는 칸 규칙(#2163)이 배포되고 해당 Gold 가 한 번
  커밋된 뒤에 따로 옮긴다.

## 덧붙임 (2026-12-09, W137b 5단계): 관문 검사는 목록이 정한 표에 생긴다 (결정 3 변경)

- **결정 3 을 바꾼다.** "어느 자산이 어느 검사를 지는지는 definitions 의 `asset_checks` 가 정한다"를 버린다. 관문마다
  목록이 판정하는 표를 적고(`implementation.tables`), 두 코드 위치가 모두 목록에서 검사를 만든다. definitions 에
  관문 검사를 손으로 적는 줄은 없다. 지킴이 규칙 2 와 호스트의 `asset_checks.declared` 가 그런 줄을 거부한다.

  | 위치 | 검사를 만드는 곳 | 판정 |
  |---|---|---|
  | AWS | `aws/definitions.py` `gate_specs`: 레인이 쓰는 표 가운데 목록이 이름 댄 표마다, 관문 id 를 이름으로 | 명령이 판정하는 자리에서 Pipes 로 보고한다(`foundation_publisher_core::pipes::gate_verdict`) |
  | 호스트(물러날 때까지) | `asset_checks.gate_checks`: 관문인 검사 종류(`Kind.gate`)만, 같은 목록의 표마다 | Dagster 검사가 직접 잰다(`parcel_source_resolution`) |

- **blocking 은 목록의 severity 다.** `error` 면 blocking 검사(ERROR)이고, `warning` 이면 보여 주기만 한다(WARN).
- **`tables` 의 뜻.** 표를 쓰는 실행이 그 관문을 판정하고 보고하는 표다. Gold versions 관문은 빌드가 쓰는 표
  (`KindBuild.table`)에 생긴다. 문턱의 키는 전처럼 빌드가 대체하는 표다. 커밋이 끝난 뒤 카탈로그 전체를 보는 두
  관문(`write_amplification`, `region_read_share`)은 쓰는 실행이 판정하지 않는다. 그래서 표를 적지 않고 검사도 없다.
  두 관문이 실패하면 모양 장부 검사 작업의 실패 메시지에 관문 id 가 남는다.
- **조사한 것(Dagster 1.13.27 소스, dagster-expert 참고).**
  1. blocking 검사가 ERROR 로 실패하면 Dagster 가 단계의 이벤트를 남긴 뒤 단계를 실패시킨다(`execute_step`,
     `DagsterAssetCheckFailedError`). 레인의 multi_asset 은 `can_subset=True` 라 출력이 필수가 아니다. 그래서 물질화
     없이 실패한 검사만 남겨도 된다. `output_required` 를 바꿀 일은 없다.
  2. `PipesSubprocessClient.run` 은 명령이 0 이 아닌 값으로 끝나면 세션 안에서 예외를 낸다. 세션은 돌려주지 않으므로
     명령이 그 전에 보고한 검사가 사라진다. 공개 API `open_pipes_session` 은 클라이언트 대신 직접 띄울 때 쓰라고
     문서화되어 있고, 세션을 남긴다. 그래서 레인 실행을 `open_pipes_session` 과 `Popen` 으로 바꿨다
     (`run_under_pipes`). 환경, SIGINT 전달, 종료 대기는 클라이언트와 같다. 실패한 실행에서도 명령이 보고한 관문
     검사는 남는다. `ready` 와 끝남 검사는 단계 자신의 판정이 이긴다(`step_results` 의 `decided`).
  3. Dagster 1.13.27 은 검사 명세의 metadata 를 화면으로 보내지 않는다(`AssetCheckNodeSnap` 에 그 칸이 없다).
     표의 화면에 보이는 숫자는 판정 결과의 metadata 다. 그래서 판정마다 잰 값과 문턱을 싣는다(5b).
- **나눔.** 5a 는 이 틀이다: 목록의 `tables`, 두 위치의 생성, Pipes 실행, Rust 보고 함수, 지킴이. 5b 는 판정하는
  자리마다 `gate_verdict` 를 부른다. Rust 판정 자리는 공공데이터 파일, 등록공장, 법정동 전체 표, 지번 변경 이력,
  실거래 Silver, by-PNU versions 빌드(행 손실, 바뀐 키 몫, 구역 범위, 단가 이력)다. 법정동 짝짓기의 다각형 몫은
  lineage stewardship 레인의 Python 단계가 판정한다. 그 단계는 세션 변수를 받지 않으므로, 그 판정을 누가 보고할지도
  5b 에서 정한다.
- `parcel_source_resolution` 은 호스트의 Trino 검사로만 판정된다. 그래서 AWS 의 네 표에서는 판정 결과 없는 검사로
  보인다. 호스트가 물러날 때(W136) 이 판정도 AWS 로 옮겨야 한다.
- 지킴이: 규칙 1 은 `tables` 가 겹침 없이 정렬된 목록인지 본다. 규칙 2 는 그 표가 레이크하우스 계약에 있는지,
  definitions 가 관문 검사를 적지 않았는지 본다.

## 덧붙임 (2026-12-09, W137b 5b단계): 판정하는 자리가 보고한다

- 판정하는 자리마다 `pipes::gate_verdict` 를 부른다: 공공데이터 파일·등록공장(`check_edition_size`), 법정동 전체 표
  (`check_table_size`), 지번 변경 이력 파일(`check_rows`), 실거래 Silver(`link_bound_breached`), by-PNU versions 빌드의
  행 손실과 바뀐 키 몫(`gold_versions_support::judge_commit`, 표 전체와 시도 커밋이 같은 함수), 구역 범위
  (`assert_coverage`), 단가 이력(문턱이 관문인 전국 검사).
- **한 실행에 한 검사에 한 결과.** Dagster 는 한 단계에서 같은 검사를 두 번 받지 않는다. 그런데 한 실행은 같은 표의
  관문을 여러 번 판정한다(시도마다, 파일마다). 그래서 처음 거부한 판정은 바로 보내고, 거부가 없으면 마지막 통과를
  결과(`outcome`)와 함께 보낸다. 오류로 끝난 실행도 그때까지 통과한 관문은 보낸다(`report_gate_passes`).
- 판정 결과의 metadata 에 잰 값과 문턱(`bound`)을 싣는다(위 조사 3).
- 목록이 표를 적지 않은 관문을 판정하면 그 판정은 오류다. 시험이 지킨다: 공공데이터 파일마다, 그리고 kind 표마다
  행 손실·바뀐 키 몫·(PNU 가 첫 키이고 `*_json` 구역이 있는 표면) 구역 범위·문턱이 관문인 전국 검사.
- 법정동 짝짓기의 다각형 몫은 짝짓기 규칙(Python)이 판정한다. 그 단계는 세션 변수를 받지 않는 자식이라 판정 결과를
  보내지 못한다. 거부하면 실행이 실패하고, 관문 id 가 든 오류가 실행 로그에 남는다(조사에서 표준 길이 없을 때 받아들인
  대안). 규칙을 `DuckDB` 로 옮기면(`lineage_stewardship_lane.rs` 머리말의 후보) 이 판정도 `gate_verdict` 로 보낸다.
- 행 손실 거부 메시지가 옛 자리(`gold-panel-rebuild.contract.json max_row_loss_fraction`) 대신 관문 `gold_row_loss` 를
  가리킨다.

## 덧붙임 (2026-12-11, W121g): 자식이 판정한 관문도 보내고, 여러 번 판정한 관문은 한 결과로 모은다 (5b 변경)

- **사고.** 2026-12-10 소유 versions 빌드 두 실행(006410b7, 33434dd2)에서 `gold_row_loss`·
  `gold_versions_changed_key_share` 가 Dagster 에 "the run reported no verdict of it" 로 떴다. 시도 29·46 을 바뀐 키 몫
  1.006 으로 보류한 진짜 빨강도 숫자 없이 보였다. 원인은 시도별 커밋이 아니었다. AWS 의 `run-gold-versions` 는 빌드
  명령을 자식으로 돌리고, 자식에게서 Pipes 세션 변수를 지운다(자식의 결과 보고가 실행의 세션을 닫지 않게). 그래서
  빌드가 `gate_verdict` 로 내린 판정이 하나도 Dagster 에 가지 않았다. 표 전체 커밋도 같았다.
- **자식은 판정을 실행에 넘긴다.** 실행이 자식을 띄울 때(`pipes::child_of_the_run`) 세션 변수를 지우는 대신
  `FOUNDATION_PIPES_GATE_RELAY` 에 파일 하나를 준다. 세션이 없는 자식은 판정마다 그 파일에 JSON 한 줄을 붙인다. 실행은
  자식이 끝나면(성공이든 실패든) 그 줄들을 제 판정으로 받는다(`GateRelay::take`). 자식의 실패가 먼저 보고된다.
- **한 검사에 한 결과, 모든 판정을 모아.** 5b 의 "처음 거부는 바로, 없으면 마지막 통과" 를 바꾼다. 실행은 (관문, 표)마다
  판정을 모두 모았다가 결과(`outcome`) 때, 오류로 끝나면 `main` 에서(`report_gates`) 하나로 보낸다. 모두 통과해야
  통과다. metadata 는 결정한 판정(처음 거부, 없으면 마지막 통과)의 것이고, 두 번 이상 판정했으면 횟수(`judgments`)와
  거부마다의 metadata(`refusals`: 보류한 시도와 그 숫자)를 더한다. 거부를 바로 보내지 않아도 되는 까닭: 표 전체 거부는
  오류로 끝나 `main` 이 보내고, 시도 거부는 실행이 다음 시도로 가므로 끝에서 모두 보낸다.
- 법정동 짝짓기 규칙(Python 자식)은 여전히 이 파일을 쓰지 않는다. 위 5b 의 대안 그대로다.
- **왜 자식에게 세션 변수를 그대로 주지 않나(코디네이터 확인 요청).** Dagster 의 메시지 처리기는 한 세션의 두 번째
  `opened` 를 세기만 하고, 첫 `closed` 뒤의 메시지는 경고("unexpected message received after closed")와 함께 받는다
  (dagster `_core/pipes/context.py` `PipesMessageHandler.handle_message`·`_handle_opened`·`_handle_closed`). 그러나 한 세션을
  두 프로세스가 쓰는 것은 문서에 없는 쓰임이다. 여러 외부 프로세스에 대해 Dagster 가 정한 길은 쓰는 쪽마다 따로 목적지를 두는
  `PipesCompositeMessageReader`(`@preview`)이고, 그 목적지는 실행 전에 정해야 하는데 자식은 명령이 실행 중에 띄운다. 또
  자식이 세션을 쓰면 자식의 결과(done 검사·materialization·`closed`)가 실행의 것과 겹치고, 한 (관문, 표)에 한 결과로 모으는
  일을 두 프로세스가 나눠 할 수 없다. 그래서 세션의 쓰는 쪽은 실행 하나로 두고, 자식은 판정만 실행에 넘긴다.

## 덧붙임 (2026-12-11, W134): 레인이 선언한 검사는 모두 보고하는 자리가 있다

- **사고.** 2026-12-09 19:08~20:05Z 에 `lineage_stewardship` 의 run 넷이 모두 일을 끝낸 뒤 실패했다(W129 발견). 오류는
  "did not yield or return expected outputs {…legal_dong_pairing_land_polygons}" 였다. 이 관문은 짝짓기 규칙(Python 자식)이
  판정하는데, 판정을 넘기지 않았다(5b, 위 W121g 덧붙임). 그런데 레인은 그 검사를 선언하고 있었다. #2222 뒤로는 그런 검사가
  실패 대신 매 run "판정 안 됨"으로 남는다. 실패는 사라지지만 판정도 사라진다.
- **같은 종류가 둘 더 있었다.** `parcel_source_resolution` 은 호스트의 Trino 검사만 판정한다(5a). 그런데 AWS 레인 셋
  (`court_auction_silver`, `onbid_public_auction_silver`, `rt_molit_real_transaction_silver`)이 그 검사를 선언했다.
  `served_current`(ADR-0616 덧붙임)는 by-PNU 굽기만 보고하는데, 모든 레인이 선언했다.
- **결정.**
  1. 짝짓기 규칙도 위 릴레이로 판정을 넘긴다. Python 에는 같은 줄을 쓰는 `acceptance_gates.relay_verdict` 를 둔다(Rust
     `gate_verdict` 의 자식 갈래와 같은 JSON 한 줄, 목록이 그 관문에 적은 표만). 규칙은 판마다 읽은 줄과 건너뛴 줄, 문턱을
     넘긴다. 거부할 때도 먼저 넘기고 실패한다. 판을 하나도 읽지 않은 run 은 넘기지 않으므로 판정 안 됨이다. 레인은 규칙을
     `child`(`pipes::child_of_the_run`)로 띄우므로 그 판정을 제 것으로 보고한다. 위 덧붙임의 "짝짓기 규칙은 이 파일을 쓰지
     않는다"를 이것으로 바꾼다.
  2. 관문은 레인의 run 이 판정할 때만 레인의 검사다. 목록의 `evaluatedBy` 에 Dagster 검사 모듈(`orchestration/dagster/`)
     밖의 코드가 있으면 레인의 명령이나 그 자식이 판정한다(`aws/definitions.py` `commanded`). 그래서
     `parcel_source_resolution` 은 AWS 레인에 선언하지 않는다. 5a 의 "AWS 의 네 표에서는 판정 결과 없는 검사로 보인다"를
     이것으로 바꾼다. 호스트가 물러날 때(W136) 이 판정을 레인이 돌리는 코드로 옮기면 검사도 다시 생긴다.
  3. `served_current` 는 그것을 보고하는 명령(`run-by-pnu-bake`)의 레인에만 선언한다(`findings.COMMAND`).
  4. 계약 시험이 지킨다(`test_dagster_aws_gates.EveryCheckALaneDeclaresHasItsReporter`). 레인이 선언한 검사는 단계 자신
     (모든 경로), run 의 summary, 레인의 명령 가운데 하나가 보고해야 한다. 관문이면 목록이 적은 파일이 그 id 로
     `gate_verdict` 나 `relay_verdict` 를 부르거나, 그 id 를 문턱으로 가진 전국 검사가 있어야 한다. `served_current` 면
     레인 명령의 소스가 `pipes::Findings` 를 보고해야 한다. 고치기 전 코드에서 이 시험은 관문 검사 넷(짝짓기 하나, 해석 셋)과
     by-PNU 굽기가 아닌 레인들의 `served_current` 를 이름으로 들며 실패했다.
