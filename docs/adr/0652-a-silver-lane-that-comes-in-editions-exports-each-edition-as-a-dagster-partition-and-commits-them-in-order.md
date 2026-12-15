# ADR 0652: 판으로 오는 Silver 레인은 판마다 Dagster 동적 파티션으로 내보내고, 표 자산이 판 순서대로 커밋한다

- Status: Accepted
- Date: 2026-12-15
- Related: [ADR-0169](./0169-silver-lanes-pick-their-source-release-from-the-ledger-and-refresh-themselves.md) §2–4(레인이 원장의 완성된 판을 오래된 것부터 싣는다),
  [ADR-0599](./0599-a-silver-release-is-compared-by-duckdb-from-a-local-copy-and-appended-in-one-commit-so-the-lanes-need-no-branch-and-no-spark.md)(판 하나는 DuckDB 커밋 하나),
  [ADR-0618](./0618-a-tile-bake-is-a-dagster-asset-partitioned-by-feature-id-prefix-and-one-asset-that-merges-gates-and-promotes.md) §2(타일 레인의 동적 파티션과 병합: 같은 틀),
  [ADR-0623](./0623-an-aws-job-starts-by-condition-reaches-the-lakehouse-through-short-credentials-vended-per-lane-and-has-no-time-number-of-its-own.md)(레인은 입력의 데이터 버전으로 시작한다),
  [ADR-0630](./0630-an-aws-lane-runs-once-at-a-time-by-dagster-pools-and-the-run-queue-limit-comes-from-the-measured-database-not-from-run-kinds.md) §3(레인 풀)

## Context

VWorld 토지 레인 9개(`silver_refresh_land_*`)는 판(vintage) 하나가 지역마다 Bronze 객체 하나다. 지금까지 런 하나가
다음을 모두 손으로 했다.

| 자리 | 손으로 한 것 | Dagster 에 이미 있는 것 |
|---|---|---|
| 판 안의 지역 | `land.rs` `export_side_by_side`: 첫 지역의 메모리 정점(`cgroup_peak_bytes`)으로 `workers_that_fit` 를 재서 스레드 풀 | 실행 단위가 각자 태스크 |
| 판들 | `refresh_land` 가 판마다 내보내기→커밋을 차례로 도는 루프 | 동적 파티션(판 하나 = 파티션 하나), 실패·재시도·상태 |
| 순서 | 루프 순서 | 파티션 전부에 의존하는 자산 하나(`AllPartitionMapping`) |

- 2026-10-11 양도 이력 17개 지역이 차례로 60분 걸려서 풀이 생겼다. W138 은 HUB 부분 레인의 같은 풀을 #2361 에서
  지웠고, 토지 쪽 풀이 이 부류의 마지막이었다.
- 판이 여러 개 밀리면(표를 다시 만들 때, 원천이 여러 판을 한꺼번에 올릴 때) 런 하나가 모두 지고 간다. 중간에
  실패하면 Dagster 는 어느 판이 실패했는지 모르고 런 전체를 다시 한다.
- 이 틀은 타일 레인(ADR-0618 §2: 시도마다 동적 파티션, 병합 자산 하나)에 이미 있다.

## Decision

1. 판으로 오는 레인은 계약 `collect.lanes.<id>.editions: true` 를 적는다(이유는 `collect.editions_reason`). 지금은
   토지 레인 9개다. Rust 시험 `every_land_lane_on_aws_runs_by_edition` 이 "토지 계약 레인 ⇔ `editions`" 를 지킨다.
