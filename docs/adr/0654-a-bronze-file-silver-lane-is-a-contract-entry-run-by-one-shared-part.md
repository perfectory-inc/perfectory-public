# ADR 0654: Bronze 파일 Silver 레인은 공용 부품 하나가 돌리고, 레인은 계약 항목이다 — 줄마다 타입 열 SQL, 판 규칙은 표 계약, 레인 고유 Rust 없음

- Status: Accepted — 코디네이터 2026-12-16(W149, msg_5b69d41e1fbd): "Yes: A, then B; C stays out. ZIP unpacking stays one shared Rust part, not per lane." 사장 2026-12-16: "지금 해, 우리가 직접 짜야 해? 오픈소스 없어?", "규칙보다 구조"
- Date: 2026-12-16
- Builds on: [ADR-0401](./0401-other-public-bulk-files-are-collected-by-the-data-go-kr-file-collector-and-land-as-changed-rows.md)(data.go.kr 파일 하나가 Silver 표 하나), [ADR-0551](./0551-a-hub-bulk-file-becomes-a-silver-lane-by-one-contract-entry.md)(HUB 대용량 파일은 계약 항목 하나), [ADR-0559](./0559-duckdb-in-the-publisher-runs-every-transform-and-query-spark-keeps-only-table-maintenance-and-a-transform-moves-only-on-an-engine-equality-verdict.md)(DuckDB 가 발행기 안에서 계산), [ADR-0631](./0631-a-bronze-object-silver-load-commits-once-per-table-per-pass-and-compares-each-object-with-the-pass-head-and-the-rows-before-it.md)(패스마다 표 하나에 커밋 하나), [ADR-0646](./0646-every-parcel-source-reaches-a-place-in-three-steps-a-pnu-as-of-its-own-date-one-bridge-to-place-id-and-joins-on-place-id-only.md)(PNU 는 해석기 하나), [ADR-0653](./0653-a-lane-s-code-version-is-its-entry-rust-and-the-code-versions-its-shared-modules-declare.md)(레인의 판은 진입 Rust)
- Supersedes in part: [ADR-0280](./0280-public-sale-court-auction-and-factory-registration-are-foundation-parcel-sources.md) §4 의 등록공장 전용 적재(`registered_factory_stage`, `load-registered-factory-silver`, `run-registered-factory-silver`)

## Context

로드맵 §12(W145)는 되풀이된 실패가 관심사를 레인마다 들고 있어서 생긴다고 적었다. Bronze 객체 하나를 Silver 로 옮기는 일은 단계가 늘 같다: 원천을 읽고(ZIP 멤버·인코딩·머리줄), 열과 타입을 맞추고, 키를 정하고, 판을 쌓고(append-only), 주소·코드로 PNU 를 찾고(ADR-0646), 받아들임 관문을 보고, 표마다 한 번 커밋한다. 그런데 2026-12-16 main 의 실물을 대 보니 이렇다.

| 갈래 | 레인 | 반복 단계가 어디 있나 |
| --- | --- | --- |
| `run-silver-refresh` | 34 | 이미 공용 엔진 위에 있다: HUB 레이아웃 엔진(`hub_register_silver_export`, 계열 레인은 계약 항목 하나, ADR-0551), VWorld 토지 엔진(`land_use_silver_export`), 공용 비교·적재(`duckdb_release.rs`). 레인 고유 Rust 는 손 HUB 레인 16 개의 32 줄 래퍼와 조인이 정말 다른 5 개뿐이다 |
| `run-gold-versions`·by-PNU | 32 | 공용 트레잇(`kind_versions_stage`·`whole_table_stage`) |
| Bronze→Silver 단일 레인(`run-*-silver`) | 13 | **레인마다**: 단계 파일(`*_stage.rs`)과 서비스 적재 파일(`*_silver_load.rs`)이 위 단계를 저마다 다시 쓴다 |

그 13 개 가운데 하나는 이미 선언형이다. `data-go-kr-file-data.contract.json` 은 파일 17 개를 항목 17 개로 적고(리더 csv·zip 멤버·표준데이터 쪽, 인코딩, 머리줄, 키, `place_link`, `silver_load`), `data_go_kr_file_data_stage` 가 그 항목을 돌린다. 그런데 등록공장은 **그 계약의 항목이면서** 자기 단계(436 줄)·적재(320 줄)·시험(217 줄)을 따로 들고 있었다. 다른 점은 둘뿐이다: 표가 원천 열을 타입 열로 갖고(`serial_no`·`company_name`…), 키가 없어 판(기준일) 전체를 쌓는다.

### 오픈소스 먼저 (2026-12-16 상류 릴리스·소스 확인)

