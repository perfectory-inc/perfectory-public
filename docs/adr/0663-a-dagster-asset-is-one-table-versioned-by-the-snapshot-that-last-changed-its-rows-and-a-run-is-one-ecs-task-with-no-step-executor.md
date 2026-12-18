# ADR 0663: Dagster 자산은 표 하나이고 그 버전은 행을 바꾼 마지막 스냅숏이며, 실행 하나는 ECS 작업 하나이고 단계 executor 는 쓰지 않는다

- Status: Accepted — 사장 2026-12-17("Dagster 를 완전히 대기업 수준으로", 설계 메모 v2 의 가·나 승인, 조건: 전환 칸은 이전하는 동안만), 코디네이터 2026-12-18(길 나: 단계 executor 뺌, 1c 시험 환경 만들지 않음, 번호 0663)
- Date: 2026-12-18
- Builds on: [ADR-0615](./0615-a-duckdb-gold-lane-is-a-dagster-asset-partitioned-by-sido-and-the-status-of-a-part-is-dagsters-not-ours.md)(조각 상태는 Dagster 의 것), [ADR-0653](./0653-a-lane-s-code-version-is-its-entry-rust-and-the-code-versions-its-shared-modules-declare.md)(레인 code_version 은 그 레인이 돌리는 Rust), [ADR-0656](./0656-a-versioned-table-keeps-its-current-rows-in-a-companion-current-table-that-the-commit-of-each-append-follows-for-the-keys-it-touched.md)(동반 표 `__current`), [ADR-0609](./0609-the-data-catalogs-facts-live-in-files-and-apis-we-own-and-datahub-is-removed-run-history-from-dagster-quality-results-as-dagster-asset-checks-generated-from-the-contracts.md) 2026-12-16 덧붙임 3(커밋마다 행 계정)

## 맥락

- 2026-12-17 에 인천 확인이 멈췄다. 데이터 API 의 init 이 읽는 `silver.legal_dong_code_current` 가 비어 있었다. 그 표는 큰 레인(`lineage_stewardship`, xlarge) 안의 곁가지 계산이라, 표 하나를 채우려면 큰 레인 전체를 돌려야 했다.
- 같은 모양이 레인 전체에 있다. 레인 하나가 표 여럿을 쓰고, 데이터 버전은 실행 id 하나다. 그래서 표 하나만 바뀌어도 그 레인이 쓰는 모든 표의 아래가 깬다. 부모 표와 `__current` 도 같은 버전을 받는다.
- 실측(2026-12-18, Dagster 실행 4,526건): 실행의 90% 가 단계 하나다. 레인을 표로 쪼개도 작업 수는 실행 수 × 2 정도다.
- `dagster-aws` 0.29.27 소스: `ecs_executor` 가 띄운 단계 작업은 run worker 메모리(`ecs/executor.py` `_launched_tasks`)에만 있다. `EcsRunLauncher.terminate` 는 run worker 만 멈춘다(`ecs/launcher.py:670-690`). run worker 가 죽으면 단계 작업은 고아로 계속 돌고, 재시도가 새 단계를 띄우면 같은 표를 쓰는 이가 둘이 된다.

## 결정

1. **자산 하나 = 표 하나.** 계산된 현재 표(`legal_dong_code_current`)는 자기 레인(`run-computed-current-table`, small)이고, 그 표 하나가 그 레인의 자산이다. 입력 표의 데이터 버전이 움직일 때와 그날(KST)의 박자에 깬다. 큰 레인에서는 그 계산을 뺐다.
2. **표마다 데이터 버전 = 행을 바꾼 마지막 스냅숏.** 계약의 레인 칸 `asset_model: table` 인 레인에서 각 Iceberg 표의 버전은 행을 바꾼 가장 새 스냅숏이다. 합치기(`replace`)는 행을 바꾸지 않으므로 건너뛴다.
   - Rust 가 기록한다(`snapshot_id`): 붙이기(`commit_line`), 동반 표 따라가기, 계산 표(`current_table.rs` `record_rows_head`).
   - 답이 이미 표에 있으면 쓰지 않는다. 그러면 머리가 그대로라 버전도 그대로다.
   - 계약 검사는 이 실행이 바꾼 표만 판정한다(`definitions.changed_in`).
