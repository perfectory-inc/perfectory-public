---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-18
---

# 레이크하우스 계산 엔진 (호스트 Spark·릴리스) — 은퇴했다

호스트의 Spark 작업, 예약 FLOOR 실행의 호스트 준비, 호스트 릴리스 설치·인증·보존은 데이터 호스트와 함께 은퇴했다([루트 ADR-0659](../../../../docs/adr/0659-decisions-voided-by-the-host-retirement-and-the-removal-of-airflow-datahub-kafka-and-trino.md)).
계산은 발행기 안의 DuckDB 가 AWS ECS 의 Dagster 자산으로 한다([루트 ADR-0616](../../../../docs/adr/0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md)). Spark 는 Iceberg 표 유지보수
(`orchestration/dagster/maintenance/spark_maintenance.py`)에만 남는다. 실행·로그는 [AWS 플랫폼 런북의 Dagster 절](./aws-platform.md#dagster-의-ui-열기-ssm-포트-포워딩).

이 문서는 루트 ADR 과 정의 파일이 가리키는 자리로만 남는다. 옛 절차는 git 기록에 있다.
