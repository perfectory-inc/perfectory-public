# ADR 0609: 데이터 카탈로그의 사실은 우리가 가진 파일과 API 에 있고 DataHub 는 걷어 낸다 — 실행 기록은 Dagster, 품질 결과는 계약에서 생성한 Dagster 자산 검사, 칸·계보는 계약·Iceberg REST·파이프라인 그래프

- Status: Accepted (2026-11-23, 소유자 결정 "DataHub 를 걷어 내라, 빠르게"; 코디네이터가 네 PR 계획을 승인)
- Date: 2026-11-23
- Supersedes: [ADR-0117](./0117-metadata-has-one-contract-per-dataset-and-one-place-to-look.md) §3(사람이 보는 곳은 DataHub 하나), §4(DataHub 의 Zitadel 로그인), §6(품질 결과는 DataHub);
  [ADR-0118](./0118-scheduled-data-work-runs-in-airflow-and-reports-lineage.md) §2(실행 기록은 OpenLineage 로 카탈로그에), §4(품질 결과는 카탈로그에);
  [ADR-0119](./0119-staff-read-the-data-catalog-in-dawneer-through-foundation.md) §4·§5(Foundation 이 GMS 에 닿는 길과 그 보호);
  [ADR-0165](./0165-dawneer-shows-operations-status-from-the-data-catalog-and-the-job-list.md) §1·§2 의 출처 칸(실행은 DataHub 의 OpenLineage 기록, 품질은 DataHub `odcs` 데이터셋)
- Builds on: [ADR-0432](./0432-a-published-dataset-passes-blocking-dagster-asset-checks-generated-from-its-contract.md) §5(계약 `quality` 에서 검사 종류를 생성하는 일은 다음 조각),
  ADR-0123(계약은 두 정본에서 생성), ADR-0583(Dagster 가 정한다), [ADR-0605](./0605-scheduled-job-pools-are-cut-by-the-resource-they-guard-and-counted-by-dagsters-own-pools-and-a-jobs-wait-is-measured-not-computed.md)(같은 표 형식)
- 설계 비교: [docs/designs/data-catalog-datahub-vs-dagster.md](../designs/data-catalog-datahub-vs-dagster.md)(2026-11-19, 선택지 B)

## Context

DataHub 는 지금 세 가지 일을 한다. 셋 모두 사실을 만들지 않고 옮겨 담기만 한다.

| 일 | 읽는 곳 | 사실이 실제로 나오는 곳 |
|---|---|---|
| 실행 기록 | 운영 현황 예약 작업 칸과 Slack 경보(`operations.rs` `FLOWS_QUERY`, 30초마다) | Airflow·Dagster 의 실행 |
| 품질 규칙의 결과 | 품질 작업(`data-quality-check.py`)과 운영 현황 품질 칸(`CONTRACTS_QUERY`) | 계약 파일(`contracts/data`)과 품질 작업 |
| 검색·칸·한 걸음 계보 | 더니어 데이터 카탈로그 화면(`data_catalog.rs` `SEARCH_QUERY`·`ENTITY_QUERY`) | 파이프라인 그래프, 계약, Iceberg REST 카탈로그 |

11-19 에 ai-server 에서 읽기 전용으로 잰 값(설계 비교의 "잰 사실"):

- 컨테이너 일곱 개가 **3.79 GiB** 를 쓰고 상한 합은 **7.06 GiB** 다. 그때 스왑은 4,095 MiB 중 3,979 MiB 였다.
- 경보만으로 GMS 를 하루 약 **5,800번** 부른다. GMS 로그 24시간에 느린 GraphQL 118줄(p90 5.5초)이 있었고, foundation-api 는 40분에 `data catalog unreachable` 을 세 번 남겼다.
- 표·칸 수집은 10-01 이 마지막이다(누구도 일정을 걸지 않았다). 계약 143개 중 35개만 등록됐고, 용어집·도메인·태그는 0개다.

2026-11-23 의 main:

- 사용 중인 작업 117개 가운데 113개가 이미 Dagster run 으로 돈다(`dagster` 107, `proxied` 6). Airflow 가 돌리는 것은 `shadow` 넷이고, 11-25 W82b 의 전환 뒤에는 없다.
- 품질 작업은 11-19 부터 모든 계약의 규칙을 계약 파일에서 읽어 돌린다(W82b). 처음 판정한 계약은 7일 동안 보고만 한다.
  하지만 결과는 여전히 DataHub 의 assertion 에 적는다. 그래서 결과 기록이 남는 것은 DataHub 가 assertion 을 가진 계약뿐이고
  (11-19 의 등록 35개), 나머지는 저널에 출력만 된다.
- 계약은 11-19 의 143개에서 지금 177개다(그 사이 새 표의 계약이 생성됐다). 모두 파이프라인 그래프의 노드 하나와
  `table_name` 으로 맞는다(겹침 0, 빠짐 0). 177개 모두 칸을 적고, 허용 값 규칙(`invalidValues`)은 한 계약의 네 칸에만 있다.

## Decision