3. **계산 표도 행 계정을 남긴다.** 계산 배치는 쓴 행을 무리별로 세어 표 전체를 바꾸는 계정(`RowAccount::replacing_all`)으로 기록한다. 쓰지 않았으면 계정이 없고, 행은 이전 평가와 같아야 한다. 동반 표 따라가기는 계약이 없으므로 부모 표의 계약이 판정한다.
4. **동반 표는 그것을 읽는 레인의 입력 자산이다.** `collect_lane.input_tables` 가 고정 스냅숏으로만 읽는 표와 그 동반 표를 뺀 select 권한을 입력으로 둔다. 동반 표는 부모와 따로 버전이 매겨지므로, 동반 표의 첫 빌드나 따라가기가 그것을 읽는 Gold 를 깨운다.
5. **실행: 실행 하나 = ECS 작업 하나(`EcsRunLauncher`). 단계 executor(`ecs_executor`)는 쓰지 않는다.** 크기와 역할은 실행 꼬리표(`ecs/cpu`·`ecs/memory`·`ecs/task_overrides`)로 정한다. Dagster 의 표준 구성이다. 근거는 맥락의 고아 작업이다. 꼬리표를 나르는 센서 줄이기는 4 단계에서 다른 길로 한다.
6. **전환 칸은 이전하는 동안만 둔다.** `asset_model: lane|table`(`definitions.ASSET_MODELS`)은 레인을 하나씩 옮기는 동안만 있다. 마지막 단계가 이 칸과 레인 단위 옛 장치를 지운다. 받아들임은 `asset_model` grep 0 건이다. 출시 전에는 옛 판을 공존시키지 않는다.
7. **레인 code_version 은 행을 바꾸는 계약 부분만 센다.** 진입 모듈이 `include_str!` 하는 JSON 계약은 `platform_files` 와 같은 공용 부품(`job_code_version._lane_digest`, 재빌드 계약의 `code_version.row_neutral`)으로 센다. `$comment`·`reason`·`*_reason`·`description` 같은 글만 고친 커밋은 어떤 레인도 다시 돌리지 않는다. SQL 등 다른 포함 파일은 전처럼 바이트로 센다.
8. **쓰는 시험의 격리는 반쪽으로 만들지 않는다.** 쓰기 없는 시험(정의 적재, 조건 평가, 표마다 버전 계산)은 CI·로컬에서 한다. 쓰는 확인은 운영의 한 시도(인천)에서 그림자 검사와 함께 한다. 진짜 격리(시험 웨어하우스와 시험 레인 역할)는 출시 전 필수로 `docs/roadmap/production-readiness.md` 우선순위 0 에 있다. 같은 Dagster 인스턴스에 코드 위치만 더하면 데몬·launcher·역할을 운영과 같이 써서 운영 표에 쓴다.

## 결과

- 첫 실행에서 결함 둘이 드러나 고쳤다(2026-12-18).
  - 쓰기 ATTACH 의 `READ_WRITE` 를 duckdb-iceberg 가 거절했다("Unhandled options found: read_write"). `READ_ONLY false` 로 바꿨다. 동반 표를 두는 모든 레인이 같은 길을 쓴다.
  - 계산 표가 행 계정을 남기지 않아 행 검사가 0 행을 기대했다(`{"all": [0, 30313]}`). 결정 3 으로 고쳤다.
- `legal_dong_code_current` 는 채워졌다(30,313 행). 검사 통과는 그날(KST)의 다음 실행에서 확인한다.
- 중개업 구성원 레인 시범 실행은 성공했다. 레인 역할·크기·승인 꼬리표가 맞았다. 원천 판이 이미 실려 있어 바뀐 행은 0 이었다. 부모와 동반 표의 버전이 따로 움직이는 것은 새 판에서 본다.
- 결정 7 로 JSON 을 싣는 레인 70 개의 code_version 이 한 번 움직인다. 12월에는 자동화가 멈춰 있으므로 바로 다시 돌지 않고, 1월 목록(`code-changed-lanes`)에 오른다.
- 단계 executor 를 쓰지 않으므로 0 단계에서 잰 비용 증가(+11%, 월 약 18 USD)는 생기지 않는다.
- 다음: 전환 칸으로 레인을 하나씩 옮긴다(2 단계). 표 여럿을 쓰는 명령 약 10 개는 표마다 보고하거나 부분 선택한다(3 단계). 옛 장치를 지운다(4 단계).

## 개정

