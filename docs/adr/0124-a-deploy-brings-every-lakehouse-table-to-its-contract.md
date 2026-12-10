# ADR 0124: 배포는 모든 레이크하우스 표를 계약에 맞춘다

- Status: Accepted
- Date: 2026-10-02
- Builds on: [ADR-0118](./0118-scheduled-data-work-runs-in-airflow-and-reports-lineage.md)(실행),
  [ADR-0123](./0123-data-contracts-are-generated-odcs-from-the-two-sources-that-already-own-the-facts.md)(계약·품질 검사)

## Context

표에 칸을 붙이는 코드(`evolve_iceberg_table_to_contract`)가 그 표를 다시 쓰는 작업 안에만 있으면,
작업이 돌지 않는 동안 새 계약이 기존 표에 도달하지 않는다. 배포 성공이 계약 적용을 보장하지 못하는 것이
근본 원인이다. 스키마 변경과 백필은 별도 커밋이므로, 칸을 붙인 뒤 값 채우기에 실패한 상태도 재시도해야 한다.

불변식은 기존 표의 계약 칼럼과 타입·순서가 배포의 계약과 일치하고, 등록된 필수 백필에 빈 값이 남지 않는 것이다.
계약 밖의 칸은 명시된 임시 호환 예외 외에는 거부한다. 예외가 있어도 나머지 검사를 생략하지 않는다.

## Decision

1. **배포의 `migrate` 가 레이크하우스도 맞춘다.** DB 마이그레이션 뒤에 systemd 서비스
   `foundation-lakehouse-migrate` 가 Spark 작업 `lakehouse_schema_migrate.py` 를 돌린다. 계약의 표 가운데
   레이크하우스에 있는 표마다 계약에 선언됐지만 표에 없는 칸이 붙고(계약 순서), 실패하면 배포가 멈춘다. 아직 없는 표는 그 표의
   적재가 만든다.
2. **값이 필요한 새 칸은 백필이 등록돼 있어야 한다.** 데이터가 있는 표에 필수(`required`) 칸이 새로 붙으면, 그
   칸을 채우는 함수가 `lakehouse_schema_migrate.BACKFILLS` 에 있어야 하고 같은 실행에서 채운다. 없으면 칸을 붙이기
   전에 멈춘다. 백필 함수는 그 표를 만드는 작업의 함수를 그대로 쓴다 — 다시 만든 값과 백필한 값이 같아야 한다.
3. **백필은 안전하게.** `refs`의 `main` 스냅숏을 번호로 고정한다. 시간상 최신 스냅숏은 롤백된 데이터일 수 있다.
   등록된 필수 칸이 이미 있어도 NULL 또는 빈 문자열이면 백필을 재계획한다. 행 수와 빈 값 0을 확인하고 덮어쓴 뒤
   다시 읽어 확인한다. Iceberg DataFrame overwrite의 `isolation-level=serializable`과
   `validate-from-snapshot-id`로 고정 시점 이후의 동시 쓰기를 검사하여, 충돌 시 커밋을 거부한다. 이전 스냅숏은 남는다.
4. **타입 불일치와 미등록 칸은 배포를 멈춘다.** 순서만 다르면 Iceberg 메타데이터로 계약 순서에 맞춘다.
   위치로 쓰는 기존 `INSERT`가 값을 엉뚱한 칸에 넣지 않도록 공용 스키마 진화 함수의 최종 순서 검사도 유지한다.
