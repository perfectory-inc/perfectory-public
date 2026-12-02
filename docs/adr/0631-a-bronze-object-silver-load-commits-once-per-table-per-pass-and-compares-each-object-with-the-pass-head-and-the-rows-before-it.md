# ADR 0631: Bronze 객체를 읽는 Silver 적재는 판마다 표 하나에 커밋 하나다 — 판의 객체는 판이 연 머리와 앞 객체가 더한 행에 차례로 비교된다

- Status: Accepted
- Date: 2026-12-02
- Amends: [ADR-0560](./0560-the-publisher-commits-duckdb-staged-parquet-with-iceberg-rust-fast-append-and-only-tables-whose-commit-is-an-append-move-off-spark.md)
  §2(파일 이름은 묶음에서 나온다)·§4(한 run 이 준비한 묶음을 한 커밋으로) — Bronze 객체 적재의 "묶음"은 객체 하나가 아니라 판이다.
  [ADR-0559](./0559-duckdb-in-the-publisher-runs-every-transform-and-query-spark-keeps-only-table-maintenance-and-a-transform-moves-only-on-an-engine-equality-verdict.md)
  §4 둘째 단계(발행기 커밋)의 적재 쪽 모양.
- Related: [ADR-0564](./0564-a-gold-of-row-versions-is-born-as-its-own-versions-table-beside-the-replaced-one-and-its-current-row-rule-is-rendered-once-in-the-contract-artifact.md)
  §3-6(머리가 아직 S 일 때만 붙인다), §4(현재 행 규칙은 계약에서 한 번),
  [ADR-0623](./0623-an-aws-job-starts-by-condition-reaches-the-lakehouse-through-short-credentials-vended-per-lane-and-has-no-time-number-of-its-own.md)
  (run 은 할 일을 다 하고 끝난다: 판을 거듭한다),
  [ADR-0624](./0624-the-lakehouse-catalog-is-self-hosted-open-source-lakekeeper-and-it-holds-only-table-pointers-commits-credentials-grants-and-protection.md)
  A1(구성 요소 전환의 다시 짓기), ADR-0632(표 유지보수)
- 결정한 사람: 코디네이터 2026-12-02(W121 1번, ADR 번호 예약). 구현 결정이다.

## Context

ILIS 산업단지 고시의 Lakekeeper 전환(#1807)은 표를 Bronze 에서 다시 짓는다. 2026-12-01 Dagster run 882eceed 가 판(계획 하나, 계약의
`max_objects` 60 객체)을 거듭했고, 판마다 걸린 시간이 늘었다.

| 판 | 걸린 시간 | 앞 판보다 |
|---|---|---|
| 1 | 8.5 분 | — |
| 2 | 19 분 | +10.5 |
| 3 | 29 분 | +10 |
| 4 | 40 분 | +11 |

판마다 10.5 분씩 늘면 887 객체(15 판)는 약 20 시간이다(계산). 원인은 코드에서 읽힌다.

- **객체마다 커밋 둘.** 적재는 객체마다 첨부 표와 읽은 기록 표에 커밋을 하나씩 했다(`silver_load_lane::append`, 묶음 = 객체 하나).
  객체마다 작은 파일이 표마다 하나씩 생긴다. 240 객체 뒤 두 표는 각각 240 개 안팎의 작은 파일과 매니페스트를 가졌다.
- **비교가 앞의 작은 파일을 전부 읽는다.** 객체마다 첨부를 비교하기 전에 DuckDB 의 Iceberg 읽기로 표를 머리에서 읽었다
  (`industrial_complex_notice_stage.rs` 의 `table_at(head)`). 열쇠 필터가 하위 질의(`IN (SELECT …)`)라서 파일을 건너뛰지 못하고,
  앞 객체들이 남긴 파일을 모두 연다. 객체 n 의 비교가 n 에 비례하니 판 하나가 앞의 판보다 일정하게 더 걸린다.
- **커밋마다 매니페스트를 다 읽는다.** 커밋 어댑터는 같은 파일을 두 번 붙이지 않으려고 `main` 의 매니페스트를 전부 읽는다
  (`lakehouse_data_commit::referenced_by_main`). 커밋 수만큼 매니페스트가 늘어나니 이것도 객체 수의 제곱으로 자란다.