2. 그런 레인은 Dagster 자산 셋이고, 한 명령(`run-silver-refresh`)의 단계 셋이다(`<prefix>_STEP`,
   `orchestration/dagster/aws/edition_lane.py`, `silver_refresh.rs` `LandStep`).
   - `silver/<job>/editions`(단계 `editions`): 표에 없는 판, 오래된 것부터. 새 판은 동적 파티션
     `<job>_editions` 에 더한다(더하기만). 입력의 데이터 버전·코드가 바뀌면 시작한다.
   - `silver/<job>/exports`(단계 `export`, `<prefix>_EDITION`): 판 하나의 지역을 작업 저장소에 내보낸다. 파티션마다
     런 하나·태스크 하나. 새 파티션이면 시작하고(`on_missing`), 실패한 것은 대기 cron 에 다시 시작한다. 풀이 없어
     판들은 나란히 돈다. 판 안의 지역은 차례로 돌고, 지역마다 DuckDB 가 태스크의 모든 스레드를 쓴다.
   - 레인의 표 자산(단계 `commit`, `<prefix>_EXPORTED` = `{판: 행 수}`): 모든 내보내기에 의존하고, 레인 풀에서 한
     번에 하나다. 표에 없는 판을 오래된 것부터 커밋한다. 내보내기가 없는 판을 만나면 거기서 멈춘다
     (`waits_for_export`). 그래서 더 새 판이 먼저 커밋되어 옛 판이 `newer_release_loaded` 로 영영 빠지는 일이 없다.
3. 커밋은 현재 내보내기 코드 버전으로 만든 내보내기만 받는다. 내보내기의 코드 버전은 레인 표의 선언된 재구성
   (`reconciler.rebuild`)만 담는다. 표를 다시 만들면 모든 판을 다시 내보내고, 다른 릴리스는 이미 실은 판을 다시
   내보내지 않는다. 작업 저장소의 넘김은 일주일 산다(`collect.work_store`).
4. 명령은 풀도, 판 루프도, 단계 추측도 갖지 않는다. 단계가 없거나 내보내기에 판이 없거나 커밋에 내보내기 목록이
   없으면 거절한다(`a_land_run_takes_the_step_dagster_names`). `export_side_by_side` 와
   `process_memory::workers_that_fit` 는 지운다.

## Consequences

- 판 하나의 시간은 지역이 차례로 돌아서 풀 때보다 늘 수 있다. 판 여러 개는 나란히 돌아서 밀린 판의 총 시간이 준다.
  실측(20251104 판, 기준 26분 48초)은 W144 worker_done 에 적는다.
- 판마다 ECS 태스크를 하나씩 띄운다. 밀린 판 N 개는 xlarge 태스크 N 개다. 런 큐의 `max_concurrent_runs` 가 상한이다.
- 같은 부류로 남은 것: HUB 레인의 판 루프(`silver_refresh.rs` `run_lane`)와 `refresh_each_object`, HUB 묶음의 마감
  시간 대기열(`run_family`), `parcel_boundaries_silver_load` 의 판 루프, `data_go_kr_file_data_collect` 의 런당
  상한(`owed_past`). 같은 `edition_lane` 으로 옮긴다.
- 넘김 키는 판의 파일 이름만 담는다. 일주일 안에 같은 판을 다시 내보내면 이미 있는 넘김을 쓴다(`already_present`).

## 2026-12-16 덧붙임: 넘김 키에 판이 들어간다 (W144 실측)

위 결과의 "넘김 키는 판의 파일 이름만 담는다"는 위험보다 컸다. V-World 는 한 지역의 ZIP 을 모든 판에서 같은 이름으로 낸다
(`20171128DS00148-1273.zip` 은 20251104 판에도 있다). 그래서 판의 첫 AWS 실측(토지이용계획 20251104, run `87a63f70`)은
12-12 의 넘김을 이미 있는 것으로 보고 10 초에 끝났다. 판이 각자 파티션으로 나란히 내보내지면 두 판이 한 키에 쓰거나, 한 판이
다른 판의 넘김(다른 출처 식별자의 행)을 제 것으로 커밋할 수 있었다.

- 넘김 키는 `<handoff_prefix>/<판>/<파일 이름>.parquet` 이다(`LandRule::handoff_key(vintage, object)`). 판은 영숫자 한 낱말이어야 한다.
- 같은 판을 일주일 안에 다시 내보내면 여전히 제 넘김을 다시 쓴다. 그건 같은 판의 같은 내용이다.
- 가드: `each_object_is_exported_to_its_own_handoff_under_the_release_id` 가 판이 다르면 키가 다름을 본다.