1. **사실의 자리.** 어떤 사실도 카탈로그에만 있지 않다. DataHub 가 담던 것은 아래 자리에서 읽는다.

   | 사실 | 자리 | 읽는 것 |
   |---|---|---|
   | 실행 기록 | Dagster 의 run 저장소. `shadow` 넷은 11-25 까지 Airflow `dagRuns` | 운영 현황 예약 작업 칸, Slack 경보 (PR 2) |
   | 품질 규칙 | 계약 파일 `contracts/data/*.odcs.yaml` | 품질 작업, Dagster 코드 위치 |
   | 품질 결과 | Dagster 자산 검사의 평가(event log) | 운영 현황 품질 칸, 품질 작업의 "바뀌지 않은 표" 판단 |
   | 계약마다 집행이 시작되는 때 | 품질 유닛의 상태 디렉터리 `first-checked.json`(처음 판정한 시각, 전에 판정된 것은 0) | 품질 작업 |
   | 칸(이름·형·설명) | Iceberg REST `loadTable` + 계약의 칸 설명 | 데이터 카탈로그 상세 (PR 3) |
   | 표 단위 계보 | `docs/catalog/pipeline-graph.v1.json`(Dagster 자산 그래프와 같은 간선) | 상세의 앞뒤 흐름, 흐름 지도 (PR 3) |
   | 검색 | 그래프 노드와 계약의 이름·설명·칸 이름을 Foundation 이 메모리에서 거른다 | 데이터 카탈로그 검색 (PR 3) |
   | 담당 | 계약의 `team` | 상세 |

2. **품질 검사는 계약에서 생성한 Dagster 자산 검사다(ADR-0432 §5 의 다음 조각).**
   - `orchestration/dagster/contract_checks.py` 가 계약 파일마다 검사를 선언한다. 대상 자산은 그 계약의 `physicalName` 을
     `table_name` 으로 가진 그래프 노드다. 자산 키·표 이름은 코드에 적지 않는다.
     - `contract_columns_present`: 계약이 칸을 적은 표마다 하나. 계약의 칸이 모두 물리 표에 있는가.
     - `contract_allowed_values_<칸>`: 허용 값 규칙 하나마다 하나. 값이 있는 행이 모두 허용 값 안에 있는가.
   - 평가는 품질 작업의 유닛이 낸다. 유닛은 칸마다 결과를 Pipes `report_asset_check` 줄로 저널에 쓰고, 그 유닛을 돌린 op 가
     평가로 기록한다(실버 적재의 결과 검사와 같은 길, ADR-0559). REST `report_asset_check` 쓰기도, 인증 없는 웹서버 쓰기도 없다.
   - **op 의 규칙 하나가 넓어진다.** 지금까지 run 은 자기가 쓰는 데이터셋만 판정했다. 품질 작업은 남이 쓰는 표를 판정하는 것이
     일이다. 그래서 `contract_checks` 가 그 검사를 낼 작업으로 `data_quality` 를 선언하고, op 는 그 작업에만 계약 검사를 받는다.
     다른 작업이 계약 검사를 내면, 또 품질 작업이 다른 검사를 내면 지금처럼 run 이 실패한다.
   - **심각도는 계약이 집행되는지를 말한다.** 유닛이 정한다. 처음 판정되는 계약의 규칙은 7일 동안 WARN 이다(실패는 `warned`).
     그 뒤와, 전에 판정된 계약의 규칙은 통과든 실패든 ERROR 다. 검사는 막지 않는다(`blocking: false`). 막을 물질화가 이 run
     에는 없다.
   - **집행 규칙이 실패하면 run 이 실패하고(종료 1) 알림이 간다.** 그 run 의 평가도 Dagster 에 남는다. 실패한 op 가 기록한
     사건은 Dagster 가 버리므로(1.13.27: op 이 값을 내거나 돌아올 때만 넘긴다), 품질 작업의 실패한 run 에서만 op 가 평가를
     인스턴스에 run 없는 평가로 넣는다. Dagster 의 `report_asset_check` 가 쓰는 같은 길이고, 각 평가는 그 run id 를 적는다.
     다른 작업의 실패한 run 은 아무 평가도 남기지 않는다(실패한 그림자 빌드의 판정은 판정이 아니다).
   - 바뀌지 않은 표(스냅숏과 규칙 지문이 직전 평가와 같은 표)는 다시 세지 않는다. 직전 결과를 이 run 의 평가로, 오늘의
     심각도로 다시 낸다. 직전 평가는 Dagster 의 읽기 전용 웹서버에서 읽는다(`jobs.v1.json` `observers.dagster.ui`). 웹서버가
     답하지 않으면 건너뛰기만 없어지고 모든 표를 센다(조정자가 같은 오류를 넘기듯이).
   - **옮겨 갈 때.** `first-checked.json` 에는 DataHub 가 결과를 가진 계약이 없다(그것들은 DataHub 로 "전에 판정됨"을 알았다).
     이 파일에 없는 계약을 만나면 DataHub 에 한 번 묻고, 판정한 적이 있으면 0 을, 없으면 지금을 적는다. 첫 run 이 이미
     판정된 계약을 모두 적은 뒤에는 새 계약에만 묻는다. DataHub 가 답하지 않으면 아무것도 적지 않고 그 run 에서만 WARN 으로
     내며, 다음 run 에 다시 묻는다. PR 4 는 그 전에 호스트에서 읽기 전용으로, 판정되는 계약이 모두 이 파일에 있는지 본다.
   - 운영 현황 품질 칸(`GET /data-catalog/v1/quality-checks`)은 Dagster 에서 계약 검사의 목록과 마지막 평가를 읽는다.
     식별자는 DataHub URN 대신 자산 키와 검사 이름이다(`asset_key`, `check_name`).

