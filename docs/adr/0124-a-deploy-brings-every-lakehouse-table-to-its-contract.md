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


## 2026-12-10 덧붙임 3: 재구성은 Iceberg 진화가 못 하는 것만, 그리고 빈 틈 없이 브랜치에서 짓고 한 번에 넘긴다 (W121g, 코디네이터)

**사고.** #2232 가 토지 8표와 철거멸실의 판 이력을 바로잡으려고 재구성을 선언했다(덧붙임 1 의 결정 2). 토지 레인은 장부의 가장
새 판만 실었고, 철거멸실은 202611 을 202610 보다 먼저 실었다. 바뀐 키만 쌓는 표에 옛 판을 새 판 뒤에 붙이면 비교가 새 판과
견주어 현재 행이 틀린다. 12-10 13:11Z 적용에서 조정기는 아홉 표를 퍼지 없이 내리고 빈 표로 다시 만들었다. 다시 싣는 레인은
저절로 돌지 않았다. 토지 8 의 센서는 Dagster 인스턴스에 STOPPED 로 남아 있었고, 철거멸실의 센서는 돌았지만 실행을 내지 않았다.
16:0xZ 에 손으로 재실행할 때까지 place_link·실거래·철거멸실 판 빌드가 빈 표를 읽었다. 재구성의 이유는 규칙에 맞았지만, 덧붙임 1 의
"빈 표로 다시 만든다"가 그 틈을 열었다.

**확인한 것.**

