# ADR 0659: 호스트 은퇴와 Airflow·DataHub·Kafka·Trino 제거로 효력을 잃은 결정 33개

- Status: Accepted
- Date: 2026-12-17
- Supersedes: ADR-0080, ADR-0122, ADR-0129, ADR-0138, ADR-0159, ADR-0165, ADR-0170, ADR-0174, ADR-0177,
  ADR-0184, ADR-0198, ADR-0235, ADR-0241, ADR-0277, ADR-0308, ADR-0335, ADR-0337, ADR-0343, ADR-0417,
  ADR-0431, ADR-0445, ADR-0455, ADR-0462, ADR-0467, ADR-0504, ADR-0555, ADR-0558, ADR-0565, ADR-0583,
  ADR-0598, ADR-0607, ADR-0608, ADR-0625 (전부, 아래 표)
- Builds on: [ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md)(데이터 작업은 AWS ECS 의 Dagster),
  [ADR-0643](./0643-ai-server-is-an-ai-only-node-managed-from-aws-by-ssm-hybrid-and-ansible-and-ai-is-reached-only-through-one-litellm-gateway-behind-tunnel-and-access.md)(ai-server 는 AI 전용 노드),
  [ADR-0644](./0644-zitadel-on-aws-is-configured-by-a-one-off-opentofu-task-in-the-vpc-its-state-in-postgres.md)(Zitadel 은 AWS),
  [ADR-0609](./0609-the-data-catalogs-facts-live-in-files-and-apis-we-own-and-datahub-is-removed-run-history-from-dagster-quality-results-as-dagster-asset-checks-generated-from-the-contracts.md)(DataHub 제거)

## Context

2026-12-17 스레드 1이 옛 데이터 호스트(ai-server 의 Foundation 운영 계층: systemd 작업, 호스트 배포, compose
런타임, Airflow, Spark·Trino·Kafka 컨테이너)를 멈췄다. 데이터 작업은 AWS 의 Dagster(ADR-0616), 신원은 AWS 의
Zitadel(ADR-0644), ai-server 는 AI 전용 노드(ADR-0643)다. DataHub 는 ADR-0609 로 걷어 냈다.

그런데 그 계층 위에서 내린 결정 대부분이 아직 `Accepted` 로 남아 있었다. 루트 ADR 654개 중 대체 표시가 있는 것은
31개뿐이라, 사람도 에이전트도 은퇴한 장치의 결정을 지금 규칙으로 읽었다. ADR 본문은 고치지 않는 규칙
(write-adr)이므로 옛 결정마다 새 ADR 을 쓰는 대신, 은퇴 한 사건으로 효력을 잃은 결정을 이 ADR 하나가 모아
대체한다.

## Decision

1. **아래 33개는 결정 전체가 은퇴한 장치 위에 서 있어 효력이 없다.** 각 파일의 상태 줄만
   `Superseded by ADR-0659` 로 바꾸고 이전 상태를 그 뒤에 남긴다. 본문은 그대로다.
2. **넣는 기준은 "결정 전체가 사라진 장치에 묶였나" 하나다.** 결정의 한 부분만 은퇴한 장치에 묶이고 나머지
   (원칙·계약·화면)가 살아 있는 ADR 은 넣지 않는다. 그것들은 그 부분을 대체하는 새 결정이 생길 때 그 ADR 이
   `Supersedes (부분)` 으로 다룬다. 관측(Alertmanager·Prometheus)과 릴리스 승인처럼 AWS 에서 무엇이 대신하는지
   아직 정하지 않은 결정도 넣지 않는다.
3. **지금 효력 있는 결정은 `python3 scripts/catalog/render-adr-index.py --effective` 가 보인다.** 상태가
   Superseded·Rejected 로 시작하는 ADR 은 그 목록에서 빠진다.