3. **Dawneer 의 두 화면도 같은 원칙이다.** 실행 기록(PR 2)과 검색·상세(PR 3)는 이 ADR 의 §1 표를 따른다. 응답 형식은 그대로
   두고 출처만 바꾼다. "DataHub 계보" 링크는 흐름 지도의 노드 링크로 바뀐다.

4. **DataHub 는 배포가 걷어 낸다(PR 4, 11-25 Airflow 의 OpenLineage 송신이 끝난 뒤, W82b 와 함께).**
   - 사람의 손 단계 없이 배포가 `datahub` compose 프로젝트를 멈추고 지운다.
   - 같이 지우는 것: 배포의 DataHub 단계(`apply_datahub`), `compose.metadata-bridge.yml`, 런타임 비밀·호스트 배치·플랫폼 정의의
     `datahub` 항목, Zitadel 앱, 이미지 핀 다섯, 메모리 상한 7.06 GiB.
   - `infra/datahub/dataset_names.py` 는 `orchestration/` 으로 옮긴다. Airflow 자산, Dagster 자산 키, DataHub URN 이 함께 쓰는
     이름 규칙이다. 수집 레시피와 compose 파일은 보관 폴더로 옮긴다. Dagster 의 OpenLineage 송신 코드(`lineage.py`)는 송신처
     없음으로 남긴다.
   - 볼륨은 30일 남긴다. 지우는 것도 배포가 하는 다른 PR 이다(되돌릴 수 없는 유일한 걸음).

5. **다시 들이는 길.** 계약·그래프·Iceberg·Dagster 가 사실을 가지므로, DataHub 를 다시 쓰려면 수집을 다시 켜면 된다
   (레시피 둘, Dagster 플러그인 또는 OpenLineage). 아래 가운데 하나가 참이 되면 다시 본다. 팀 밖의 사람 다섯 명 넘게 스스로
   데이터를 찾는다. Dagster 밖의 원천을 함께 검색해야 한다. 칸 단위 분류·접근 신청이 의무가 된다. 칸 단위 계보가 필요하다.
   데이터를 밖에 판다. 용어집을 실제로 쓴다. 노드가 수천 개를 넘는다. 근거는 설계 비교의 "계기" 다.

6. **Dagster 기본 기능 / 우리 것(계속) / 우리 것(한시).**

   | 것 | 구분 | 언제까지 |
   |---|---|---|
   | 자산 검사와 그 평가의 기록·화면(`AssetCheckEvaluation`, 인스턴스의 run 없는 평가), run 저장소, 자산 그래프, Pipes 메시지 형식 | **Dagster 기본 기능** | 계속 |
   | 계약 파일(ODCS v3.1.0)과 그 생성기, 파이프라인 그래프 | 우리 것, 계속(표준 형식) | 계속 |
   | 계약에서 검사를 생성하는 `contract_checks.py`, 품질 작업의 규칙 실행(`data-quality-check.py`) | 우리 것, 계속 | 계약의 `quality` 를 직접 읽어 Dagster 검사를 만드는 OSS 도구를 쓸 때. 지금 후보: `datacontract-cli`(검사는 하지만 Dagster 검사를 만들지 않는다) |
   | 저널의 Pipes 줄을 읽는 것(`systemd_pipes.JournalMessageReader`)과 op 의 받는 규칙(`check_evaluations`: `data_quality` 만 남의 표의 계약 검사, 심각도는 유닛), 실패한 run 의 평가 넣기 | 우리 것, 계속 | 유닛이 Dagster 의 Pipes 클라이언트로 직접 보고할 때(systemd 유닛을 Dagster 가 띄울 때) |
   | 검사를 혼자 돌릴 때의 다시 말하기(`restate`), 건너뛰기의 GraphQL 읽기 | 우리 것, 계속 | 위와 같은 때 |
   | 첫 판정 7일 보고만(WARN), `first-checked.json` | 우리 것, 계속 | 끝 조건 없음. ODCS 의 `quality[].severity` 는 고정 값이라 "첫 판정 뒤 7일"을 적지 못한다 |
   | Foundation 의 고정 질문(품질 칸, 실행 기록, 검색·상세)과 메모리 거름 검색 | 우리 것, 계속 | §5 의 조건 하나가 참일 때 |
   | 품질 작업이 DataHub 에 묻는 "전에 판정됨" | 우리 것, **한시** | 판정되는 계약이 모두 `first-checked.json` 에 있을 때. 지우는 것은 PR 4 |

   DataHub 컨테이너와 그 배포 단계는 이 표의 셋 중 어느 것도 아니다. PR 4(11-25 뒤)가 걷어 낸다.

## Consequences

- **결과 기록이 DataHub 가 아는 계약에서 177 계약으로 넓어진다.** 판정 자체는 11-19 부터 모든 계약에 돌았다. 보고만 하는 7일은
  다시 시작하지 않는다(`first-checked.json` 이 그대로다). 레이크하우스에 아직 표가 없는 계약(11-19 에 잰 것으로 6개)은 평가가
  없고, 품질 칸에 "결과 없음"으로 보인다.
- **Dagster 에 검사가 181개 생긴다.** `contract_columns_present` 177, `contract_allowed_values_*` 4. 코드 위치를 불러올 때 계약 파일
  177개를 읽는다(프로세스마다 한 번). 릴리스에 이미 있는 파일이고, 이미지에는 싣지 않는다. 계약이 그래프와 어긋나면 불러오기가
  실패하므로, CI `dagster-observe` 레인이 실제 계약 전부로 같은 선언을 짓는다.