5. 매일 품질 검사(ADR-0117 §6)가 이 단계를 거친 뒤에도 남는 어긋남을 알린다.
6. **parent-link 계약 반영 전의 좁은 호환 예외.** `infra/lakehouse/contracts/lakehouse-known-drift.json`의
   `extra_columns`가 허용할 칸 이름·타입·nullable을 정의하는 유일한 목록이다. 각 항목은 `since`·`reason`·
   `closes_when`을 요구한다. `silver.building_register_units`의 알려진 증거 칼럼만 임시로 허용하고,
   실제로 존재하는 칸만 선택적 문자열로 보존한다. 새 칸을 만들거나 정본 계약·일반 적재 함수의 검사를 완화하지 않는다.
   칸 추가·순서 변경·백필에서도 그 값을 보존하고, 결과에 `temporary_extra_columns`를 명시한다.
   다른 칸·다른 표·잘못된 타입/nullable·미등록 필수 백필은 계속 실패한다. 표 전체를 건너뛰는 예외는 금지한다.
   후속 parent-link 계약에 이 칸들이 들어오거나 표에서 모두 사라지면 예외를 제거해야 한다. 계약 편입과 같은 변경에서
   JSON 항목을 제거하지 않으면 검사와 배포가 실패한다.

## 검토한 대안과 근거

