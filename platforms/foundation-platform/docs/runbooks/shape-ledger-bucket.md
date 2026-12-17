---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-18
---

# 모양 원장 버킷 — 찍던 호스트 유닛은 은퇴했다

[루트 ADR-0476](../../../../docs/adr/0476-production-shape-ledgers-are-published-by-the-host-and-ci-reads-them-with-no-copy.md).
운영 표 모양 원장(Iceberg 표의 열·행 유무, Postgres 의 행 있는 표)은 호스트가 찍어 R2 에 쌓고, CI 는 그것을 공개 읽기 주소에서
받아 판정한다. **찍던 호스트 유닛(`foundation-shape-ledger-check`)은 데이터 호스트와 함께 은퇴했고 AWS 로는 옮기지 않았다**
([루트 ADR-0659](../../../../docs/adr/0659-decisions-voided-by-the-host-retirement-and-the-removal-of-airflow-datahub-kafka-and-trino.md),
[루트 ADR-0616](../../../../docs/adr/0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md)). 머리는 마지막으로 찍힌
것에 머물고, CI 는 그 머리로 판정한다(요약에 낡았다는 경고가 찍힌다).

## 결론

| 무엇 | 어디 | 누가 만드나 |
| --- | --- | --- |
| 버킷 `foundation-platform-shape-ledger-prod` | Cloudflare R2 | `cloudflare-apply.yml` 이 `infra/shape-ledger/main.tf` 를 적용(루트 ADR-0637) |
| 공개 읽기 주소 `https://shape-ledger.perfectory.io` | 그 버킷의 사용자 도메인 | 같은 적용 |
| 잠금 규칙(`shape-ledger/objects/`·`shape-ledger/history/` 무기한) | 그 버킷 | 같은 적용 |
| 쓰기 열쇠 | 없다(찍는 쪽이 은퇴했다) | — |
| 읽기 열쇠 | 없다(공개 읽기). 원장 내용은 이 공개 저장소에 이미 있던 것이다 | — |

## 버킷 안

- `shape-ledger/objects/<원장 이름>/<모양 SHA-256>.json` — 모양마다 한 번만 쓴다(`If-None-Match: *`). 같은 모양을 다시 찍으면 아무것도
  쓰지 않는다. 지우거나 덮을 수 없다(잠금 규칙).
- `shape-ledger/latest.json` — 유일하게 바뀌는 머리. 지금의 두 원장 객체와 `checked_at`(운영이 마지막으로 확인해 준 때).
- `shape-ledger/history/<시각>.json` — 머리가 가리키는 쌍이 바뀐 때의 머리 사본. 지우거나 덮을 수 없다.

## 무엇이 언제 도나

- 찍기: 지금은 아무것도 찍지 않는다(위).
- CI(`foundation-ci.yml` 의 세 작업)는 `scripts/ci/production-shape-fetch.py` 로 머리와 두 객체를 받아 모양 해시를 확인하고 작업 트리의 원장
  자리에 놓은 뒤 판정한다. 실행 요약에 머리의 `checked_at` 과 해시가 남는다.

## 낡음

CI 는 머리의 `checked_at` 이 72시간보다 오래면 요약에 경고를 찍고, 마지막 머리로 판정한다. 운영에 새 표·열이 생겨도 원장은
따라오지 않는다: 찍는 쪽을 AWS 에 다시 두기 전까지 그 변경은 원장 대조에서 보이지 않는다.

## 확인 (읽기만)

```bash
curl -s https://shape-ledger.perfectory.io/shape-ledger/latest.json
```