- 품질 칸은 검사 목록을 Dagster 에서 읽는다. 코드 위치가 불러지지 않아 계약 검사가 하나도 없으면, 빈 목록이 아니라 503 이다.
- 운영 현황 품질 칸의 응답에서 `dataset_urn`·`assertion_urn` 이 `asset_key`·`check_name` 으로 바뀐다. 더니어는 목록 키만 바꾼다.
  검사 종류는 `DATA_SCHEMA`·`FIELD` 에서 검사 이름으로 바뀐다.
- PR 4 까지 DataHub 는 돈다. 그 사이 품질 결과는 DataHub 에 새로 쌓이지 않는다. DataHub 의 assertion 결과는 11-23 에서 멈춘 기록이다.
- 증명. Python 은 CI(`dagster-observe` 레인, 코드 위치 이미지 안)가 판정한다. Rust 는 CI 가 판정한다. 배포 뒤에는 DataHub 가 아직
  돌므로, DataHub 가 결과를 가진 계약마다 그 마지막 결과와 Dagster 의 첫 평가를 호스트에서 읽기 전용으로 맞대 본다. 몇 개인지는
  그때 DataHub 에서 센다. 나머지 계약은 Dagster 의 평가가 177 계약의 판정 줄(저널)과 같은지 본다.
- 되돌리기: 이 PR 의 revert. Dagster 에 남은 평가는 해가 없다(검사 선언이 사라지면 화면에도 없다).

## 기각한 대안

- **REST `POST /report_asset_check/` 로 쓰기**(설계 비교의 "계획" 2): OSS 웹서버의 REST 에는 인증이 없고, 호스트가 닿는 웹서버는
  읽기 전용이다. 쓰기 웹서버를 열거나 쓰기 관문에 REST 를 더해야 한다. Pipes 줄은 이미 있는 길이다.
- **DataHub 와 Dagster 에 두 주 동안 같이 쓰기**(설계 비교의 "계획" 2): 소유자가 "빠르게"를 골랐다. DataHub 는 PR 4 까지 돌고
  마지막 결과가 남으므로, DataHub 가 아는 계약은 배포 뒤 한 번 맞대 보는 것으로 같은 것을 증명한다.
- **계약마다 검사 하나(칸 결과는 메타데이터)**: 칸마다 "바뀌지 않음"과 결과를 따로 보이던 화면이 칸 단위를 잃는다.
- **DataHub 를 Airflow 가 없어질 때까지 두기(선택지 C)**: 3.8 GiB 와 경보 경로의 느린 GMS 를 그만큼 더 지고, 얻는 사실은 없다.

## 개정 각주 — 2026-11-24, §1·§3 의 조각(PR 3): 검색·상세는 그래프 노드와 Iceberg 의 현재 스키마다

이 각주는 결정을 바꾸지 않는다. §1 표의 칸·계보·검색 줄을 구현한 모양과, 표와 다른 한 가지를 적는다.

- **식별자.** 응답 형식은 그대로다(§3). `urn` 의 값이 DataHub URN 에서 파이프라인 그래프의 노드 `id` 가 된다. 이름은 노드의 `title`,
  `platform` 은 노드의 `type`, 설명은 표 이름(있으면)과 노드의 `description` 이다. 작업(`dataJob`) 엔티티는 없다: 계보는 표 단위 간선이다.
- **검색.** Foundation 이 릴리스의 그래프 파일(이미지에 실린 `pipeline-graph.v1.json`)을 메모리에서 거른다. 물음의 낱말이 모두 노드의
  `id`·`title`·`table_name`·`description` 에 있어야 하고, 대소문자는 가리지 않으며, 순서는 그래프의 순서다. 노드는 291개다.
- **표와 다른 것: 칸 이름으로는 찾지 않는다.** §1 은 "계약의 칸 이름"도 거른다고 적었다. 계약 파일은 YAML 이고 Foundation 에는 YAML 을 읽는
  의존성이 없으며, 계약의 이름·설명은 그래프에서 생성된 것이라 그래프가 이미 가진다. 칸 이름 검색 하나를 위해 의존성이나 색인 파일을
  더하지 않았다. 칸은 상세에서 본다. 칸 이름 검색이 필요해지면 계약 생성기가 칸 이름을 그래프 노드에 싣는 것이 길이다.
- **칸.** `table_name` 이 있는 노드는 Iceberg REST `loadTable` 의 현재 스키마(`current-schema-id`)를 읽는다(읽기 전용 토큰, 운영 지도와 같은
  설정). 형은 Iceberg 의 형 이름이고 설명은 스키마의 `doc` 이다. 계약의 칸에는 설명이 없어(177 계약 모두) 계약에서 읽을 것이 없다.
  레이크하우스에 아직 없는 표는 칸 없이 답하고, 카탈로그가 답하지 않으면 503 이다.
- **계보.** 그래프의 간선에서 한 걸음 앞·뒤의 노드를 각각 한 번씩 낸다.
- **더니어.** 데이터 흐름의 상세는 노드 `id` 로 상세를 연다(`catalog_urn` 을 거치지 않는다). "DataHub 계보" 링크를 지웠다: 같은 화면의
  앞뒤 흐름 그림이 그 일을 한다. 작업 목록 응답의 `catalog_urn`·`catalog_url` 은 PR 4 가 이름 규칙과 함께 지운다.
