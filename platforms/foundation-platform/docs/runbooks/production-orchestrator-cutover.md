---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-18
---

# 예약 작업 운영 (Airflow) — 은퇴했다

Airflow 와 그것이 시작하던 호스트 systemd 작업은 데이터 호스트와 함께 은퇴했다([루트 ADR-0659](../../../../docs/adr/0659-decisions-voided-by-the-host-retirement-and-the-removal-of-airflow-datahub-kafka-and-trino.md)). 예약 작업은 AWS ECS 의
Dagster 자산이다([루트 ADR-0616](../../../../docs/adr/0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md)). 실행·로그·재시도는 Dagster 에서 본다: [AWS 플랫폼 런북의 Dagster 절](./aws-platform.md#dagster-의-ui-열기-ssm-포트-포워딩).

이 문서는 루트 ADR 과 `definitions/production-orchestrator.definition.json` 이 가리키는 자리로만 남는다. 옛 절차는 git 기록에 있다.
