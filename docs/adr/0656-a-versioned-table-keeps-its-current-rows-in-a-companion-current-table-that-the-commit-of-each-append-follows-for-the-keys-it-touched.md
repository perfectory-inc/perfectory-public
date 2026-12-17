# ADR 0656: 버전을 쌓는 표는 현재 행을 동반 표 `<표>__current` 에 두고, 덧붙임 커밋마다 그 커밋이 건드린 키만 따라간다

- Status: Accepted — 코디네이터 2026-12-16(SSOT 항목 2 설계 메모 승인, 조건 넷: 표마다 쓰는 이 하나·Dagster 풀로 직렬, R2 관리 합치기가 merge-on-read 삭제를 다루는지 확인, 레인당 5 USD 아래면 진행, #2506 별도), 번호 msg_9756de35039a. 사장 2026-12-16: "레인은 계약의 선언, 엔진 하나가 표·검사·경보를 만든다", "DuckDB MERGE, SQLMesh 아님", "첫 빌드는 레인의 다음 정상 실행 안에서(부분), 따로 대량 작업 없음"
- Date: 2026-12-16
- Builds on: [ADR-0564](./0564-a-gold-of-row-versions-is-born-as-its-own-versions-table-beside-the-replaced-one-and-its-current-row-rule-is-rendered-once-in-the-contract-artifact.md) §4(현재 행 규칙은 계약에 한 번), [ADR-0559](./0559-duckdb-in-the-publisher-runs-every-transform-and-query-spark-keeps-only-table-maintenance-and-a-transform-moves-only-on-an-engine-equality-verdict.md) §4·[ADR-0560](./0560-the-publisher-commits-duckdb-staged-parquet-with-iceberg-rust-fast-append-and-only-tables-whose-commit-is-an-append-move-off-spark.md) §2(커밋은 발행기 — 이 결정이 예외 하나를 둔다), [ADR-0626](./0626-every-kind-of-data-name-has-one-home-every-other-spelling-is-generated-and-a-name-outside-the-rules-is-refused.md) 규칙 7(동반 표 이름 `__<역할>`), [ADR-0630](./0630-an-aws-lane-runs-once-at-a-time-by-dagster-pools-and-the-run-queue-limit-comes-from-the-measured-database-not-from-run-kinds.md) §3(레인마다 풀 하나, 칸 하나)

## 맥락

`LatestPerKey` 표(75개)는 키의 모든 버전을 쌓고, 어느 행이 현재인지는 계약의 규칙(`current_rows_sql`)이 정한다. 규칙은 한 곳에 있지만 **읽는 이마다 전 이력을 다시 순위 매긴다**: 용도지역 Gold 는 `silver.land_use_plan` 957,261,996 행(측정)을 매번 순위 매기다 15.3 GiB 상한에서 멈췄고(2026-12-16), 표 건강 검사·레인의 "최신 보유분"(W147: 한 번에 싣는 에너지 레인의 `newest_held` 가 None)도 각자 같은 일을 한다.

## 결정

1. **동반 표.** 현재 행을 두는 표는 부모 계약을 동반 이름 `<표>__current` 로 둔 계약이다(`lakehouse-domain` `current_tables()`, 모든 `LatestPerKey` 계약에서 생성; 계약 산출물 `current_table`): 같은 열·규칙·분할·정렬. 이름 규칙의 역할에 `current` 를 더한다. 조정기(`lakehouse-catalog-reconcile`)가 계약에서 만들고, 쓰기 방식 속성(`write.delete/update/merge.mode=merge-on-read`)을 둔다. Lakekeeper 선언·작업 표 목록은 부모를 쓰는 레인에게 동반 표 쓰기를 생성기가 함께 준다(`declared_definitions.py` — 손 목록 없음).
2. **커밋 한 곳.** `LakehouseDataCommitter` 의 덧붙임이 커밋한 직후, 부모가 동반 표를 두면 따라간다(`CurrentRows`, 바이너리가 한 번 등록). 동반 표의 속성 `foundation.current-of-snapshot` 이 서 있는 부모 스냅숏이다.
   - 그것이 이번 커밋의 부모 스냅숏이면: 이번 커밋이 올린 파일(실행 디스크의 준비 파일)의 키만, (동반 표의 그 키 행 ∪ 새 행) 위의 규칙으로 다시 고른다. 오래된 버전은 현재 행이나 제거 표시에 이미 밀리므로 전 이력 위의 규칙과 같다.
   - 그 사이 스냅숏이 파일만 다시 쓴 것(`replace`, R2·Spark 합치기)이면 같은 행으로 본다. 동반 표가 이미 머리의 행에 서 있으면 아무것도 하지 않는다.
   - 아니면(첫 빌드, 놓친 커밋): 부모의 머리에서 모든 키를, 키 첫 열 앞 두 글자 → 다섯 글자 조각마다 로컬 분할 후 규칙(용도지역 Gold 의 시군구 방식과 같음).
   - 바꾸기는 한 트랜잭션: 그 키 행 `DELETE` + 새 현재 행 `INSERT`. 동점 유지(`keep_ties`) 표도 같은 길이다.
3. **DuckDB 만 이 표를 쓴다 — ADR-0559 §4·0560 §2 의 예외.** iceberg-rust 0.11 의 트랜잭션은 덧붙임뿐이라 삭제를 쓸 수 없다. 동반 표는 요약 속성을 읽는 이가 없는 읽기 모델이므로 `DuckDbParquetStage::open_keeping_current_tables` 한 곳만 카탈로그를 `READ_WRITE` 로 붙인다. 부모 표의 커밋은 계속 발행기의 `fast_append` 다.
4. **쓰는 이 하나.** 부모를 쓰는 레인의 실행 안에서만 쓰이고, 레인은 Dagster 풀 칸 하나로 한 번에 한 실행이다.
5. **계산 원천.** 다른 표에서 계산하는 현재 표(`COMPUTED_CURRENT_TABLES`: 표 계약·입력·배치 이름·결과 표)도 같은 길이다. 배치는 그 뜻을 가진 단계가 SQL 로 쓰고(첫째: `silver.legal_dong_code_current` = SSOT 항목 1 의 `code_current_compute`), 입력은 머리 스냅숏으로 고정(`{<입력>}`)하며 `{today}` 는 실행일 KST. 입력의 커밋과 입력을 쓰는 레인의 실행이 입력 머리나 날이 움직였을 때만(`foundation.computed-from`) 행을 통째로 바꾸고 같은 대조를 한다. 그래프에서 입력을 쓰는 레인이 이 표를 먹이므로 쓰기 권한은 생성기가 준다.
6. **단계.** 그림자 → 전환. 그림자 동안(`silver.land_use_plan` 하나) 따라가기 실패는 경고였다. **전환(2026-12-17, W148):** 모든 `LatestPerKey` 표(142개)가 동반 표를 두고(목록은 계약에서 생성, 손으로 세우는 것 없음), 따라가기 실패는 실행의 오류다. 따라간 동반 표는 속성 `foundation.current-snapshot` 에 자기 스냅숏을 남긴다.
7. **읽는 이 — 동반 표뿐(2026-12-18 개정, 코디네이터 결정 A: 우회 없이 fail-closed).** 규칙은 현재 행 위에서 멱등이므로 읽는 이는 규칙을 그대로 부르고 *관계만* 바꾼다: 버전을 쌓는 표는 언제나 동반 표의 `current-snapshot`(`IcebergRestCatalog::load_current_pin` — `current-of-snapshot` 이 핀과 같은 행, 사이가 합치기뿐)으로 읽고, 이력 위의 규칙으로 대신 읽지 않는다.
   - Gold 빌드(`gold_versions_commit::current_pins`, 네 빌드 모두): 동반 표가 서 있지 않은 입력이 있으면 읽기 전에 멈추고 결과 `held`(요약 `current_table_unbuilt`)로 끝난다. Dagster 는 코드 변경 보류와 같은 모양으로 보인다: 완료 검사 WARN, `not run`·`held` 메타데이터, 경보 없음, 그 물질화는 아무것도 정착시키지 않는다(`alerts.settled`). 더니어는 레인의 실행·검사를 Dagster 화면으로 넘기므로 같은 표시를 본다. `Source::current` 는 핀 없는 동반 표를 이력으로 바꿔 읽지 않고 거절한다(빠진 연결을 숨기지 않는 안전망).
   - 동반 핀은 `NearbyPins` 로만 넘기고 빌드의 정체성 — pins·data_version·run_id — 에는 넣지 않는다. 커밋은 그것을 따로 `foundation.current-snapshots` 에 남기고, 부분 실행의 옛 쪽(base)은 base 가 남긴 그 스냅숏으로 읽는다. base 가 남기지 않았거나(이 개정 전 커밋) 동반 표가 그 스냅숏을 더 갖지 않으면 그 입력은 잃은 핀(`lost`)이라 모든 키를 짓는다(옛 쪽을 읽지 않고 digest 가 바뀐 키만 덧붙임).
   - SQL 검사는 `lakehouse-query` 의 `{current}`: 동반 표 위의 규칙. 서 있지 않으면 답에 `held` 를 달고 SQL 을 돌리지 않으며, 표 건강 검사는 같은 모양(WARN, `not run`·`held`)으로 남긴다.
   - **쓰는 이(2026-12-18 추가, 코디네이터: 스스로 끝나는 첫 채움).** 버전을 쌓는 표를 쓰는 이 — Silver 적재의 패스(`TablePass`)와 판 비교(`append_release`) — 도 머리의 행을 동반 표로만 읽는다(`silver_load_pass::rows_at_head`). 읽기 전에 동반 표를 머리로 데려오고(`follow_current_of`), 한 번도 지어지지 않았으면 부모 이력의 `total-records` 가 표 관리 계약의 `current_table_first_fill.max_history_rows`(5천만 행; 12-16 `silver.building_register_unit_area` 1억 3,117만 행 순위가 16 GiB 작업에서 메모리 부족) 이하일 때 그 자리에서 짓는다. 그래서 첫 실행부터 쓰는 이는 이력을 읽지 않고, 이력 위의 규칙은 동반 표를 짓는 따라가기 한 곳뿐이다(영구 두 길 없음, 시험 `a_writer_reads_its_current_table_and_never_its_history`). 상한을 넘는 표는 짓지 않고 실행이 `held`(`CurrentTableUnbuilt`, 요약 `current_table_unbuilt`)로 끝난다 — 1월 승인 첫 채움 몫(§8). 판 비교의 순서 검사(`refuse_out_of_order`)만은 늦게 실린 제거 표시를 보려고 이력 전체를 본다(규칙이 아닌 한 열 검사).
   - 그래서 되돌림 길이던 #2503(시군구 분할: `current_rows_per_region`·`regional.rs`)·#2511(16 버킷)·`lakehouse-query` 의 `filter` 는 지웠다.
8. **큰 표의 첫 빌드는 승인된 전국 실행에서만(2026-12-17, 스레드 4; 12-18 상한).** 한 번도 지어지지 않은 동반 표(`current-of-snapshot` 없음)의 첫 빌드는 부모 이력 전체를 읽는 전국 실행이다. 이력이 상한(§7 쓰는 이, `current_table_first_fill.max_history_rows`) 이하인 표는 승인 없이 다음 쓰는 이 실행에서 짓고, 아래는 그보다 큰 표의 이야기다(`lakehouse_infrastructure::may_first_fill`). 사장 결정(12-17: 전국 첫 채움은 비용 추정과 승인 뒤, 1월)에 따라 커밋 길은 그 표를 건너뛰고 `current-table-unbuilt` 한 줄만 남긴다(치명 아님; 그 표를 읽는 이는 §7 대로 보류). 첫 빌드는 Dagster 의 승인 태그 `perfectory-platform/approved-national` 을 단 전국 실행(한 시도 태그 없음)에서만 돈다: 그 이유가 `FOUNDATION_PLATFORM_CURRENT_TABLE_FIRST_BUILD` 로 발행기에 간다(`definitions.first_build_environment`). 시간 창·표 목록 손 설정 없음. 계산 현재 표(§5)는 작아서 관문 밖이다.

## 결과

- 읽는 이는 순위를 다시 매기지 않는다. 첫 빌드는 각 레인의 다음 정상 커밋 안에서 한 번이고, 다시 수집하지 않으며 Bronze 는 손대지 않는다.
- 남은 확인(그림자에서): DuckDB-iceberg 가 `DELETE`+`INSERT` 를 커밋 하나로 묶는지, R2 관리 합치기가 위치 삭제 파일을 합치는지(조건 2), 두 쓰는 이 시험(조건 1), 레인당 비용.
- 커밋 없는 실행도 따라간다: 판 레인(land)의 Editions 단계가 빠진 판이 없을 때 `follow_current_of` 를 부른다. 이 공용 부품의 코드 판이 바뀌면 Dagster 가 레인을 한 번 다시 돌리므로, 첫 빌드는 그 정상 실행 안에서 일어난다.
- 전국 첫 빌드는 레인마다 다음 전국 실행 안에서다: 12월은 한 시도 실행만이므로(사장 2026-12-17, 월 500 USD) 1월로 미룬다. 그 전까지 동반 표가 서 있지 않은 표를 읽는 Gold 레인·검사는 보류(`held`)다.
- 1월 순서(2026-12-18 확인): 부모 레인의 승인 실행이 커밋하면 동반 표는 그 커밋 안에서 서고, 부모 표 자산이 물질화된 뒤에야 읽는 Gold 가 입력 변경으로 시작하므로 자산 의존이 순서를 지킨다. 빈칸 둘: 커밋 없는 승인 실행은 판 레인(`follow_current_of`) 말고는 동반 표를 짓지 않고, 지어도 부모의 데이터 판이 그대로라 보류된 Gold 가 다시 시작하지 않는다. 메우는 길은 동반 표를 계약에서 생성한 자산(또는 부모 표 자산의 판에 동반 표 상태를 넣기)으로 두는 것 — 표 단위 자산(`asset_model=table`, 스레드 3)과 함께.
- 아직 없음: 바뀐 키 기록 `<표>__changes`(다음 단계, W121 의 계산 원천과 함께), 허브·Bronze 객체 레인의 커밋 없는 실행(전환 때 같은 호출).
