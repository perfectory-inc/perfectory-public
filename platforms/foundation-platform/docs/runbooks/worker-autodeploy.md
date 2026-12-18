---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-18
---

# Worker 배포 — 릴리스마다 GitHub Actions 가 올린다

[루트 ADR-0637](../../../../docs/adr/0637-cloudflare-deploys-and-edge-applies-run-in-github-actions-under-narrow-account-tokens-and-the-edge-state-is-kms-encrypted.md) 7,
[루트 ADR-0175](../../../../docs/adr/0175-workers-deploy-themselves-after-the-host-deploys-main.md). 릴리스마다
`.github/workflows/cloudflare-apply.yml` 의 `workers` 작업이 `scripts/deploy/worker_autodeploy.py ci` 를 돌린다(환경
`cloudflare-prod`, 토큰은 환경 비밀 `PERFECTORY_CI_WORKERS_DEPLOY_TOKEN`). 무엇을 하는지는 그 스크립트 머리말이,
어떤 Worker 를 어떤 설정·스모크로 올리는지는 [`config/worker-deploys.contract.json`](../../config/worker-deploys.contract.json)
한 곳이 정한다. 목록에 없는 계정의 스크립트는 건드리지 않는다. 호스트의 자동 배포 유닛·토큰 파일·15분 엣지 탐침
타이머는 데이터 호스트와 함께 은퇴했다([루트 ADR-0659](../../../../docs/adr/0659-decisions-voided-by-the-host-retirement-and-the-removal-of-airflow-datahub-kafka-and-trino.md)).

서울 앞문 뒤의 Worker(`config/cdn-front-door.contract.json` 의 문)는 배포 스모크·capabilities·카나리 읽기를 **원점 이름**으로
한다 — CloudFront 가 버전 고정 헤더를 넘기지 않아 공개 이름으로는 캐시된 답을 받기 때문이다(루트 ADR-0461). 전달 경로
전체는 [전달 계층](../../../../docs/architecture/edge-delivery.md).

## 다시 올리기

실패한 Worker 는 작업을 실패시키고 다음 릴리스가 다시 시도한다. 기다리지 않으려면 `cloudflare-apply.yml` 을 수동 실행한다.
매일의 예약 실행은 Worker 를 올리지 않는다.

## 작업 로그 읽기

| 로그 줄 | 뜻 |
|---|---|
| `<id>: preview … uploaded <버전> (serving <옛 버전>)` → `moved to` → `passed its smoke` | 정상 진행 |
| `… does not keep what <옛> serves with (variable … is missing)` | 새 버전이 서빙 버전의 변수를 잃었다. 배포하지 않았다(아래) |
| `traffic is split across 2 versions` | 운영자의 카나리아가 진행 중이다. 끝난 뒤 다시 실행한다 |
| `<id>: … did not exist; created at <버전>` | 계약에 있는데 계정에 없던 Worker 를 `wrangler deploy` 로 만들었다(호스트명 포함, root ADR-0196) |
| `rolled back to <옛>` | 스모크가 실패해 그 대상을 옛 버전으로 되돌렸다 |
| `THE ROLLBACK OF … FAILED` | 되돌리기도 실패했다. 줄에 적힌 `wrangler versions deploy <옛>@100%` 를 손으로 한다 |

변수 비교가 실패했다면 마지막으로 업로드된 버전(카나리아가 남긴 것일 수 있다)과 지금 서빙 중인 버전의 변수가 다르다는
뜻이다. `wrangler versions view <id> --name <Worker>` 로 둘을 비교해 서빙 버전이 맞는 값을 갖고 있음을 확인한 뒤, 손으로
서빙 버전의 값으로 한 번 업로드·배포한다(`versions upload --var <이름>:<값>` → `versions deploy <새>@100%`).

## 엣지 탐침 (by-PNU 배포 스모크)

[루트 ADR-0327](../../../../docs/adr/0327-a-worker-deploy-and-a-quarter-hourly-probe-read-what-users-read-twice.md).
`scripts/ops/by-pnu-edge-probe.py` 가 사용자가 읽는 대로 GET 으로 두 번 읽는다: by-PNU Worker 가 서빙하는 레인마다
게이트 표본에서 404 가 아닌 첫 문서, 필지 엣지에서는 공매 문서가 이름한 첫 사진(내용해시 대조). 두 번째 읽기는 늘
엣지 사본(캐시 적중)이다 — 2026-10-29 캐시된 공매 사진이 모두 500 이었고 HEAD 확인은 통과했다. by-PNU Worker
배포마다 미리보기·운영 각각의 스모크로 돌고, 배포 사이에는 AWS 의 Lambda 가 15분마다 운영 호스트를 같은 스크립트로
읽는다(`infra/aws/edge-probe.tf`, 계약 `edge_probe`). 레인이 실패하면 경보 `perfectory-platform-edge-probe-<레인>`,
탐침이 두 번 연속 아무 레인도 못 읽으면 `perfectory-platform-edge-probe-silent` 가 Slack 으로 온다(바뀔 때만).
로그는 `/aws/lambda/perfectory-platform-edge-probe`.

| 로그 줄 | 뜻·첫 확인 |
|---|---|
| `FAILED … answered 500` | 엣지 사본에서 읽은 답이 깨졌다. `wrangler tail` 로 그 Worker 의 예외를 본다 |
| `answered content type …` / `not a JSON document` / `hash to …` | 다른 것을 서빙한다. 같은 URL 을 `curl -sD- -o /dev/null` 로 두 번 확인 |
| `none of the first 20 entries of its gate sample is served` | 표본 PNU 가 하나도 서빙되지 않는다: 레인 장애 또는 표본이 낡았다 |
| `… is not set, the lane is not cut over; skipped` | 그 레인의 표본이 없다. 실패가 아니다 |

## 손 배포

비상시에는 각 게이트웨이 README 의 배포 절차를 그대로 쓴다. 다음 릴리스는 입력이 바뀐 Worker 만 다시 올린다.