- 스키마 진화는 칸의 추가·삭제·이름 바꾸기·순서 바꾸기와 타입 승격이다. "Schemas may be evolved by type promotion or adding,
  deleting, renaming, or reordering fields in structs". 승격은 `int`→`long`, `float`→`double`, `decimal(P,S)`→`decimal(P',S)`
  (P'>P), v3 의 `date`→`timestamp`·`timestamp_ns` 이다. 필수 칸은 null 이 아닌 기본값과 함께 더한다. "When a required field is
  added, both defaults must be set to a non-null value". 옛 행은 `initial-default` 로 읽힌다
  (https://iceberg.apache.org/spec/#schema-evolution, https://iceberg.apache.org/spec/#default-values). 같은 절은 선택·필수 사이의
  바꿈을 다루지 않고, 이미 쌓인 스냅숏의 순서나 행을 바꾸는 길도 없다.
- 브랜치는 표의 스냅숏을 가리키는 이름 붙은 참조이고 수명이 따로다. write-audit-publish 는 감사 브랜치에 쓰고, 검증 뒤 main 을
  그 머리로 fast-forward 한다(https://iceberg.apache.org/docs/latest/branching/). fast-forward 는 main 이 대상의 조상일 때만
  된다. "Performs a fast-forward of from up to the to snapshot if from is an ancestor of to"
  (https://iceberg.apache.org/javadoc/latest/org/apache/iceberg/ManageSnapshots.html `fastForwardBranch`).
- REST 커밋에서 참조를 옮기는 것은 `set-snapshot-ref` 갱신 하나와 요구 `assert-ref-snapshot-id`(그 참조가 지금 가리키는
  스냅숏)이다. 규격은 조상 관계를 검사하지 않는다. 그래서 커밋하는 쪽이 확인한다
  (https://github.com/apache/iceberg/blob/main/open-api/rest-catalog-open-api.yaml).
- 만료는 각 브랜치가 가리키는 스냅숏과 그 조상을 남기고, main 은 만료되지 않는다(https://iceberg.apache.org/spec/, Snapshot
  Retention Policy). fast-forward 뒤의 main 은 옛 스냅숏을 조상으로 갖는다. 그래서 옛 이력은 만료 규칙 그대로 시간 여행에 남는다.
  새 표를 만들어 이름을 바꿔 끼우면 표의 정체(uuid)와 이력이 끊긴다.

**결정.** 덧붙임 1 의 결정 2·4 와 덧붙임 2 의 결정 2 를 다음으로 바꾼다.

1. **칸 변경은 진화로만 한다.** 위 규격이 허락하는 변경(추가·삭제·이름·순서·승격, 기본값을 가진 필수 칸)은 조정기가 진화로 하고,
   재구성의 사유가 아니다. 지금 조정기는 선택 원시 칸의 추가와 자리만 한다(덧붙임 1·2). 삭제·이름·승격·기본값 있는 필수 칸이
   필요한 계약 변경은 조정기가 그 진화를 갖춘 뒤에 들어온다. 규격이 허락하지 않는 칸 변경(타입 좁히기, 선택에서 필수로)은
   진화가 되는 모양으로 계약을 고친다. 예를 들어 새 선택 칸을 더하고 옛 칸을 지운다.
2. **재구성은 진화가 못 하는 것만 선언한다.** 행 규칙의 변경(`row_versions` 의 종류·edition 칸·묶음, latest_per_key 의 키와 삭제
   표시 칸, root ADR-0286)과, 이미 쌓인 판 이력의 순서나 행을 바로잡는 일이다. 선언하는 PR 은 그것이 진화로 안 되는 이유를 적는다.
3. **재구성은 살아 있는 표를 비우지 않는다(write-audit-publish).**
   - 조정기가 main 의 지금 머리에서 브랜치 `rebuild-<id>` 를 만들고, 그 브랜치에 모든 행을 지우는 커밋을 하나 낸다. main 은
     그대로다.
   - 레인이 그 브랜치에 장부의 판을 오래된 것부터 싣는다. 비교 적재는 브랜치의 머리와 견준다. 읽는 쪽은 main 만 읽으므로,
     그동안 옛 행을 읽는다.
   - 마지막 판 뒤의 검사(판 목록이 장부와 같음, 행 수)가 통과하면 main 을 브랜치 머리로 fast-forward 한다. 커밋은 `set-snapshot-ref`
     main 하나이고, 요구는 main 의 옛 머리다. 그 사이 main 에 다른 커밋이 들어왔으면 요구가 거부하므로, 그 판까지 브랜치에
     실은 뒤 다시 넘긴다. 넘긴 뒤 브랜치를 지운다.
   - 검사가 실패하면 브랜치만 지우고 main 은 건드리지 않는다.
   - 계약이 그대로인 재구성(적재가 틀린 행을 쌓았을 때, `rebuild-table.py`)도 같은 길로 한다.
4. **구현 전까지 재구성을 선언하지 않는다**(코디네이터 2026-12-10). 조정기와 레인이 브랜치에 쓰고 넘기는 구현이 다음 PR 이다. 그
   PR 이 `lakekeeper-migration-check` 를 이 규칙으로 바꾸고, 12-10 에 철거멸실 레인이 code_version 변화에도 돌지 않은 원인을 찾는다.

**막는 사고.** 재구성한 표를 다시 채우기 전에 읽는 쪽이 빈 표를 읽는 일. 진화로 될 칸 변경 때문에 판 이력을 버리는 일.


## 2026-12-11 덧붙임 4: 필수 칸을 선택으로 바꾸는 것도 진화다 (W121g)

**왜.** 세대 가격(`silver.unit_official_price`)의 `dong_name`·`ho_name` 은 계약에서 필수였지만, 원천인 전유부에 동·호 이름이 없는
세대가 있다(202606 판에서 11,825,665 행). 첫 판 커밋을 관문이 거부했고, 없는 이름은 빈 문자열이 아니라 NULL 이어야 한다
(코디네이터 12-11). 계약을 선택 칸으로 고치면 덧붙임 3 의 결정 1 로는 조정기가 못 하는 칸 변경이고, 결정 4 로 재구성도 선언할 수 없다.

**확인한 것.**

- Iceberg Java `UpdateSchema.makeColumnOptional` 은 "Update a column to be optional" 이고, 반대 방향 `requireColumn` 만
  "an incompatible change that can break reading older data" 로 `allowIncompatibleChanges` 를 요구한다
  (https://iceberg.apache.org/javadoc/latest/org/apache/iceberg/UpdateSchema.html). 필수 칸으로 쓴 행은 모두 값을 가지므로 선택 칸으로
  그대로 읽힌다. 파일을 다시 쓰지 않는다.
- 식별 칸은 필수여야 한다(규격 "Identifier Field IDs"). 우리 계약은 식별 칸을 두지 않지만, 조정기는 식별 칸을 선택으로 바꾸지 않는다.
- 커밋 길은 덧붙임 2 와 같다. 필드 id 를 그대로 둔 새 스키마를 `add-schema`·`set-current-schema` 로 낸다. Lakekeeper 는 그
  스키마를 Iceberg 메타데이터 빌더로 그대로 적용한다.

**결정.**

1. 살아 있는 칸과 계약 칸이 이름·타입이 같고, 살아 있는 쪽이 필수이고 계약 쪽이 선택이면, 조정기가 그 칸을 같은 필드 id 의 선택 칸으로
   바꾼다(`lakehouse_catalog_reconcile` `evolved_schema`). 칸 추가와 한 스키마에 같이 들어갈 수 있다. 적용 기록 줄의 `optional` 에
   바꾼 칸 이름이 찍힌다.
2. 선택에서 필수로는 여전히 진화가 아니다(덧붙임 3 의 결정 1).
3. `lakekeeper-migration-check.py` 의 `appended` 가 같은 규칙으로 판정한다.

**막는 사고.** 원천에 없는 값을 NULL 로 두려고 판 이력을 가진 표를 재구성하거나, 빈 문자열 같은 가짜 값으로 필수 칸을 채우는 일.

## 2026-12-15 덧붙임 5: 브랜치에서 짓고 한 번에 넘기는 구현 — 모든 재구성이 한 길로 간다 (W134d, 코디네이터)

**사고.** #2375 가 덧붙임 3 의 결정 4(구현 전까지 재구성을 선언하지 않는다)를 어기고 `silver.parcel_lineage`·`silver.parcel_lineage_run`
의 재구성을 선언했다. 조정기는 덧붙임 1 의 옛 길대로 두 표를 내리고 빈 표로 다시 만들었고(스냅숏 0), 다시 채울 `lineage_derive` 는
12-10 부터 DuckDB 메모리 초과로 실패하고 있어서, 실거래·공매·경매 빌드가 빈 계보를 읽을 처지가 되었다. 12-10 의 토지 8표·철거멸실과
같은 원인이다. 손으로 하는 `rebuild-table.py` 도 표를 내린 뒤 다시 채우는 같은 길이었다.

**같은 원인이 또 어디 있나(트리 전체 검색).** 살아 있는 Lakekeeper 표를 비우는 길은 둘이었다. 조정기의 `rebuild`(선언된 재구성)와
`infra/aws-lakekeeper/rebuild-table.py`(운영자 acceptance 걸음 `lake-rebuild-drop`). 그 밖에 `DROP TABLE`·`CREATE OR REPLACE` 는 모두
DuckDB 작업 공간의 임시 표다. 이 PR 이 두 길을 한 공용 부품으로 바꾼다.

**확인한 것(고정 버전).**
- Iceberg 의 write-audit-publish 는 브랜치에 쓰고 검증 뒤 main 을 그 머리로 옮긴다. REST 규격의 커밋은 `set-snapshot-ref` 와
  `assert-ref-snapshot-id`(snapshot-id 가 null 이면 그 참조가 없어야 함)다(https://github.com/apache/iceberg/blob/main/open-api/rest-catalog-open-api.yaml).
  브랜치의 `min-snapshots-to-keep` 은 만료가 브랜치 조상을 얼마나 남길지 정한다(https://iceberg.apache.org/spec/#snapshot-references).
- iceberg-rust 0.11.0 은 모든 덧붙이기를 `main` 에 짓는다(`SetSnapshotRef`·`AssertRefSnapshotId` 가 `MAIN_BRANCH`). `TableCommit` 빌더는
  crate 안에만 열려 있지만 `take_requirements`·`take_updates` 는 공개다(`catalog/mod.rs`). 그래서 커밋을 풀어 브랜치 이름으로 바꿔
  덧붙임 2 의 REST 길 한 곳으로 낸다.
- 스키마는 표에 하나다. 브랜치에 지은 재구성은 표의 스키마를 바꾸지 못한다.

**결정.**

1. **조정기는 표를 내리지 않는다.** 선언된 id 로 시작하지 않은 표는 main 의 머리를 부모로 한, 파일 없는 시작 스냅숏(요약 `operation`
   delete, `perfectory.rebuild` = id, 합계 0)을 브랜치 `rebuild-<id>` 에 커밋한다. 같은 커밋이 표 속성 `perfectory.rebuild` 를 적고,
   요구는 main 이 그 부모이고 브랜치가 없을 것이다(`IcebergRestCatalog::start_rebuild`). 스냅숏 없는 표는 표시만 한다.
2. **표의 과거는 재구성의 시작에서 끝난다.** 계보를 걷는 모든 읽기(`lineage`: 적재 기록·판·행 수)는 시작 스냅숏에서 멈춘다. 그 앞 커밋의
   영속 사본(`foundation.ingest-batch-objects.<스냅숏|토큰>`, `foundation.edition.<판>`)은 재구성한 표의 것이 아니다.
3. **쓰는 레인만 브랜치를 main 으로 본다.** `collect_lane.rebuild_setting` 이 레인이 쓰는 표(선언의 write 권한)의 재구성을
   `FOUNDATION_PLATFORM_LAKEHOUSE_REBUILD_BRANCHES` 로 넘긴다. 그 run 에서 `IcebergRestCatalog` 의 표 읽기와 커밋기
   (`LakehouseDataCommitter` 의 `RebuildBranchView`)가 브랜치 머리를 main 으로, 위 2 의 옛 사본을 없는 것으로 본다. 커밋은 브랜치로
   간다(참조마다 `min-snapshots-to-keep` 100000: 공개 전엔 만료가 브랜치 조상을 지우지 않는다). 읽는 레인은 옛 main 을 읽는다.
4. **감사 뒤 한 커밋으로 넘긴다.** 그 run 의 계약 단계가 같은 보기로 브랜치를 판정하고, 막는 검사가 모두 통과하면
   `lakehouse-rebuild-publish` 가 감사한다. 브랜치가 재구성의 시작에서 출발하고, 시작 뒤 main 에는 합치기(`replace`)만 있었고, 행이
   있고, main 이 가진 판을 모두 가진다. 통과하면 한 커밋이 main 을 브랜치 머리로 옮기고, 브랜치와 옛 사본을 지우고, 브랜치가 기록한 판을
   사본으로 적는다(요구: main 의 옛 머리와 브랜치 머리).
5. **감사나 계약이 거부하면 main 과 브랜치를 그대로 둔다**(덧붙임 3 의 "브랜치만 지운다"를 바꾼다). 브랜치를 지우면 레인의 다음 run 이
   옛 규칙의 main 에 새 규칙의 행을 쌓기 때문이다. run 은 실패해 경보가 가고, 고친 뒤 다음 run 이 같은 브랜치에 이어 싣는다.
6. **한 길.** 계약이 그대로인 재구성도 같은 선언으로 한다. `rebuild-table.py`·acceptance 걸음 `lake-rebuild-drop` 은 지운다.
7. **CI(`lakekeeper-migration-check.py`)가 미리 거부한다.** (a) 조정기의 진화가 아닌 칸 변경은 재구성이 있든 없든 거부한다(스키마는 표에
   하나다. 이름 바꾸기·지우기·타입 승격처럼 Iceberg 가 허용하는 진화는 처음 필요한 PR 이 조정기에 더한다). (b) 행 규칙 변경엔 새 id 가
   있어야 한다. (c) 새 id 는 그 표의 쓰기 레인 하나가 통째로 도는 AWS 적재(입력으로 시작, files·slices·task 없음)이고 표에 데이터 계약이
   있을 때만 받는다(계약 단계가 공개하므로).
8. 덧붙임 3 의 결정 4 는 이 구현이 배포되면 풀린다. 이미 옛 길로 비워진 표(위의 계보 두 표, 12-10 의 아홉 표)는 표 속성이 id 를 가져
   조정기가 다시 건드리지 않는다. 그 표들은 레인이 다시 채운다.

**막는 사고.** 재구성을 선언한 적용부터 다시 채우기까지 읽는 쪽이 빈 표를 읽는 일. 채우기가 실패해도 읽는 쪽은 옛 행을 계속 읽는다.

## 2026-12-18 덧붙임 6: 아무도 읽지 않는 선택 칸을 지우는 것도 진화다 (ADR-0662, 코디네이터)

**배경.** 실거래 by-PNU 문서 major 2(ADR-0662 덧붙임)가 본번 묶음 칸을 지웠다. 이때 Gold 의 조인 칸 `gold.parcel_real_transaction`
의 본번 묶음 장소 id 칸은 늘 null 인 채로 남았다. 조정기가 칸을 지우지 못하고, 덧붙임 3·5 로는 재구성도 같은 스키마를 지킨다. 출시 전에
늘 null 인 칸을 계약에 두는 것은 옛 판 공존과 같다(ADR-0336 2026-12-15 덧붙임). 덧붙임 5 의 결정 7(a)는 지우기를 "처음 필요한 PR 이
조정기에 더한다"고 했다. 이번이 그 PR 이다. 특별 예외가 아니라 일반 규칙이다.

**결정.**

1. **조정기는 계약이 더는 이름을 대지 않는 살아 있는 칸을 지운다.** 단, 그 칸이 선택(nullable)이고, 표가 가진 어떤 파티션 스펙·정렬 순서(현재 것이든
   옛 것이든)도 그 칸을 원천으로 읽지 않을 때만이다. 식별자 칸은 늘 필수이므로(spec "Identifier Field IDs") 지울 수 없다.
   (`lakehouse_catalog_reconcile::evolved_schema`, Iceberg `deleteColumn`.) 남는 칸은 필드 id 와 자리를 그대로 둔다. 표의
   `last-column-id` 는 줄지 않으므로(메타데이터 빌더가 최댓값을 지킨다) 지운 칸의 id 는 다시 쓰이지 않는다. 이미 쓴 파일은 고쳐 쓰지 않는다.
   그 칸의 값은 옛 스냅숏에 남아, 시간 여행으로는 읽힌다(데이터는 쌓기만 한다).
2. 커밋 길은 덧붙임 2·4 와 같다. 칸 추가·선택화와 한 스키마로 함께 낸다. 조정기가 남기는 기록 `{"made":"columns"}` 에
   `removed` 를 더한다.
3. **필수 칸, 파티션·정렬이 읽는 칸, 계약에서 다른 자리로 옮긴 칸은 여전히 진화가 아니다.** 옮긴 칸은 같은 이름이 계약에 남아 있으므로
   지운 칸이 아니라 자리 바꿈으로 판정한다. 이름 바꾸기는 지우기와 새 칸 추가로 보이고, 옛 값은 옮겨지지 않는다.
4. **CI(`lakekeeper-migration-check.py`)가 같은 규칙으로 판정한다.** 위 1 의 조건(선택, 기준 계약의 `partition_spec`·`sort_order`가
   읽지 않음)에 더해, 지우는 칸을 **읽는 곳이 0** 이어야 한다. 읽는 곳은 저장소에 추적되는 코드 파일(Rust·Python·SQL·TypeScript·
   JavaScript)과 정의 파일(`definitions/*.definition.json`, 소비자의 reads)이며, 칸 이름이 낱말 단위로 하나라도 나오면 읽는 곳으로 센다.
   생성된 계약 산출물·데이터 계약·문서는 칸 이름을 적을 뿐 읽지 않으므로 세지 않는다.

**막는 사고.** 계약에서 칸을 지웠는데 어떤 레인이나 화면이 아직 그 칸을 읽고 있어서, 조정기 적용 뒤 그 읽기가 실패하는 일.