- **지운 것.** Foundation 의 DataHub GraphQL 호출(`SEARCH_QUERY`·`ENTITY_QUERY`)과 `FOUNDATION_PLATFORM_DATAHUB_GMS_URL` 읽기. 이 PR 뒤
  Foundation 은 DataHub 를 부르지 않는다(품질 작업의 "전에 판정됨" 한 번 묻기만 남고, PR 4 가 지운다).
- **시험.** `entities.rs`(노드→엔티티, 검색·쪽, 이웃), `iceberg_rest_catalog_adapter.rs`(현재 스키마의 칸, 없는 표). OpenAPI 문서는 두 경로의 태그만 바뀐다(핸들러가 `entities` 모듈로 가서, 다른 하위 모듈의 경로처럼 모듈 이름이 붙는다).

## Revision 2026-11-25: 폐지된 법정동 코드에 짝이 있는가 — `contract_region_codes_paired` (W95)

`pnu` 칸이 있는 Silver 계약마다 검사가 하나 더 붙는다(선언은 계약 파일에서, 판정은 같은 품질 작업이, 기록은 같은 Pipes 줄로).
가장 새 법정동 전체 표(`reference.legal_dong_code_snapshot`)에 폐지로만 있고 변경표(`reference.legal_dong_code_change`, 루트
ADR-0145)에 짝이 없는 코드 아래의 행을 센다. 하나라도 있으면 실패다. 종류: 입력 범위(coverage).

- 왜: Gold 는 짝을 거쳐서만 코드를 서빙 판의 코드로 옮긴다. 짝 없는 폐지 코드의 행은 어느 필지에도 닿지 않고, 아무 것도 실패하지
  않는다. 2026-11-25 에 잰 것: 변경표는 2026 년의 변경만 들고 있었고(짝짓기의 `pairing.floor_date` 20260101), 건축물 멸실 원천은
  전북을 아직 45(2024-01 폐지)로 보낸다. Silver 에 11,788 행이 있고 Gold 의 52 아래는 0 이었다. 짝 없는 폐지 시군구는 1995~2024 의
  10 시점에 걸쳐 51 개, 약 14 만 행이다.
- 판정은 동·리 코드(PNU 의 앞 10 자리)로 한다. 나뉜 시군구(2026-07 인천 중구·서구)는 자기 짝이 없고 동의 짝으로 덮인다.
- 고치는 곳은 그 Silver 표가 아니라 변경표다. 짝이 붙으면 같은 행으로 통과한다. 그래서 결과는 표의 스냅샷과 "짝 없는 폐지 코드
  목록"의 지문을 적고, 둘 다 그대로면 다시 세지 않는다.
- 규칙은 계약의 나이와 상관없이 자기 첫 실행부터 7 일 동안 WARN 이다(`first-checked.json` 의 `<계약>#contract_region_codes_paired`).
- 비용: 표마다 `pnu` 한 칸의 집계 한 번. Trino 로 69 표 전부가 1 분 50 초였다(11-25). 발행기의 DuckDB(300 MiB)로는 재지 않았다.
  표 8 개씩 한 번의 발행기 실행으로 센다.

2026-11-29 (W109f): Lakekeeper 카탈로그로 옮긴 표의 계약 검사는 그 표를 쓰는 AWS 적재 레인의 run 이 돌린다. 호스트의 품질 작업은 꺼져 있고
(호스트 범위 `collection`, ADR-0625) 그 카탈로그에 닿지도 않아, 옮긴 표의 검사가 아무 데서도 돌지 않았다(W109e). AWS 코드 위치가 표마다
계약의 규칙 하나에 막는(blocking) 검사 하나를 생성하고(규칙 읽기는 `orchestration/dagster/contract_rules.py` 한 곳: 호스트의 선언·품질 작업과
함께 쓴다), 적재가 물질화한 run 에서 그 뒤에 돈다(새로 쓴 것이 없는 run 은 건너뛴다). 평가는 품질 작업의 것(`data-quality-check.py`
`check_contracts`)을 레인의 카탈로그 클라이언트와 발행기의 `lakehouse-query`(Lakekeeper 모드)로 돌리고, 첫 실행부터 ERROR 다(이 계약들은
전환 전에 호스트에서 판정되었다). 실패하면 run 이 실패하고 `alerts.py` 의 run 실패 경보가 알린다. 지역 규칙(`contract_region_codes_paired`)은
그것이 읽는 법정동 코드 표가 카탈로그에 올 때까지 AWS 에서 선언되지 않는다(그 전환이 레인에 그 표의 `select` 를 더한다).

## 덧붙임 2026-12-10: 지역 규칙은 알리기만 한다 (WARN) — 루트 ADR-0646 §1-6 이 대체 (W129, 코디네이터 승인)

**측정.**
- 멸실 다시 적재(실행 505b230a)가 `contract_region_codes_paired` ERROR 에서 멈췄다. 코드 17개, 210행이었다.
- 17개는 모두 변경표에 old_code 로 한 줄도 없다. 2003~2026 년에 폐지된 코드다. 두 경우가 있다.
  - 같은 이름이 둘로 다시 생겼다(화성 능동 → 동탄구·병점구 능동).
  - 같은 이름의 후속이 없다.
