# ADR 0286: 모든 표 계약은 행이 어떻게 쌓이는지 적고, 쓰는 쪽과 읽는 쪽이 그 선언을 따른다

- Status: Accepted
- Date: 2026-10-20
- Area: `platforms/foundation-platform`
- Builds on: [ADR-0267](./0267-a-versioned-table-declares-its-current-row-and-every-reader-takes-it-from-the-contract.md)
  (버전을 쌓는 표의 현재 행 규칙), [ADR-0275](./0275-silver-release-lanes-append-the-changed-keys-instead-of-overwriting.md)
  (원천 판 레인은 바뀐 키만 쌓는다), [ADR-0240](./0240-the-complex-boundary-file-is-loaded-by-a-scheduled-job.md)
  (산단 경계는 판을 덧붙이고 독자는 가장 새 판을 읽는다)

## Context

2026-10-16 03:36Z `foundation-complex-boundary-release` 의 첫 감독 실행이 실패했다. 원인은
`silver.industrial_complexes` 의 쓰는 쪽이 적재마다 단지 1,442개를 한 벌씩 덧붙였는데, 계약에는 현재 행
규칙이 없었다(`current_row_predicate=None`)는 것이다. 표는 4,326행이 됐고, 독자는 어느 행이 현재인지 알 수 없었다.
ADR-0267(#646)이 그 표에 규칙을 적었다. #809 는 규칙을 적은 표의 독자가 모두 `current_rows` 를 거치는지 계약에서
뽑아 검사한다.

남은 구멍은 쓰는 쪽에 있다. 계약에 규칙을 적을지는 표를 만든 사람의 기억에 달려 있다. 규칙을 안 적은 채
덧붙이는 표는 어떤 가드에도 "버전을 쌓는 표"로 보이지 않는다. 10-16 이 바로 그 모양이었다. 2026-10-20 전수
조사에서 같은 모양이 다섯 표 더 나왔다. 모두 덧붙여 쓰고, 계약에는 규칙이 없고, 독자가 저마다 고른다.

| 표 | 쓰는 방식 | 독자가 고르는 방법(계약 밖) |
|---|---|---|
| `silver.unit_official_price` | 판(vintage)마다 한 묶음을 append | 패널: `unit_official_price.newest_batch`. dbt: 모든 묶음에서 가장 늦은 `base_date` 를 고른 뒤 `row_number` 로 하나 |
| `silver.building_register_apartment_price` | `silver_refresh` `iceberg_write_mode: append` | `unit_official_price.newest_shared_vintage` |
| `silver.building_register_exclusive_unit` | 같음 | 같음 |
| `silver.industrial_complex_boundaries` | 원천 파일 판마다 append(ADR-0240) | `current_official_boundaries` → `newest_source_snapshot` |
| `silver.administrative_boundaries` | 판마다 append | 독자마다 `source_snapshot_id` 를 고른다 |

dbt 의 `unit_official_price` 독자는 같은 판이 두 번 조인되면(2026-10-11 재적재) 같은 `base_date` 의 행을 두 묶음
모두에서 받는다. 지금은 뒤의 `row_number` 가 그것을 가린다.

### 실사례

| 사례 | 무엇을 선언하나 | 누가 강제하나 |
|---|---|---|
| Databricks Delta Live Tables `APPLY CHANGES INTO … KEYS (k) SEQUENCE BY c STORED AS SCD TYPE 1 \| 2` | 키, 순서 열, 이력 방식(덮어쓰기 / 이력) | 파이프라인 정의. 쓰기가 선언대로만 일어난다 |
| Apache Hudi `hoodie.datasource.write.recordkey.field` + `precombine.field`(ordering field), 표 유형 | 행의 키와 "더 새 행"을 고르는 열 | 쓰는 쪽. 키가 없는 upsert 표는 만들 수 없다 |
| Apache Iceberg `identifier-field-ids` | 스키마에 적힌 행의 정체성 | 엔진(Flink upsert·equality delete) |
| dbt snapshot `unique_key` + `strategy`, `dbt_valid_to IS NULL` | 키와 버전 방식, 현재 행 조건 | 스냅숏 설정. 현재 뷰를 하나만 만든다 |
| Kimball 사실 표 유형(transaction / periodic snapshot)과 SCD Type 1·2 | 표가 사건을 쌓는지, 시점 사본을 쌓는지, 차원을 고치는지 | 모델링 규약 |

공통점은 셋이다. 행이 어떻게 쌓이는지를 표 정의의 필수 항목으로 적는다. 쓰기가 그 선언을 따른다. 현재를 읽는
방법은 한 곳에서만 만든다. 이 ADR 은 DLT 의 `KEYS / SEQUENCE BY / SCD TYPE` 과 Kimball 의 periodic snapshot 을
합친 모양을 계약 필드로 옮긴다.

## Decision

1. **`LakehouseTableContract.row_versions` 는 필수다.** `Option` 이 아니고 기본값도 없다. 계약을 새로 쓰는
   사람은 넷 중 하나를 고르지 않으면 컴파일되지 않는다.

   | 값 | 뜻 | 사례의 이름 |
   |---|---|---|
   | `Replaced { key }` | 키마다 한 행. 적재가 자기가 덮는 행을 바꾼다(표 전체, 또는 `overwritePartitions`·`MERGE` 가 닿는 파티션·키) | SCD Type 1, DLT `SCD TYPE 1` |
   | `LatestPerKey { key, newest_first, removal_column, keep_ties }` | 키마다 버전을 쌓고 가장 새 행이 현재다. 지금의 `current_row_latest` 가 여기로 옮겨 온다 | SCD Type 2 현재 뷰, Hudi record key + ordering field, DLT `SCD TYPE 2` |
   | `Editions { edition_column, newest_first, per, read: Newest \| Pinned }` | 적재 하나가 완전한 판 하나를 덧붙인다. 독자는 판 하나를 읽는다. 가장 새 판이거나, 부른 쪽이 고정한 판이다 | Kimball periodic snapshot, 개체별 periodic snapshot; 판의 순서는 Hudi 의 precombine(ordering) field 를 판 단위로 쓴 것 |
   | `Events` | 행 하나가 사실 하나다. 모든 행이 현재다 | Kimball transaction fact, 원장·변경 이력 |

   `Editions` 의 세 칸은 역할이 다르다. `edition_column` 은 행을 판으로 묶는다. `newest_first`(필수)는 판의 순서를
   정한다: 판마다 이 열들의 최댓값을 차례로 비교하고, 그래도 같으면 그 판을 덧붙인 커밋 순서(스냅숏 순번)로 정한다.
   판 id 는 시간 순이 아니다(`vworldkr__sandan_boundary-30137-1`, 묶음 해시). 그래서 순서를 판 id 에 맡기지 않는다.
   `per` 는 열을 적으면 그 값(묶음)마다 따로 가장 새 판을 고른다.

   `Editions.per` 는 원천이 묶음마다 따로 판을 다시 낼 때 쓴다. 예를 들어 `silver.parcel_number_change_history` 는 시도마다
   전체 이력 파일을 다시 낸다(2026-10-20 실측: 34 판, 판마다 파일 하나와 제공 날짜 하나). 묶음을 가리키는 열은 계약의 필수
   열이어야 한다. 파일 이름이나 판 id 를 잘라 읽지 않는다. 판을 모두 남기므로(덧붙이기만 한다) `overwritePartitions` 와
   달리 잃는 것이 없다. 독자의 `.distinct()` 처럼 판 겹침을 가리던 방법은 사라진다.

   `Events` 표의 "현재"가 도메인 규칙으로 접은 결과일 때, 계약은 `canonical_reader` 로 그 함수 하나를 이름 짓는다.
   예를 들어 `silver.parcel_lineage` 는 파생 후보와 담당자 결정을 쌓는다. 한 필지가 현재 행을 여럿 가질 수 있고, 결정은
   파생 집합의 지문이 맞을 때만 그 집합을 대체한다(`lineage_review_queue.steward_resolved`). 이것은 정렬이 아니라 묶음을
   접는 규칙이라 `LatestPerKey` 로 적을 수 없다. 독자는 모두 그 함수를 거친다. `current_rows` 와 같은 "읽는 곳은 하나"
   규칙이고, 그 하나가 도메인 함수일 뿐이다. `canonical_reader` 는 행이 쌓이는 방식과 별개인 독자 선언이다.

   `Replaced` 의 `key` 는 `None` 일 수 있다. `Replaced` 에서만, 그리고 계약에 이유를 적을 때만이다(예: VWorld 토지
   레인 여섯은 원천이 키를 되풀이하고 행 번호가 없다, ADR-0090). 그런 표는 결정 4 의 키 유일성 시험을 건너뛴다.
   이것은 갚아야 할 부채다. 키가 없는 표는 덧붙이는 레인으로 바뀔 수 없다(ADR-0275 의 비교에는 행 키가 필요하다).
   그 레인이 덧붙이기로 바뀌는 PR 이 먼저 행 키를 실측해 정한다.

   쓰는 코드가 없는 계약(2026-10-20 의 `silver.complex_parcel_memberships`, `gold.complex_spatial_locator`)은 뜻을
   짐작해 분류하지 않는다. `Unwritten { reason }` 으로 적는다. 이것은 쓰는 쪽이 없다는 선언이지 쌓이는 모양이 아니다.
   분류는 네 모양 그대로다. `Unwritten` 표에는 덧붙이기도 덮어쓰기도 거부되고, 그 표를 쓰는 잡 모듈이나 생산자 연결선이
   있으면 시험이 거부한다. 그래서 처음 쓰는 PR 은 네 모양 중 하나로 바꿔야 하고, 그때 이 불변식이 걸린다. `reason` 은
   계획된 일을 가리킨다(예: ADR-0019·0020 의 소속). 계약 표를 모두 읽는 잡(`data_quality`, `shape_ledger_check`,
   `lakehouse_maintenance`)은 `Unwritten` 표가 없는 것을 허용한다. 독자 가드는 `Unwritten` 을 `Replaced`·`Events` 처럼
   다룬다.

   `current_row_predicate` 는 그대로 둔다. 어느 값과도 함께 쓸 수 있다(예: 필지 경계는 `Editions` +
   `valid_to_utc IS NULL`). 계약 산출물(JSON)은 `row_versions` 를 싣는다. 이행 기간에는 `current_row_latest` 를
   `LatestPerKey` 에서 파생해 함께 싣는다. Python 과 dbt 는 이행 단계에서 `row_versions` 를 읽도록 바꾼다.

2. **쓰는 쪽이 선언을 따른다.**
   - Silver·reference 표에 덧붙이는 길은 `lakehouse_ingest` 의 함수(`append_batch_once`, `append_source_object`)로
     모은다. 둘 다 계약이 `Replaced` 인 표에 쓰기 전에 거부한다. 10-16 의 표는 여기서 멈췄을 것이다.
     2026-10-20 에는 이 함수들을 거치지 않는 덧붙임이 있다: 날 SQL `INSERT INTO`
     (`administrative_boundaries_handoff_to_silver.py`, `served_gold_common.append_to_ledger`), 직접
     `writeTo().append()`(`silver_release_compare.py`, 이행 도구 둘). 이들은 같은 함수로 옮기거나, 쓰기 전에 같은 확인을
     부른다. 잡 코드의 Iceberg 쓰기(`INSERT INTO`·`INSERT OVERWRITE`·`writeTo`·`MERGE INTO`)가 그 둘 밖에서 나오면
     가드가 거부한다(#809 처럼 AST 로 찾는다).
   - 레인 계약의 `silver_refresh.spark.iceberg_write_mode` 는 `Replaced` 일 때만 `overwrite` 다. 다른 값이면
     `append` 다. 시험이 레인 계약과 표 계약을 맞대어 본다. `overwrite` 는 `overwritePartitions()` 이다. 표 전체를
     바꾸는 것은 분할 없는 표이거나 묶음이 모든 파티션에 닿을 때뿐이다. 그래서 `Replaced` 의 뜻을 위 표처럼 적는다.
   - `Editions` 표에 덧붙이는 묶음에는 `edition_column` 값이 하나뿐이다. `append_batch_once` 가 확인한다.

3. **읽는 쪽은 한 곳에서 읽는다.**
   - `platform_contracts.current_rows(frame, contract)` 는 네 값을 모두 다룬다.
     - `Replaced`·`Events`: 그대로 둔다.
     - `LatestPerKey`: 지금 규칙(ADR-0267·0275) 그대로다.
     - `Editions/Newest`: 가장 새 판의 행만 남긴다. 순서는 `newest_first` 의 판별 최댓값이고, 같으면 커밋 순서다.
   - `Editions/Pinned` 은 `current_rows` 가 거부한다. 독자는 `pinned_edition(frame, contract, edition)` 으로 판을 받는다.
   - 모든 판을 이력으로 읽는 독자는 `all_editions(frame, contract)` 로 읽는다(예: `place_id_release_to_gold` 가
     `silver.administrative_boundaries` 의 판 전부를 차례로 읽는다). 이것도 선언된 접근점이다. 날 읽기가 아니다.
   - 판이 하나뿐이어야 한다는 독자의 단언(`assert_single_snapshot`)은 `current_rows` 의 `Editions/Newest` 로
     옮긴다(예: `silver.building_register_floors`).
   - `canonical_reader` 를 적은 표의 독자는 그 함수를 거친다.
   - #809 의 가드는 "`current_row_latest` 가 있는 표"에서 "`Replaced`·`Events` 가 아닌 표와 `canonical_reader` 를 적은 표"로
     넓어진다.
     `newest_batch`·`newest_source_snapshot`·`newest_shared_vintage` 같은 사적 규칙은 이 두 함수로 대체되어
     사라진다.
   - dbt 는 렌더된 `foundation_current_rows` 매크로 하나로 읽는다(#809). 매크로는 네 값을 같은 뜻으로 렌더한다.

4. **현재 키가 유일한지 데이터로 확인한다.** dbt `unique` 시험의 모양을 따른다.
   - `Replaced` 와 `LatestPerKey(keep_ties = false)` 표는 현재 행에서 키가 유일해야 한다.
   - Spark 는 `current_rows` 가 이미 동률을 거부한다.
   - dbt 는 `foundation` 원천마다 `foundation_current_rows` 위의 키 유일성 시험을 렌더한다. 매크로의
     `rank() = 1` 이 동률을 조용히 남기는 구멍을 닫는다.

5. **가드는 실패할 수 있음을 보인다.** 각 단계의 시험은 위반을 심어 거부되는 것을 확인한다.
   - `Replaced` 표에 `append_batch_once`·`append_source_object`.
   - 잡 코드의 쓰기 경로 셋 각각: 정해진 함수 밖의 `append_source_object` 흉내, 날 `INSERT INTO`, 직접
     `writeTo().append()`.
   - `row_versions` 를 빠뜨린 계약(컴파일 실패를 `trybuild` 없이 보일 수 없으므로, 계약 목록 전체를 도는 시험이
     산출물에 `row_versions` 가 없는 표를 거부한다).
   - 사적 판 선택.
   - 동률이 있는 dbt 원천.

## 단계

작은 PR 로 나눈다. 앞 단계에 기대는 PR 은 draft 로 둔다.

1. 이 ADR. #809(독자 가드) 병합 뒤에 병합한다.
1b. `silver.parcel_number_change_history` 에 필수 열 `source_region_code`(원천 파일 이름의 시도 코드)를 더한다. 쓰는 쪽이
   채우고, 있는 행은 `source_file_name` 에서 백필한다. 백필은 34 판 모두(폐지된 시도 코드의 파일 포함)에서 파싱되는지
   시험한다. 계약 열이 바뀌므로 운영 표 모양 원장(ADR-0259)에 줄을 더하고 CI 가 원장에 대어 본다. 2 단계보다 먼저
   병합해서, 2 단계가 이 표를 처음부터 `Editions { per: [source_region_code] }` 로 적게 한다. 없는 열을 가리키거나 틀린
   묶음을 잠시라도 싣는 단계는 없다.
1c. `silver.unit_official_price` 에 필수 열 `vintage` 를 더한다. 쓰는 쪽이 채우고, 있는 행은 잡이 이미 쓰는
   `batch_vintage(source_snapshot_id)` 로 백필한다. 판의 순서를 정할 열이 이 표에는 없었다(`newest_batch` 는 판 id 를
   잘라 읽었다). 1b 처럼 2 단계보다 먼저 병합해서 2 단계가 처음부터 `newest_first: [vintage]` 로 적게 한다. 순서를 커밋
   순서에만 맡기는 임시 규칙은 두지 않는다: 옛 vintage 를 다시 조인하면 틀린 판을 고른다.
2. Rust: `row_versions` 필드를 더하고 계약 48개를 분류한다. 각 분류의 근거는 그 표를 쓰는 코드다(쓰기 방식,
   묶음의 판 열). 산출물을 다시 렌더한다. 표 모양은 바뀌지 않으므로 운영 표 모양 원장(ADR-0259)은 그대로다.
   네 값 중 어디에도 깔끔히 맞지 않는 표가 나오면 그 PR 은 멈추고 검토자에게 올린다. 억지로 맞추지 않는다:
   `Editions`·`Events` 표에 `LatestPerKey` 를 적으면 틀린 행을 고른다(Rejected 둘째 항목).
3. 덧붙이는 함수의 거부, 날 SQL·직접 `writeTo` 덧붙임의 이전, 쓰기 경로 가드, 레인 계약 시험(결정 2).
4. `current_rows` 의 `Editions` 처리와 `pinned_edition`. 다섯 표의 독자를 옮긴다(결정 3). 독자마다 옛 사적 규칙과
   같은 행을 고르는지 합성 데이터로 시험한다. 이 동등성 시험은 옮기는 독자 일곱 곳 모두에 필수다. 분류가 틀렸거나
   `Editions/Newest` 의 순서(`newest_first`)가 옛 사적 순서와 다를 때 잡는 안전망이다.
5. dbt 매크로와 키 유일성 시험(결정 4).
6. `Editions.per` 와 `canonical_reader` 의 읽는 쪽: `current_rows` 가 `per` 를 다루고, `canonical_reader` 가드를 더하고,
   `silver.parcel_number_change_history` 독자의 `.distinct()` 를 걷어 내고, 독자를 동등성 시험과 함께 옮긴다. 계보의
   정본 독자는 접기 전에 (판 쌍, 후속 필지)마다 `derived_at_utc` 가 가장 새 파생 실행만 남긴다(2026-10-20 에는 시도마다 실행 하나라
   겹침 0). 2 단계는 이 두 표도 분류한다. 둘 다 `Editions`·`Events` 라 쓰기 거부가 그 파이프라인을 깨지 않는다.

## Consequences

- 표를 새로 만드는 사람은 행이 어떻게 쌓이는지 정해야 한다. 정하지 않으면 컴파일되지 않는다. 10-16 의 결함은
  계약 단계에서 막힌다.
- 독자가 판이나 버전을 고르는 사적 규칙이 사라진다. 다섯 표의 독자 일곱 곳이 옮겨 간다.
- `Editions/Newest` 의 "가장 새 판"은 `newest_first` 순서다. 표마다 지금의 사적 순서를 그대로 옮긴다
  (`newest_source_snapshot` 은 `valid_from_utc`, 행정경계 서빙본은 `ingested_at_utc`, 허브 두 표는 `vintage`).
  단계 4 에서 표마다 같은 판을 고르는지 증명한 뒤에 옮긴다.
- `current_row_latest` 는 산출물에서 이행 기간 동안 파생값으로 남는다. 독자가 모두 `row_versions` 를 읽으면 지운다.
- 부채(추적): 폐지된 시도 코드의 마지막 판은 `per` 묶음의 "가장 새 판"으로 계속 남는다(2026-07 개편의 42·45·29·46).
  지금 동작과 같아서 퇴행은 아니다. 시도 코드가 폐지되면 `reference.legal_dong_code_change` 로 그 묶음의 판을 은퇴시키는
  일을 따로 한다.
- 부채(필수): 키 없는 `Replaced` 레인(VWorld 토지 여섯)은 덧붙이는 레인이 되기 전에 행 키를 실측해 정해야 한다.

## Rejected

- **가드가 쓰기 코드를 정적으로 읽어 "덧붙이는 표"를 추론하기**: 쓰기 경로가 여러 모양이다(`append_batch_once`,
  `append_source_object`, 레인 계약, 날 `INSERT INTO`, `writeTo().append()`). 추론은 새 모양을 놓친다. 선언이 정본이고,
  쓰기는 정해진 함수에서 선언을 확인하며, 가드는 그 함수 밖의 쓰기를 거부할 뿐 표의 성질을 추론하지 않는다.
- **`current_row_latest` 를 필수로 만들기만 하기**: 판을 통째로 덧붙이는 표(`Editions`)와 사건 표(`Events`)를
  표현하지 못한다. 그런 표에 키별 최신을 억지로 적으면 틀린 행을 고른다.
- **표마다 Trino·Iceberg 뷰로 현재를 내보내기**: 정의가 계약 밖 SQL 로 한 벌 더 생긴다. Spark 의 핀(스냅숏 id)
  읽기와도 맞지 않는다.

---

2026-11-20 각주: 결정 3 이 `Editions.per` 의 예로 든 `silver.parcel_number_change_history` 는 더 이상 `Editions` 가 아니다. [ADR-0318](./0318-the-remaining-silver-lanes-append-their-changed-keys-compared-bucket-by-bucket.md) §8 부터 적재가 표에 없는 행만 붙이므로 판 하나가 전체 이력이 아니다. 계약은 `Events` 로 선언하고 모든 행을 읽는다(ADR-0318 의 2026-11-20 각주). 필수 열 `source_region_code` 는 그대로 남는다.

2026-11-28 각주: 표 이름은 행이 쌓이는 방식을 말하지 않는다(`_versions` 없음). 그것은 `row_versions` 만 말한다([ADR-0626](./0626-every-kind-of-data-name-has-one-home-every-other-spelling-is-generated-and-a-name-outside-the-rules-is-refused.md) 규칙 7).

## 2026-12-10 덧붙임: 층별개요는 판 통째에서 키마다 최신으로 (W121g)

위 §의 예(`silver.building_register_floors`, 판 통째)는 지나갔다: 층별개요는 최종 이름 `silver.building_register_floor` 로
Lakekeeper 에 옮기며 호와 같은 `latest_per_key`(키 `mgm_bldrgst_pk`, 동률 유지, 지움 열 `row_state`)가 되었다. 판마다 바뀐 대장만
붙는다(root ADR-0635 2026-12-10 덧붙임).