- 2026-12-18: 결정 6 의 받아들임을 채웠다. 표를 쓰는 레인(Lakekeeper 쓰기 권한이 있는 83 개)은 모두 공용 커밋 두 길(`lakehouse_data_commit` 의 붙이기, `current_table` 의 동반·계산 표)로만 Iceberg 에 쓴다. 두 길 모두 행을 바꾼 스냅숏을 기록하므로 레인을 하나씩 옮길 까닭이 없었다. 그래서 모든 레인을 한 번에 표 단위 버전으로 옮겼고, `asset_model` 칸·`ASSET_MODELS`·레인 단위 버전(바뀐 실행이 모든 표에 실행 id 를 주던 것)을 지웠다(grep 0). 표가 아닌 자산(파일·조각·타일·굽기)은 전처럼 실행 id 다. 실행 확인은 12월에 인천 한 시도의 그림자 실행으로 하고, 전국 실행은 1월 목록에 둔다.
- 2026-12-18: 결정 5 의 "꼬리표를 나르는 센서 줄이기"는 하지 않는다. 선언형 자동화가 띄우는 실행에 꼬리표를 다는 Dagster 의 문서화된 길은 `AutomationConditionSensorDefinition(run_tags=…)` 하나다(1.13 docs, automation-condition-sensors "Adding run tags"). 레인마다 역할·크기 꼬리표가 다르므로 레인마다 자동화 센서 하나가 표준이다. 줄이려면 단계 executor(결정 5 가 거절)나 꼬리표를 고르는 자체 launcher(재발명)가 필요하다. 그래서 4 단계의 받아들임에서 "꼬리표 센서 0"을 뺀다. 센서 이름이 그대로이므로 12월에 저장된 STOPPED 상태도 그대로 산다(새 이름의 센서는 RUNNING 으로 시작한다).
- 2026-12-18 (코디네이터 승인): 메모 §5 가 비워 둔 "dg·폴더 이동"의 목표 모양. (1) `orchestration/dagster` 는 dg 프로젝트 패키지 `foundation_dagster` 가 되고 모듈 사이의 `sys.path` 끼우기를 지운다. (2) Component 는 `ContractLanes` 하나다: `build_defs` 가 지금처럼 `aws-platform.contract.json` 의 `collect.lanes` 에서 자산·센서·잡을 만든다. 레인의 정본은 계약 그대로이고 레인마다 YAML 로 쪼개지 않는다. (3) Rust 가 `include_str!` 하는 데이터셋 계약은 옮기지 않는다(경로와 code_version 이 모두 움직인다). `dagster-dg-cli` 는 실행 이미지에 넣지 않고 CI 잠금(`requirements-ci.txt`, 실행 잠금을 제약으로)에만 둔다. 이동 전에도 `dg.toml` 로 CI 가 `dg check defs` 와 바탕 대비 정의 diff(`scripts/ci/dagster_defs_diff.py`, 검토용)를 돌린다. 시도 파티션(R4)은 이동과 독립이고 둘 다 1월 실행 전에 착지한다.
- 2026-12-18 (코디네이터 정정, 저장소 대개편 v3 승인 뒤): 위 줄의 (3)과 폴더 위치는 v3 를 따른다. 데이터셋 계약·SQL 도 `datasets/<층>/<이름>/` 로 옮기고, dg 프로젝트와 `ContractLanes` 는 `orchestration/` 에 둔다. 옮겨도 재계산이 없도록 레인 판에서 폴더를 먼저 뺐다(ADR-0653 2026-12-18 덧붙임). 이동 커밋은 `DEFS_SAME=1 bash scripts/verify/foundation-dagster-aws.sh` 로 증명한다. 자산 키·검사·잡·센서·일정 이름, 레인 판, 센서·일정의 기본 상태가 하나라도 바뀌면 실패한다(이름이 바뀐 센서는 저장된 상태가 없어 기본 상태로 시작한다: paused-2026-12).
- 2026-12-18 (시도 파티션 조각 3): 시도마다 커밋하는 표의 빌드는 `FOUNDATION_PLATFORM_GOLD_VERSIONS_PARTITIONS`(실행의 Dagster 파티션)가 없는 실행을 거절하고, "할 일 없음"은 받은 시도만 본다(`kind_versions_build`; 후보 리허설만 예외). 시도마다 커밋하는 Gold 는 열한 개가 아니라 열여덟이다: 땅 섹션 빌드 일곱(용도지역·공시지가·토지특성·임야대장·토지이동이력·대지권·규제구역)이 Rust 에서 시도마다 커밋하면서 작업 정의에 `commits: as_it_goes` 가 빠져 있었다. 일곱에 그것을 적어 파티션(과 Spot)에 넣고, 실행 용량 시험이 `run-gold-versions` 레인마다 "작업이 as_it_goes" 와 "Rust `per_sido_commits`" 가 같은지 본다. 레인 판은 하나도 움직이지 않는다(실행을 가르는 배관이고 행을 바꾸지 않는다).