- 짝 만들기 실행은 이들을 일부러 짝짓지 않는다. 법정동 검토 목록(스튜어드 DB 16,862 항목)에 올린다. 대부분 `awaiting_data` 이고, 이유는 "폐지일 전에 뽑은 필지 판이 필요하다"이다. 그러므로 변경표의 구멍이 아니다. 손 목록으로 메울 것도 아니다.

**결정.**
- 규칙은 나이와 상관없이 WARN 으로만 알린다. 적재를 멈추지 않는다. 위 2026-11-25 의 "7 일 뒤 ERROR"와 `first-checked.json` 의 `<계약>#contract_region_codes_paired` 열쇠는 쓰지 않는다.
- 근거는 루트 ADR-0646 §1-6 이다.
  - Silver 는 원천의 PNU 를 원천 날짜 그대로 둔다.
  - 짝이 없는 코드 아래의 행은 2단계 다리(`gold.place_link`)가 놓을 몫이다. 레지스트리가 그 코드를 알기 전까지 놓지 못하고, 이유는 `registry_pending` 이다(§7).
  - 이력 원천(멸실은 2003 년까지)이 이 규칙에 걸려 제 적재 전체를 멈추는 것은 그 결정과 맞지 않는다.
- 셈은 사라지지 않는다. 같은 보고(검사의 metadata)에 `unplaced_reason: registry_pending` 과 행 수(`unpaired_rows`)·코드(`codes`)가 그대로 남는다.
- 원천이 다리를 지나면 그 행의 이유별 셈은 다리의 보고(`place_link_stage::link_counts`, 시도마다 `reason:<이유>`)가 낸다.

## 덧붙임 2026-12-15: 모든 표가 늘 지니는 검사 셋 — 옛·새 비교(T17) 관문을 대신한다 (W121g, 코디네이터 msg_4b9253c52941)

**배경.**
- 사장(12-15): 옛(Basin)·새(Lakekeeper) 비교는 더 이상 관문이 아니다. AWS 가 쓴 것이 정본이다.
- 대신 모든 표가 새 쪽에서 표준 Dagster 자산 검사를 영원히 지닌다. 표마다 코드를 쓰지 않고 공유 부품 하나로 한다.

**결정.**
- 계약 생성기(`scripts/catalog/render-data-contracts.py`)가 레이크하우스 계약에서 표 단위 규칙 셋을 ODCS 에 적는다. `contract_rules.health_rules` 가 그것을 읽고, 검사를 선언하는 곳은 지금처럼 그 한 곳이다.

  | 검사 | ODCS 규칙 | 붙는 표 | 관문(수치 정본) | 심각도 |
  |---|---|---|---|---|
  | `contract_key_unique` | library `duplicateValues`. 키 칸은 `primaryKey` | 현재 행 키가 있는 표(134). `keep_ties` 표는 행 전체가 키 | `table_key_unique` | WARN |
  | `contract_rows_by_sido` | custom `rows_by_sido` | 전부(185). 코드 칸(`pnu`·`legal_dong_code`·`sigungu_code`·`sido_code`)의 앞 두 자리로 시도를 가린다. 없으면 표 하나가 한 무리 | `table_rows_by_sido` | ERROR(막음) |
  | `contract_resolution` | custom `resolution` | 해석기 칸(`place_id` 또는 `pnu`)이 있는 표(110). `gold.place_link` 는 `source` 마다, `method_kind = inferred` 를 추정으로 센다 | `parcel_source_resolution` | WARN |

- 평가는 공유 부품 하나다. `orchestration/dagster/table_health.py` 가 SQL 과 판정을 맡고, `data-quality-check.check_table_health` 가 그것을 부른다. AWS 적재 레인의 계약 검사(`collect_lane.contract_checks`)가 적재 뒤에 돌린다.
- 현재 행은 계약의 SQL 규칙 하나(`current_rows_sql`, ODCS `customProperties.currentRowsSql`)로 센다.
- 직전 평가는 Dagster 이벤트 기록의 검사 metadata 다. 따로 저장하지 않는다. 같은 스냅숏을 같은 규칙으로 센 평가가 있으면 다시 세지 않고 그 결과를 다시 낸다.
- 공식 코드 변경표가 시도를 옮겼으면(전남·광주 → 12) 사라진 옛 시도의 행을 새 시도로 센다. 레인이 변경표를 읽지 못하면 사라진 시도는 실패하고, metadata `renumbering` 이 그 이유를 적는다.
- `place_identity_checks.judge` 는 `table_health.judge` 로 옮겼다. 해석 판정은 한 곳이다.

**아직 하지 않은 것.**
- 시도별 행 수를 입력과 견주는 것: 다음 PR. 입력이 표인 레인에서만 셀 수 있어, 레인 선언의 읽는 표가 필요하다. → 아래 2026-12-16 덧붙임에서 했다.
- `table_key_unique` 는 WARN 으로 시작한다. 첫 평가들로 오늘의 동률을 본 뒤 ERROR 로 올린다(관문 목록의 `severity` 한 줄).
- `table_rows_by_sido` 의 2%·100행은 측정 없이 정했다. 첫 몇 주의 평가로 다시 읽는다(이유는 관문 목록에 있다).

## 덧붙임 2026-12-16: 시도별 행 수를 입력과도 견준다 — 입력의 행 수는 Dagster 인스턴스에서 (W121g, 코디네이터 msg_82323774ebb0) — 아래 덧붙임 (3) 이 지웠다