커밋 API 는 이미 여러 파일과 여러 객체를 한 커밋에 받는다(`DataAppend { files, batch }`). 산업단지 적재
(`industrial_complex_silver_load.rs`)는 입력 다섯을 한 커밋에 적고 있었다. 막은 것은 적재 쪽의 모양이다.

판 안에서 객체를 차례로 비교하는 뜻은 지켜야 한다. 판 하나를 한 번에 비교하면 판의 둘째 객체가 첫 객체의 행을 보지 못한다.
경매처럼 제거 표지(`removal_column`)를 쓰는 표에서 "객체 1 이 지움, 객체 2 가 다시 더함"이 객체 2 의 행을 "머리와 같다"로 잘못
버린다.

## Decision

1. **판마다 표 하나에 커밋 하나.** 판은 계획 하나가 가져온 객체들이다(`silver_load_lane::run_passes`, 계약의 `max_objects`). 적재는 판의
   단위(객체 하나, 또는 여러 객체로 만든 내보내기 하나)를 차례로 준비하고, 판이 끝나면 표마다 한 번 커밋한다. 그 커밋의
   `foundation.ingest-batch-objects` 가 판의 객체를 전부 적는다. 행이 없는 객체도 적힌다(다음 계획이 다시 빚지지 않게). 표의 커밋
   순서는 지금과 같다: 색인 표가 먼저, 다음 계획을 정하는 읽은 기록 표가 나중.
2. **차례 비교는 판의 관계에서.** 판이 열릴 때 비교하는 표의 머리 행을 한 번 읽어 스테이지에 둔다. 단위는 (머리 행 ∪ 판에서 앞 단위가
   더한 행)에 계약의 현재 행 규칙(ADR-0564 §4)으로 비교된다. 객체마다 커밋하던 때 객체 n 이 보던 머리와 같은 행이므로 답이 같다 —
   제거 뒤 다시 더하기, 같은 키의 거듭 읽기도 그대로다. 비교하지 않는 표(읽은 기록)는 머리를 읽지 않는다.
3. **파일과 이름.** 판의 행은 표의 정렬 순서로 파일이 되고 약 256 MiB 마다 나뉜다(커밋이 파일을 통째로 메모리에 읽는다, ADR-0599 §4).
   이름은 판의 객체(정렬, 중복 없음)의 SHA-256 에서 결정적으로 나온다: 같은 판을 다시 준비하면 같은 이름이고, 죽은 run 이 남기는
   파일은 판 하나치다(ADR-0560 §2 의 "묶음"이 판이다). identity 파티션 표는 파티션 값마다 파일 묶음 하나다(커밋이 파일 하나에 값
   하나를 요구한다, ADR-0560 §2; 산업단지의 `source_snapshot_id`). 변환 파티션(`bucket`·`truncate`)의 표는 판이 받지 않는다(거부) —
   그런 적재를 옮기는 PR 이 변환 계산을 이 부품에 더한다.