- 표 전체를 건너뛰면 무관한 타입·백필 결함까지 숨기므로 기각한다.
- 정본 계약에 먼저 칸을 추가하면 parent-link의 적재·계보 의미를 승인하지 않은 채 계약만 넓히므로 기각한다.
- 별도 스키마 변경기나 잠금 시스템을 만들지 않고 기존 공용 진화 함수와
  [Iceberg의 스키마 진화](https://iceberg.apache.org/docs/latest/evolution/),
  [Spark overwrite 충돌 검증](https://iceberg.apache.org/docs/latest/spark-configuration/),
  [스냅숏 참조 조회](https://iceberg.apache.org/docs/latest/spark-queries/)를 재사용한다.
- 등록된 필수 백필의 빈 값은 배포에서 검사한다. 그 외 기존 값의 도메인 품질은 일일 품질 검사 책임을 유지한다.

## Consequences

- 칸을 더한 코드는 그 배포에서 운영 표에도 들어간다. 손으로 기억할 일이 없다.
- 배포마다 Spark 가 한 번 뜬다(바꿀 칸이 없으면 계약과 표를 대조만 하고 끝난다).
- 필지 패널 전용 백필 작업은 이 단계의 등록 백필로 바뀐다.
- 정적 계획 검사는 Spark 없이 실행한다. 실제 메타데이터 변경·백필·롤백·동시 쓰기는 자격증명 없는 로컬 Iceberg
  통합 테스트로 검증한다.

## 2026-12-10 덧붙임: Lakekeeper 에서는 조정기가 맞춘다, 맞출 수 없는 변경은 재구성을 선언한다 (W121g, 코디네이터)

**사고.** #2204 가 `silver.building_register_apartment_price` 의 계약에 선택 열 `row_state` 를 붙이고 행이 쌓이는 규칙을
editions 에서 latest_per_key 로 바꿨다. Lakekeeper 조정기(`reconcile-lakehouse-catalog`, root ADR-0624 A6)는 살아 있는 표가
계약과 다르면 적용을 멈출 뿐, 이 ADR 의 결정 1(빠진 칸을 붙인다)을 하지 않았다. 그래서 그 계약을 가진 릴리스부터 모든
aws-apply 가 `Apply lakekeeper-prod` 에서 멈췄다. 손으로 한 다시 짓기(`rebuild-table.py`)도 같은 함정에 걸렸다. 그 스크립트가
디스패치한 적용은 #2204 가 없는 이전 릴리스를 골랐고, 그 릴리스로 표를 옛 모양으로 다시 만들었다. 운영자 스크립트로는
"계약을 가진 릴리스가 표를 만들기 전에 옛 표를 내린다"는 순서를 지킬 수 없다.

**결정.**

1. **조정기가 이 ADR 의 결정 1 을 Lakekeeper 에서 한다.** 선언된 표가 계약의 앞쪽 칸을 그대로 갖고 있고 모자란 칸이 모두
   선택(optional)이면, 조정기가 그 칸들을 끝에 붙인다(Iceberg 스키마 진화, iceberg-rust `UpdateSchemaAction::add_column`,
   행은 다시 쓰지 않고 옛 행은 null 로 읽힌다). 결과는 `{"made":"columns",...}` 한 줄로 찍는다. iceberg-rust 0.11 은 칸을
   옮기지 못한다(`TableCommit` 빌더가 crate 안에만 열려 있다). 그래서 두 칸 사이에 끼는 칸, 필수 칸, 타입·필수 여부 변경,
   지워지거나 이름이 바뀐 칸은 여기에 들지 않는다.
2. **그 밖의 변경과 행 규칙의 변경은 같은 PR 이 재구성을 선언한다.** 행 규칙은 `row_versions` 의 종류·edition 칸·묶음, 그리고
   latest_per_key 의 키와 삭제 표시 칸이다(root ADR-0286). 다른 규칙으로 쌓인 행은 새 규칙의 행이 아니다.
   선언은 `config/lakekeeper-prod.contract.json` 의 `reconciler.rebuild` 에 `{표: id}` 로 적는다. 그 적용 안에서 조정기가 다음을
   차례로 한다.
   - 표가 그 id 로 만들어지지 않았으면(표 속성 `perfectory.rebuild`) 지금 자리와 스냅숏을 증거 줄로 찍는다.
   - 퍼지 없이 내린다(창고의 7일 만료까지 `deleted-tabulars` 에서 되살릴 수 있음을 확인한다).
   - 계약으로 빈 표를 다시 만들고 id 를 표 속성으로 적는다. 다음 적용은 그 표를 건드리지 않는다.
   - 스냅숏이 없는 표는 내리지 않고 표시만 한다.

   그 id 는 표 자산의 Dagster code_version 에 들어간다(`collect_lane.code_version`). 그래서 적용 뒤 Dagster 가
   `code_version_changed()` 로 그 레인을 돌리고, 레인이 Bronze 에서 다시 싣는다. 적용에서 `platform` 은 `lakekeeper-prod` 뒤에
   돌므로, 새 레인 코드는 다시 만든 표에만 쓴다. 이관된 상태(`migrated_state`)는 재구성하지 않는다.
3. **CI 가 배포보다 먼저 거부한다.** `scripts/ci/lakekeeper-migration-check.py` 가 모든 실행(Foundation CI 의 scope 작업)에서
   기준 커밋(PR·merge group·push 의 base)과 이 트리의 계약을 맞대 본다. 대상은 선언된 표다. 1 도 아니고 새 재구성 id 도 없는
   변경, 그리고 선언되지 않은 표나 이관된 상태의 재구성을 거부한다.
   - ADR-0259 는 git 이력의 계약으로 운영 모양을 짐작하는 대안을 기각했다. Basin 의 표는 계약과 어긋날 수 있었기
     때문이다. Lakekeeper 에서는 사정이 다르다. 조정기가 매 적용에서 어긋남을 실패로 막으므로, 살아 있는 표는
     마지막으로 적용된 계약 그대로다. main 에 쌓인 계약 단계 하나하나를 조정기가 할 수 있으면, 그 단계들을 한 번의
     적용에 모아도 할 수 있다.
   - 다시 대 보기: #2204 의 단계는 행 규칙 변경으로 거부된다.
4. **`rebuild-table.py` 는 계약이 바뀌지 않는 재구성만 한다**(적재가 틀린 행을 쌓았을 때 등). 디스패치할 적용이 고를
   릴리스(`aws-stack.py target`)가 체크아웃의 그 표 계약을 아직 갖지 않으면, 아무것도 내리기 전에 거부한다.

**결과.** 계약이 살아 있는 표의 칸이나 행 규칙을 바꿔도 배포가 멈추지 않는다. 바꾼 PR 이 어떻게 맞출지(덧붙이기 또는
재구성)를 갖고 들어오고, 그 적용이 실행한다. 운영자 손이 필요 없다. 남는 어긋남(누가 표를 손으로 바꾼 경우)은 지금처럼
적용을 멈춘다.


## 2026-12-10 덧붙임 2: 선택 칸은 계약이 정한 자리에 붙인다 (W138, 코디네이터)

**왜.** ADR 0646 PR 3 은 `gold.place_id_bridge` 에 `method` 칸을 더한다. 버전 표의 칸은 내용 칸 뒤에 `version_seq`·`row_state` 가
붙으므로(`gold_versions_table`), 새 내용 칸은 끝이 아니라 두 칸 사이에 들어간다. 덧붙임 1 의 규칙으로는 재구성이고, 재구성은 표를
비우고 다시 만들어 그 표의 판 이력(덧붙이기만 하는 기록)을 버리며, 첫 빌드까지 표가 빈 틈을 연다. 같은 부류는 버전 표에 내용 칸을 더하는
모든 변경이다.

**확인한 것(고정 버전 기준).**

- Iceberg 규격은 칸 추가와 순서 바꾸기를 메타데이터 변경으로 정한다(https://iceberg.apache.org/spec/#schema-evolution). Java
  `UpdateSchema.addColumn`·`moveAfter` 가 그 API 다(https://iceberg.apache.org/javadoc/latest/org/apache/iceberg/UpdateSchema.html).
  REST 의 모양은 `add-schema`(필드 id 를 가진 스키마 전체)·`set-current-schema` -1·`assert-current-schema-id` 다
  (https://github.com/apache/iceberg/blob/main/open-api/rest-catalog-open-api.yaml).
- Lakekeeper v0.15.1 은 커밋의 갱신을 Iceberg 의 `TableMetadataBuilder` 로 그대로 적용한다
  (https://github.com/lakekeeper/lakekeeper/blob/v0.15.1/crates/lakekeeper/src/server/commit_tables.rs `apply_commit`).
  `add_schema` 는 필드 순서를 바꾸지 않고 `last_column_id` 만 올린다. 막는 것은 스키마 id 를 다른 내용으로 다시 쓰는 일뿐이다.
- iceberg-rust 의 최신 릴리스 0.11.0(2026-12-10 의 main 도 같다)은 칸을 끝에만 붙이고 옮기지 못한다. 위치를 정한 스키마를 커밋할
  공개 길(`TableCommit` 빌더, `TransactionAction`)도 crate 안에만 열려 있다
  (https://github.com/apache/iceberg-rust/blob/v0.11.0/crates/iceberg/src/transaction/update_schema.rs, `catalog/mod.rs`,
  `transaction/action.rs`).

**결정.**

1. 덧붙임 1 의 결정 1 을 넓힌다. 살아 있는 칸이 계약 칸의 순서를 지킨 부분열이고, 모자란 칸이 모두 선택이며 원시 타입(목록·맵·구조체가
   아님)이면, 조정기가 계약 순서의 새 스키마를 만든다. 살아 있는 칸은 필드 id 를 그대로 두고, 붙는 칸은 표의 마지막 id 다음 id 를 받는다.
   커밋은 REST 규격의 그 세 줄 하나이고, 이 저장소가 iceberg-rust 에 없는 REST 커밋을 두는 한 곳
   (`lakehouse-infrastructure` `IcebergRestCatalog::set_current_schema`, 태그·브랜치 커밋과 같은 모듈)으로 낸다. 그 카탈로그는
   모든 실행처럼 설정에서 연다(`CatalogSettings::rest_catalog`, 조정기 자신의 OAuth 클라이언트, root ADR-0624 P6). 끝에 붙이는
   경우도 같은 길로 한다(길 하나). 행은 다시 쓰지 않는다. 그 id 가 없는 옛 파일은 null 로
   읽힌다.
2. 필수 칸, 중첩 타입 칸, 지우거나 이름·순서·타입·필수 여부를 바꾼 칸, 행 규칙 변경은 여전히 재구성이다(덧붙임 1 의 결정 2).
3. `lakekeeper-migration-check.py` 의 `appended` 가 같은 규칙으로 판정한다.
4. iceberg-rust 가 위치 지정 스키마 갱신을 공개하면 이 REST 커밋을 그 API 로 바꾼다.

**막는 사고.** 버전 표에 내용 칸 하나를 더하려고 표를 재구성해 판 이력을 잃고, 재구성과 첫 빌드 사이의 빈 표를 읽은 레인이 빈 결과를
내는 일.