**결정.**
- 공용 데이터 커밋(`lakehouse_data_commit`, #2441 의 `lakehouse-commit` 줄)이 커밋한 표의 `current_records`·`snapshot_id` 를 `pipes::record` 로 남긴다. run 의 결과(`pipes::outcome`)가 그 표의 Dagster 실체화 metadata 에 싣는다. 한 run 이 같은 표에 두 번 커밋하면 마지막 커밋의 값이다.
- `contract_rows_by_sido` 는 직전 평가뿐 아니라 레인이 읽는 Lakekeeper 표(`collect_lane.input_tables`, 자기가 쓰는 표는 뺀다)와도 견준다. 입력의 행 수는 표를 읽지 않고 Dagster 인스턴스에서 읽는다(`aws/definitions.input_rows`, 새 읽기 권한 없음):
  - 입력 표 자신의 `contract_rows_by_sido` 최신 평가의 `rows_by_group`(시도별),
  - 그것이 아직 없으면 최신 실체화의 `current_records`(표 전체).
- 판정(`table_health.input_verdict`): 시도마다 "이 표의 행 ÷ 입력의 행" 비율을 metadata `input_rows_by_group` 에 남긴다. 직전 평가의 비율보다 관문의 `input_ratio_drop`(2%)보다 더 떨어지고, 직전 비율로 기대한 행보다 `shrink_floor_rows`(100)보다 더 모자라면 그 시도는 실패한다(`input_shrunk_groups`). 양쪽이 모두 시도로 셀 때만 시도별로, 아니면 표 전체끼리 견준다. 처음 보는 입력·시도는 다음 평가의 기준이 된다.
- 입력을 따라가지 못한 적재(입력은 새 판을 가졌는데 이 표는 일부만 실은 것)를 잡는다. 같은 막음(ERROR) 검사 안이다: 선언된 검사는 그대로다.

**아직 하지 않은 것.**
- Bronze 객체만 읽는 Silver 레인은 입력 표가 없어 직전 평가하고만 견준다.
- 입력의 행 수를 자식 프로세스가 커밋한 run(세션이 없는 자식)은 `current_records` 를 남기지 않는다. 그 입력은 자기 행 수 검사의 `rows_by_group` 으로 견준다.
- `input_ratio_drop` 2% 는 측정 없이 정했다(이유는 관문 목록에 있다).

## 덧붙임 2026-12-16 (2): `table_key_unique` 는 직전 판정이 깨끗한 표에서 ERROR (W121g, 코디네이터 msg_82323774ebb0) — 덧붙임 (4) 가 WARN 단계를 지움

**측정.** #2426 이 운영에 올라간 뒤(12-15 22:55Z) 첫 판정을 prod-check logs-query 한 번으로 읽었다(12-16 01:20Z, 24시간): 24개 표가 판정됐고 15개가 깨끗했다. 9개(토지 Silver 8개·`unit_official_price`)는 통과하지 못했는데, 모두 표를 바꾸지 않은 커밋 run 의 시각이라 W144 가 본 "변경 없음 → WARN"(#2458 이 건너뜀으로 고침)과 진짜 중복을 로그로는 가릴 수 없다.

**결정.** 관문의 심각도는 `error` 다. 다만 실패한 판정의 심각도는 판정이 정한다(`table_health.key_severity`):
- 직전 평가보다 공유 키가 늘었으면(깨끗했던 표는 0 에서) ERROR: 막는다.
- 이미 있던 공유 키(첫 평가에서부터, 또는 그 뒤로 늘지 않음)는 WARN: 보이되 읽는 쪽을 멈추지 않는다.
- 표 목록을 두지 않는다. "첫 판정이 깨끗한 곳에서 ERROR" 를 판정 자체로 한다.

## 덧붙임 2026-12-16 (3): 입력 비교(`input_ratio_drop` 2%)를 지운다 (W121g, 코디네이터 msg_a9472d35b2dc·msg_97e3e607534d)

**이유.** 사장 규칙: 손으로 정한 숫자도, 예외도 없다. 게다가 레인 선언의 "읽는 표"는 대부분 `legal_dong_code`·`legal_dong_code_change`·`sigungu_crosswalk` 같은 참조표라(Silver 레인 33개 전부), 그 행 수와의 비율은 적재가 입력을 따랐는지 말해 주지 않았다.

**결정.** `input_of`·`ratios`·`input_verdict`, 관문의 `input_ratio_drop`, Dagster 인스턴스에서 입력 행 수를 읽던 `definitions.input_rows` 를 지운다. `contract_rows_by_sido` 는 직전 평가와의 시도별 견줌만 한다. 그 자리는 정확한 회계가 채운다: 공용 커밋(`DataAppend`)이 시도별 입력 행과 사유별로 버린 행을 반드시 받고, 실체화 metadata 에 남기며, 입력 − 버림 ≠ 출력이면 검사가 실패한다(문턱 없음, 집계 레인은 키로). 모든 길을 채운 뒤 한 번에 병합한다. `current_records`(`pipes::record`)는 남긴다.

## 덧붙임 2026-12-16 (4): `table_key_unique` 는 모든 중복에서 ERROR, 다시 파생한 판은 적재 시각으로 가린다 (W121g, 코디네이터 msg_a9472d35b2dc)

**측정.** 운영 Dagster 의 `contract_key_unique` 판정 기록(12-16 02:05Z, 표를 바꾼 run): 중복이 있는 표는 경매 넷뿐이었다.
- `silver.court_auction_case_document_fetch_attempt` 31,492 키, `court_auction_item_detail` 9,925, `court_auction_sale_specification_fetch_attempt` 1,498, `court_auction_appraisal_report_fetch_attempt` 330. 모든 키가 정확히 두 줄이다.
- 원인: 레인의 code_version 이 바뀌면 공통 계획이 이미 실은 객체를 `<객체>@<판>` 으로 다시 파생한다(#2220). 넷은 읽은 것을 모두 쌓는 표(`Keep::Every`)라 같은 읽기가 같은 원천 판·같은 줄 번호로 한 번 더 붙었다(같은 Bronze 객체가 12-04 스냅숏에는 이름 그대로, 12-16 스냅숏에는 `@<판>` 을 붙여 기록돼 있다). 판 순서가 `(source_snapshot_id, source_line_number)` 뿐이라 두 판이 같고, 현재 행 규칙(`rank() = 1`)이 둘 다 남겼다.
- 다른 표 대부분은 판 순서가 이미 `ingested_at_utc` 로 끝나 같은 일이 생겨도 새 판이 이긴다.
- 토지 Silver 8개·`unit_official_price` 는 #2458 뒤로 표를 바꾼 run 이 없어 판정이 아직 없다(다음 판이 들어올 때 판정된다).

**결정.**
- 키를 하나라도 둘 이상의 현재 행이 나누면 ERROR(막음). 이미 있던 중복을 위한 WARN 단계(`key_severity`)를 지운다.
- 최신 판을 키마다 두는 표의 판 순서는 커밋이 찍는 열(`ingested_at_utc`, Gold 판 표는 `version_seq`)로 끝난다. 경매·온비드·산단 공고·분양 공고 계약에 `ingested_at_utc` 를 붙인다. 다시 파생한 판은 바꾸려던 판보다 새것이 되고, 데이터는 다시 쓰지 않는다(append-only 그대로, 다음 판정에서 넷은 0 이 된다).
- 구조로 막지 못한 몫: 계약은 `const` 슬라이스 선언이라 생성자가 순서를 덧붙일 수 없고, 현재 행 SQL 만 덧붙이면 선언된 순서와 읽는 순서가 둘이 된다(Python 쌍둥이·Gold 스풀 검사가 선언을 읽는다). 그래서 계약 크레이트의 시험 하나(`current_rows::version_order`)가 새 계약을 쓰는 날 막는다.

## 덧붙임 2026-12-16 (5): 행 회계(`RowAccount`)가 공용 `DataAppend` 에 들어가는 유일한 길이다 (W121g, 코디네이터 msg_a9472d35b2dc·msg_97e3e607534d)

**결정.** `DataAppend` 에 `account: &RowAccount` 가 반드시 있다(선택 필드 아님). 커밋은 그 회계를 `row_account` 로 실체화 metadata 에 남기고(`pipes::record`, 한 run 의 커밋들을 더함), 표의 `contract_rows_by_sido` 가 그것으로 판정한다.
- 회계 한 줄: 무리(시도, 코드 열이 없으면 `all`, 코드가 없으면 `none`)마다 `지금 = 직전 − 바뀐 몫 + 읽음 − Σ버림(사유별)`. 회계에 없는 무리는 그대로여야 한다. 문턱 없음: 한 행이라도 설명되지 않으면 실패한다. 회계의 속성(코드 열)이 규칙의 것과 다르면 실패한다.
- 단위: 행이 그대로 쌓이는 표는 행(`Unit::Rows`), 판으로 접는 Gold(`gold_versions_commit`)는 키(`Unit::Keys`: 지은 키를 읽음, 머리의 범위 안 현재 행을 바뀐 몫으로).
- 세는 곳은 공용 부품 하나(`row_account_count`): 릴리스 전체 교체(`release_account`, 같은 키 중복은 `duplicate_key` 로 버림), 쌓은 파일(`staged_account`, 판을 두는 표는 머리에서 같은 키를 바뀐 몫으로). 선언형 적재 부품(`TablePass`)은 커밋 때 그것을 부르고, 단위가 버린 행은 `TablePass::unkept` 로 보탠다.
- 버린 행의 사유는 버린 곳이 이름 붙인다: 내보내기 요약의 `rejected_row_reasons`(HUB 매니페스트·토지 CSV·단일 실행, Dagster 가 내보내기 실체화에 남겨 커밋 단계에 `EXPORTED` 로 넘김), 공용 파일 부품의 빈 칸 레코드(`blank_line`). 요약의 거부 수와 사유 합이 다르면 적재가 멈춘다.
- 예외 목록 없음: `DataAppend` 를 만드는 모든 곳이 회계를 준다(층 적재 `floor_load` 는 W143 이 지우므로 그 PR 이 먼저 병합된다).
- 행 수를 짐작하던 숫자 관문을 지운다: data.go.kr 파일의 행 하한(`data_go_kr_file_rows`, 파일마다 손으로 정한 수)과 줄어듦 상한(`data_go_kr_file_shrink`, 0.15, 근거 측정 없음). 판이 작아지면 회계가 그 차이를 바뀐 몫·사유별 버림으로 설명하거나 실패한다. 원천 파일이 잘렸는지는 읽기가 이미 엄격하게 본다(인코딩, 머리글, 행 폭, 쪽 수 합계, zip 구성원). W149 가 공용 파일 부품으로 옮길 때 이 둘을 행 회계로 넘겼다(#2474).