| 도구 | 대신할 것 | 우리 스택(DuckDB 2.0·Lakekeeper·Dagster OSS·Rust)에서 | 판정 |
| --- | --- | --- | --- |
| DuckDB 내장 리더 `read_csv`·`read_json`·spatial `ST_Read`·excel `read_xlsx` | 레인별 파싱 Rust | `read_csv`/`read_json` 은 번들(`duckdb/json`), spatial 은 고정됨(`duckdb-extensions.contract.json`). `read_xlsx` 는 excel 확장이라 고정 안 됨. 코어는 ZIP 안을 못 읽고 CP949 는 `encodings` 확장이 있어야 한다 | **채택**: 레인 = 리더 옵션 + 열마다 SQL. ZIP 풀기·디코드는 공용 Rust 한 곳 |
| dbt-duckdb 1.12.0 (2026-12-14) | 레인 SQL 실행·계보 | `duckdb>=1.1.0`, `md` extra `duckdb==2.0.1` 이라 2.0 에서 돈다. 그러나 Python 런타임이 ECS 작업에 붙고, 변경은 코드로만 알고(`state:modified`), 이름 바꾸기 없는 REST 카탈로그는 지우고 다시 짓는다(#964, 빈 표) | 불채택([ADR-0588](./0588-the-dbt-project-nobody-runs-is-deleted-and-transforms-stay-on-dagster-partitions-with-code-versions.md) 조건 그대로). SQL 모양만 dbt 모델(SELECT 하나)과 맞춘다 |
| SQLMesh v0.237.0 (2026-12-11, 최신) | 위 + `table_diff` | `pyproject.toml` 12 행 `duckdb<2` | 불채택: DuckDB 2.0 에서 안 돈다 |
| dlt 1.33.0 (2026-12-02) | 수집·merge/SCD2 | OSS 의 merge 는 Delta 만(`delta-iceberg.md` "Table format merge support"), Iceberg REST(Lakekeeper) 대상은 dltHub 상용 라이선스(`hub/ingestion/iceberg.md`). motherduck·ibis extra 는 `duckdb<2` | 불채택: 수집은 이미 Rust, OSS Iceberg merge 없음 |
| iceberg-rust 0.11.0 (2026-11-03) | Iceberg 커밋 | `transaction/` 의 동작은 fast append·expire·schema·properties 뿐, overwrite·row-delta·merge 없음 | 이미 쓴다(append). merge 는 필요 없다: append-only + 바뀐 키만(`silver_changes`, ADR-0564) |

결론: 가장 단순한 표준은 DuckDB 내장 리더와 레인당 SQL 이고, 러너는 이미 있는 `silver_load_lane`(Dagster 파티션·`code_version`) + iceberg-rust append 다.

## Decision

1. **공용 부품은 data.go.kr 파일 부품 하나다(새 메커니즘이 아니다).** `data_go_kr_file_data_stage` + `data_go_kr_file_data_silver_load` 가 계약 항목 하나를 레인 고유 Rust 없이 돌린다: 읽기(ZIP 멤버·엄격 디코드·머리줄·폭) → 열 만들기 → 키 → 받아들임 관문 → 링크(`place_identity_stage`, ADR-0646) → 비교 → 패스 커밋(ADR-0631) → 법정동 변경 따라가기(ADR-0329 §3).
2. **레인 = 계약 항목.** 항목이 자기 몫을 선언한다:
   - `silver_columns`: 표가 원천 열을 타입 열로 가지면, 열마다 머리줄 이름 위의 DuckDB 식 하나. 없으면 행을 통째로 둔다(`row_key`·`provider_fields_json`).
   - `place_link`: 링크 종류와 그것이 읽는 열(머리줄 이름, 또는 `silver_columns` 가 만든 표의 열).
   - `member.short_rows: read_as_empty_cells`: 머리줄보다 짧은 줄을 빈 칸으로 읽는다(등록공장의 Spark 잡이 그랬다). 긴 줄은 언제나 거부한다.
   - `own_job`: 그 작업의 레인이 이 항목을 맡는다. AWS 레인은 같은 명령 `run-data-go-kr-file-data-silver` 에 환경 `JOB` 하나로 고른다(`collect.lanes.registered_factory.environment.JOB`). `own_job` 이 없는 항목은 기존 레인 `data_go_kr_file_data` 가 맡는다.
3. **판 규칙은 표 계약이 이미 말한다.** 항목에 새 칸을 두지 않는다. `LakehouseRowVersions` 가 키마다 판이면 키마다 비교하고 사라진 키에 표지를 남긴다(지금 그대로). `Editions { read: Newest }` 이면 판 전체를 쌓고, 판 id 는 멤버 이름 패턴의 첫 캡처(기준일)이며, 따라가기에서 링크 하나라도 움직이면 판 전체를 이번 시각으로 다시 쌓는다(등록공장이 하던 그대로).
4. **등록공장을 옮기고 둘째 길을 지운다.** 같은 PR 에서 `registered_factory_stage.rs`(+시험), `registered_factory_silver_load.rs`, 명령 `load-registered-factory-silver`·`run-registered-factory-silver` 를 지운다. Silver 표·역할·Dagster 자산·`table_health` 은 그대로다(레인 키 `registered_factory`, 역할 `silver-registered-factory`). 판(ADR-0653)은 명령의 진입 모듈에서 계산되므로 따로 고칠 목록이 없다.
5. **구조로 막고 가드는 더하지 않는다(사장 2026-12-16 "규칙보다 구조").** 레인이 단계를 따로 쓸 자리 자체가 없다: 항목만 있고, 판 규칙은 표 계약에서 오고, 명령은 하나다. 새 CI·Semgrep 가드는 없다.

## 같은 원인이 또 있는 곳

| 곳 | 무엇이 레인마다인가 | 주인 |
| --- | --- | --- |
| Bronze→Silver 단일 레인 나머지 12 개(`parcel_number_change_history`·`legal_dong_code_snapshot`·산단 경계·필지 경계·행정경계·온비드·경매·실거래·산단·공고 2·필지 등록부) | 읽기·열·키·커밋을 단계마다 다시 쓴다 | W149 다음 묶음(이 결정의 2 단계) |
| `run-silver-refresh` 손 HUB 레인 16 개 | 32 줄 래퍼·`Lane` 변형·`ExportKind` 줄 | W149: ADR-0551 계열 항목으로 옮겨 래퍼를 지운다 |
| `run-gold-versions`·by-PNU | 이미 공용 트레잇 | 범위 밖(코디네이터 2026-12-16) |

## Consequences

- 등록공장의 값이 두 곳에서 공용 규칙을 따른다(계산값, 같은 입력에서): 도로명으로 찾은 행의 `legal_dong_code` 는 PNU 앞 10 자리, 지번 단계에서 못 찾은 행은 비운다(전에는 주소가 가리킨 법정동을 남겼다). 빈 줄은 줄 번호에 센다(`source_line_number`, 앞 판의 행은 그대로). 키·행 수·`pnu`·`pnu_basis` 는 같아야 하고, AWS 그림자 실행으로 잰다.
- 등록공장 레인은 Bronze 가 없어도 돈다(`always_load`): 법정동 변경 따라가기가 새 판을 기다리지 않는다(사장 2026-10-31 "자료가 코드를 따른다").
- 호스트 `registered-factory-cycle.sh load`(작업은 꺼져 있다)는 같은 명령 `load-data-go-kr-file-data-silver` 를 `JOB` 과 함께 부른다. 호스트 은퇴(W136)와 함께 사라진다.


## Addendum 2026-12-16 — 둘째 조각: 다른 원천 계약의 Bronze 파일(필지고유번호변동연혁, W149)

`parcel_number_change_history` 레인을 같은 부품으로 옮기고 `parcel_number_change_history_stage.rs`(+시험)·`parcel_number_change_history_load.rs`(+시험)·명령 `load-parcel-number-change-history`·`run-parcel-number-change-history-silver` 를 지운다. 레인 고유 Rust 없이 계약 항목이 선언한다. 부품에 더한 것은 모두 일반 선언이다.

| 선언 | 뜻 |
| --- | --- |
| 원천 계약의 `silver_files` | 다른 원천 계약도 같은 모양의 항목을 둔다. 부품이 컴파일해 넣는 계약 목록은 `SOURCE_CONTRACTS` 한 곳 |
| `{"$ref": "#/…"}` | 같은 계약의 값(머리줄·멤버 패턴·인코딩·구분자·키 패턴·`silver_load`)을 다시 쓰지 않고 가리킨다 |
| `bronze_source`, `bronze_key.pattern` | Bronze 원천 이름, 내용 주소 키의 `sha256` 으로 받은 바이트 확인(ADR-0152) |
| `recorded_without_rows` | 데이터 옆의 증거 파일(표 정의 xlsx)은 행 없이 기록 |
| `member.quoting: none`·`delimiter`·`only_member`·`fold_duplicates` | 따옴표 없는 구분자 줄(파이썬 `splitlines`), 멤버 하나뿐, 같은 줄은 첫 줄에 한 번(`duplicate_count`) |
| `place_link.kind: none` | 장소 링크 없는 기록 |
| `snapshot_id` | 판 id 의 DuckDB 식. 파일 값은 매크로 `object_key()`·`bronze_file_key()`·`provider_updated_at()`·`collected_at()`·`member_name()`·`member_capture()` |
| 표 계약 `Events` | 모든 행이 현재, `row_key` 열이 같은 사건(null-safe)이 없을 때만 붙인다(ADR-0318 §8) |

옛 단계의 행 하한·격리 비율 관문(숫자로 결과를 짐작하는 관문)은 부품에 옮기지 않고 받아들임 관문 `parcel_number_change_history_file` 과 꺼진 호스트 인계(Spark 잡 `stage-handoff`)의 같은 검사도 지운다(관문이 표의 Dagster 검사로 선언된 채 보고자가 없으면 안 된다): 격리 행은 버리지 않고 `quarantine_reason` 으로 남으며, 행 회계(W121g RowAccount)가 들어오면 data.go.kr 파일의 두 관문도 지운다. 옛 읽기의 fixture(합성 99999)를 부품 시험으로 옮겨 같은 행이 나오는지 잰다. 호스트 `legal-dong-code-load.sh`(작업은 꺼져 있다)는 넘김을 계획(plan.json)으로 옮겨 같은 명령을 부른다.

## Addendum 2026-12-16 — 셋째 조각: JSON 줄 Bronze 객체(산단 고시·산업용지 분양공고, W149)

`industrial_complex_notice`·`industrial_land_sale_notice` 레인을 같은 부품으로 옮기고 두 단계(`industrial_complex_notice_stage.rs`·`industrial_land_sale_notice_stage.rs`, 각자 `rows.sql`·`changed.sql`·시험), 두 적재(`*_silver_load.rs`), 명령 넷(`load-`·`run-industrial-complex-notice-silver`, `load-`·`run-industrial-land-sale-notice-silver`)을 지운다. 두 레인은 이미 SQL 이었고 Rust 는 서로의 복사본이었다(계획 읽기·SQL 자리 채우기·첨부 비교·커밋 순서).

| 선언 | 뜻 |
| --- | --- |
| `format: json_lines` | Bronze 객체가 gzip JSON 줄. 공용 `load_lines` 가 비지 않은 줄을 줄 번호와 함께 `object_lines` 로 읽는다 |
| `sql`(줄 배열) | 레인의 SQL 하나. 계약 안에 둔다: 부품에 레인마다 파일 목록 줄이 생기지 않게 |
| `sql_parameters` | SQL 의 `{이름}` 자리. 값은 `$ref` 로 같은 계약의 필드 이름·JSON 포인터 |
| `relations` | SQL 이 만드는 관계 → 표. 항목의 `table`(읽은 기록, 다음 계획이 정해지는 표)도 그중 하나 |
| `bronze_sources` | 원천 여럿이 한 레인을 채울 때(분양공고 넷) |

비교 규칙은 표 계약이 말한다(항목에 새 칸이 없다): 키마다 판(`LatestPerKey`)인 표는 키와 내용(적재 열을 뺀 모든 열)이 키의 현재 행과 다른 행만 붙이고, 객체는 읽은 것만 담으므로 사라진 키 표지는 없다. 레인마다의 `changed.sql` 셋이 이 한 규칙이었다. 읽은 기록 표도 같은 규칙을 따른다: 전에는 비교 없이 모두 붙였지만, 읽기는 요청 시각이 키라 새 객체에서는 같은 행이 붙는다.

부품 쪽에 더한 것도 모두 일반 규칙이다: 계획의 객체는 그 원천을 읽는 항목으로 간다(`source_slugs`); 패스의 커밋은 항목의 표(읽은 기록)를 다른 표 뒤에 한다(그 표가 기록한 객체는 다른 표가 다 가진 객체다); 색인 표의 새 키(`control/media_index/`)는 표마다 공용 커밋이 쓴다; 장소를 잇는 항목이 없는 작업은 장소 입력(필지·건물 표)을 고정하지 않는다.

옮기지 않은 것: 옛 분양공고 계획이 객체 키가 내용 주소인지 본 모양 검사(ADR-0152) — 계획은 Bronze 원장에 있는 객체만 낸다. 옛 단계는 객체를 수집 시각순으로 다시 정렬했고 공용 계획은 실린 시각순이다: 한 원천 안에서는 같은 순서이고, 원천이 다르면 키가 겹치지 않아 순서가 결과를 바꾸지 않는다.

AWS 레인 둘은 역할·Dagster 자산·표 그대로이고 명령만 `run-data-go-kr-file-data-silver` + `environment.JOB` 이다. DuckDB 내장 `read_json(format = 'newline_delimited')` 은 줄 번호를 주지 않아(SQL 이 `source_line_number` 를 쓰고, 잘못된 줄을 줄 번호와 함께 거부한다) 줄 읽기는 이미 있는 공용 `load_lines` 가 맡는다.