4. **커밋은 판이 연 머리 위에서만**(`append_at_head`, ADR-0564 §3-6). 판 사이에 다른 커밋이 들어오면 그 run 은 실패하고 다시 선다
   (Dagster run 재시도, #1822). 한 단위의 객체를 표가 모두 이미 적었으면(앞 run 에서 첨부 표만 커밋되고 읽은 기록 표에서 실패한 경우)
   그 단위는 그 표의 판에 들어가지 않는다 — 그 행은 머리에 있다. 일부만 적었으면 행은 들어가고 적지 않은 객체만 적힌다("묶음은 통째로
   붙거나 안 붙는다"는 커밋 규칙을 지키는 길).
5. **적재 기록은 같은 커밋의 표 속성에도.** 판의 커밋은 요약의 `foundation.ingest-batch-objects` 와 함께, 같은 커밋에서 표 속성
   `foundation.ingest-batch-objects.<묶음 토큰>` 에 같은 값을 적는다(`LakehouseDataCommitter::append_at_head_keeping_record`). 상류의
   `expire_snapshots`(ADR-0632)가 스냅샷과 요약을 지운 뒤에도 `load_ingested_batch_objects` 가 읽는 사본이다 — ADR-0624 P3 "적재 기록을
   같은 커밋에"이고, ADR-0332 의 "만료 전에 정비가 옮겨 적기"를 이 표들에서 대신한다. Bronze 객체 계획(`silver_load_objects`)은 이미
   지평선(`retain_days` − 2 일) 밖의 객체를 비교하지 않으므로 만료에 속지 않는다. 사본이 지키는 것은 지평선이 없는 독자다: 몇 달 그대로인
   입력을 기록으로 거르는 적재(산업단지의 프로필 통합본), 기록을 묶음의 순서로 읽는 빌드. 이름이 스냅샷 id 가 아니라 묶음 토큰인
   것은 iceberg-rust 0.11 이 스냅샷 id 를 커밋 안에서 뽑기 때문이다(`generate_unique_snapshot_id`). 순서를 주는 `load_ingest_commit_log`
   는 토큰 이름의 사본을 건너뛴다: 살아 있는 것은 요약에서 읽고, 만료된 것은 순서에 자리가 없다. 같은 커밋은 `main` 의 앞 커밋 가운데
   사본이 없는 것의 기록도 그 스냅샷 id 이름(ADR-0332 의 꼴)으로 옮겨 적는다 — 사본 전에 객체마다 커밋된 산업용지 분양공고·ILIS 표의
   기록은 다음 판의 커밋이 만료 전에 옮긴다.
6. **색인 표의 미디어 키.** Lakekeeper 카탈로그의 색인 표는 판의 커밋 전에 판의 행이 가리키는 미디어 키를 한 객체로 적는다
   (`control/media_index/<ns>/<table>/`, 이름은 판의 객체에서, 생성 전용). 호스트의 미디어 대조는 지금처럼 읽는다.
7. **한 부품, 두 층.** DuckDB 쪽은 `foundation_publisher_silver::silver_load_pass::PassRows`(머리 행·판의 행·비교 관계·파일), 카탈로그
   쪽은 발행기의 `silver_load_lane::TablePass`(머리·이미 적은 객체·한 커밋·델타)다. 레인은 단위의 SQL 과, 비교에 쓸 관계 이름을 받는
   단계 함수만 준다. 단계 함수는 더 이상 파일을 쓰지 않는다. 지금 옮기는 적재는 셋이다: ILIS 고시
   (`industrial_complex_notice_silver_load.rs`), 산업용지 분양공고(`industrial_land_sale_notice_silver_load.rs`), 산업단지
   (`industrial_complex_silver_load.rs`, 판 하나·단위 하나). 산업단지의 "적지 않은 입력만 적는다"는 `TablePass` 의 규칙이 되었다.
8. **지킴이(ADR-0001).** `tools/semgrep/rules/one-commit-per-table-per-pass.yml`: 적재 파일(`*_load.rs`)은 데이터 커밋을 스스로 부르지
   않는다(`append_at_head`·`append_at_head_recording`·`append_at_head_keeping_record`·`DataAppend` 를 만들기·한 객체 도우미 `append`). 막는 사고는 위의 run 882eceed 다.
   아직 옮기지 않은 적재는 규칙의 제외 목록에 그것을 옮길 전환과 함께 적혀 있다. 목록은 줄기만 한다(옮긴 PR 이 지우고, 더하는 것은
   검토에서 거부한다).

   | 적재 | 옮기는 전환 |
   |---|---|
   | 경매·data.go.kr 파일 데이터·등록공장 | 뿌리 전환 PR-B |
   | 법정동 코드 스냅샷·짝짓기·지번 변경 이력·필지 등록 | 뿌리 전환 PR-B(짝짓기 레인) |
   | 실거래(`rt_molit_silver_load`) | 실거래 전환(PR-B 뒤, W101c) |
   | 공매(`onbid_silver_load`)·인텔리전스 문서 | 각자의 Lakekeeper 전환(일정 없음) |

   PR-B 와 실거래 전환 뒤에는 마지막 줄 둘만 남는다. 그 둘이 옮겨지면 `onbid_silver_load::append` 를 지운다.
9. **한 판이 쥐는 것.** 스테이지는 비교하는 표의 머리 행 전부와 판의 행을 쥔다. 스테이지는 파일 데이터베이스라 넘치면 디스크로
   간다(ADR-0559 §7). 판의 크기는 지금처럼 계약의 `max_objects` 가 정한다.

## Consequences

- 판 하나의 일은 머리 읽기 한 번 + 객체 준비 n 번 + 커밋 둘이다. 판이 거듭되어도 표의 파일은 판마다 하나씩만 는다. 판의 시간이 앞
  판보다 늘지 않을 것이라는 것은 **추정**이다. 재는 것은 ILIS 의 다시 짓기다(W121 3번: 지금 표를 버리고 처음부터, 판마다 걸린 시간을
  보고한다).
- 판의 커밋이 실패하면 그 판의 객체 전부가 다음 run 의 계획에 다시 들어간다. 객체마다 커밋하던 때보다 다시 하는 양이 판 하나치로 크다.
  `max_objects` 가 그 상한이다.
- 커밋 요약 하나가 판의 객체 전부(지금 60 개 안팎의 키)를 쉼표로 잇는다. Spark 적재의 요약과 같은 형식이다(`lakehouse_ingest.py`).
- 이미 객체마다 커밋된 표(ILIS 의 첫 240 객체)는 그대로 읽힌다. 작은 파일은 표 유지보수의 합치기(ADR-0632)가 접는다.
- 두 적재에 따로 있던 준비 파일 크기(256 MiB)가 `duckdb_parquet_stage::STAGED_FILE_BYTES` 하나가 되었고, 판도 그것을 쓴다.

## 하지 않은 것

- 변환 파티션 표의 판(3 번). 지금 옮기는 표와 PR-B 의 경매·파일 데이터 표는 파티션이 없거나 identity 다.
- 객체 사이에 행이 없는 객체를 건너뛰는 최적화. 객체는 모두 판에 적혀야 다음 계획이 다시 빚지지 않는다.
- 사본 전의 커밋만 있고 그 뒤 30 일 동안 판의 커밋이 하나도 없는 표는 옮겨 적힐 기회가 없다. 지금 그런 표는 분양공고·ILIS 넷이고, 그 계획은 지평선 덕에 다시 빚지지 않는다(분양공고는 날마다 적재하고, ILIS 는 다시 짓는다).

## 기각한 대안

- **판의 객체를 한꺼번에 비교한다(창 함수로 앞 값과 비교).** SQL 하나로 되지만 레인마다 단계 SQL 을 다시 써야 하고, 제거 표지 규칙을
  창 함수로 다시 적어야 한다(현재 행 규칙의 둘째 사본). 판의 관계는 레인 SQL 을 그대로 두고 비교 대상만 바꾼다.
- **객체마다 커밋하고 합치기로 접는다.** 비교가 앞 파일을 다 읽는 것과 커밋마다 매니페스트를 다 읽는 것은 합치기 전 한 run 안에서
  이미 제곱으로 자란다(run 882eceed).
- **커밋마다 머리를 다시 읽는다.** 판 안에서는 판의 행이 머리보다 앞서므로 머리를 다시 읽을 까닭이 없고, 읽을 때마다 R2 에 간다.

---

덧붙임 2026-12-02(W121 뿌리 전환 P1): data.go.kr 파일 데이터와 등록공장의 적재가 판으로 옮겼다. 두 표는 크고(기간·판을 모두 쥔다)
한 판(edition)의 비교는 그 일부만 읽으므로, 판의 머리를 스테이지에 복사하지 않고 그 고정된 스냅샷의 뷰로 읽는다
(`PassRows::open_read`, `TablePass::open_read`). 머리는 판 동안 바뀌지 않으므로 §2 의 문제(자라는 표를 객체마다 다시 읽음)는 돌아오지
않는다. 법정동 변경 따라가기의 기록(`follow:…`)도 그 판의 단위다. 한 판에서 이미 핀에 맞춘 표는 다시 따라가지 않는다.