| ADR | 묶였던 장치 | 지금 |
|---|---|---|
| 0080 | ai-server 루프백 Zitadel issuer | AWS Zitadel(ADR-0644) |
| 0122 | Airflow 가 호스트 systemd 유닛을 시작 | Airflow 제거, Dagster on ECS |
| 0129 | 호스트 compose 의 작업용 Spark 와 메모리 예산 | 호스트 Spark 없음 |
| 0138 | Airflow 풀 슬롯과 호스트 메모리 조합 | Dagster 풀(ADR-0605) |
| 0159 | 호스트 자동 배포 | 호스트 없음 |
| 0165 | 더니어 운영 현황이 DataHub 실행 기록을 읽음 | DataHub 제거, 메뉴는 ADR-0188 로 바뀜 |
| 0170 | 데이터 호스트의 RAON 에이전트 | AWS RAON 작업 |
| 0174 | 작업 기록을 systemd 유닛 저널로 | Dagster run 로그 |
| 0177 | 같은 서버의 스테이징 스모크 | 호스트 없음 |
| 0184 | 호스트 `job_units.py` 와 불변 릴리스 디렉터리 | 호스트 없음 |
| 0198 | 호스트 tmpfiles·저널·이미지 정리 | 호스트 없음 |
| 0235 | 호스트 운영자 스크립트의 감독 첫 실행 | 호스트 없음 |
| 0241 | 호스트 디스크의 Docker·containerd 배치 | 호스트 없음 |
| 0277 | Silver 레인의 systemd `check_service` | 호스트 없음 |
| 0308 | 호스트 배포가 붙잡는 작업만 비움 | 호스트 없음 |
| 0335 | 서빙 호스트의 작업 격리 등급(Proposed) | 배치는 AWS |
| 0337 | 호스트 배포 뒤 Airflow DAG 의 놓친 입력 | Airflow 제거 |
| 0343 | 호스트 compose 상시 서비스(Kafka·JVM) 크기 | Kafka 제거(ADR-0589·0636) |
| 0417 | Dagster 가 강제 명령으로 호스트 systemd 를 돌림 | Dagster 는 ECS 에서 직접 |
| 0431 | 작업 가족별 Airflow → Dagster 이중 실행 단계 | Airflow 제거로 이행 끝 |
| 0445 | 실패한 호스트 유닛의 주인·런북 | 호스트 없음 |
| 0455 | 모든 systemd 유닛의 메모리 선언과 OOM 순서 | Fargate 작업 정의의 memory |
| 0462 | 호스트 대기열의 나이 먹는 시작 | Dagster 풀·대기열 |
| 0467 | 호스트 시작 기록과 조정기 | Dagster 자동화 조건 |
| 0504 | Trino 힙·질의 한도 | Trino 제거 |
| 0555 | 호스트 모양 루트에 설정 적용 시험 | 호스트 없음 |
| 0558 | Airflow 우선순위 무게 계산 | Airflow 제거 |
| 0565 | Dagster 가 Airflow DAG 경로를 모두 대신 | Airflow 제거로 이행 끝 |
| 0583 | 묶음 넷의 Airflow → Dagster 이행 | Airflow 제거로 이행 끝 |
| 0598 | 호스트 Postgres 데이터 디렉터리 배치 | 운영 DB 는 RDS |
| 0607 | 호스트가 지은 RAON 이미지 보존 | AWS RAON 작업 |
| 0608 | 호스트 retention 의 릴리스 이미지 보존 | 호스트 없음 |
| 0625 | ai-server 는 수집만(호스트 범위 스위치) | ai-server 는 AI 전용(ADR-0643) |

## Consequences

- `render-adr-index.py --effective` 목록이 33개 줄어든다. 효력 있는 결정을 찾을 때 이 목록을 읽는다(AGENTS.md).
- 일부만 무효가 된 ADR 과 판정을 미룬 ADR 은 그대로 `Accepted` 다. 그 목록은 이 ADR 을 쓴 작업의 보고에 있고,
  각 부분을 대신하는 결정이 생길 때 하나씩 처리한다.
- 옛 서버 도구·코드의 삭제(SSOT 19)는 이 ADR 과 따로 간다. 이 ADR 은 결정의 효력만 다룬다.
