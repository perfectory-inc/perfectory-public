---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-17
---

# Foundation Platform 저비용 운영 강화 런북

## 목적

이 런북은 foundation-platform의 저비용 운영 강화 기준선을 기록한다. M3.2 전환 완료 증거를
대체하지 않는다. 용량 주장을 추정치가 아니라 측정한 부하 테스트 산출물에 근거하게 하는 것이 목적이다.

## 복구 설계

Cloudflare R2는 S3 버킷 버전 관리를 제공하지 않는다. 따라서 Foundation Platform은 서로 다른 저장
계약에 서로 다른 복구 제어를 적용한다.

- 관리되는 레이크하우스 Bronze 접두사는 변경 불가 원자료 증거다. 저장소에 포함된
  `bronze-raw-30-days` Bucket Lock policy to the configured lakehouse bucket and read it back before
  allowing live collection writes.

공식 Cloudflare CLI로 설정된 레이크하우스 버킷에 저장소의 잠금 선언을 적용하고 즉시 확인한다.

```bash
CLOUDFLARE_ACCOUNT_ID=... CLOUDFLARE_API_TOKEN=... FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET=... \
  wrangler r2 bucket lock set "$FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET" \
  --file infra/cloudflare/foundation-platform-lakehouse-prod.bucket-lock.json --force
CLOUDFLARE_ACCOUNT_ID=... CLOUDFLARE_API_TOKEN=... FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET=... \
  wrangler r2 bucket lock list "$FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET"
```

## 기준 부하 명령

부하 시험은 AWS 서울에서 운영 점검 길로 돈다(root ADR-0649): perfectory-ops `prod-check` 를
`check=load-test`, `args={"scenario": "<이름>"}` 로 부른다. 시나리오·SLO·비용 상한은
`config/load-test.contract.json`, 스크립트는 `orchestration/load/read-paths.js` 다. 노트북에서는 부하를 내지 않는다.

## 초기 목표

- `/healthz`가 `200`을 반환한다.
- 부하 시작 전에 `/readyz`가 `200`을 반환한다.
- hot read p95가 500ms 미만이다.
- hot read p99가 1500ms 미만이다.
- 실패 요청률이 1% 미만이다.
- overload는 process 붕괴가 아니라 제한된 `429`·`503`·timeout 응답으로 열화되어야 한다.

## 용량 주장 형식

증거가 있을 때만 다음 형식으로 용량을 주장한다.

```text
instance type X, PostgreSQL 17 설정 Y, Valkey 8 설정 Z에서 foundation-platform이 D 기간 동안
N read RPS를 처리했고 p95 <= A ms, p99 <= B ms, error rate <= C%, restart 없음, OOM 없음,
DB saturation 없음이어야 한다.
```

## 필수 증거

- k6 summary JSON from `target/load`.
- 같은 시간 구간의 platform log
- 요청 수·error rate·latency·DB pressure·Valkey 상태·outbox 상태를 담은 `/metrics` scrape
- 배포 target 정보: host type, CPU, memory, PostgreSQL/Valkey limit, commit SHA

## ai-server 의 실패 알림은 슬랙에 닿는다

ai-server 에 남은 인텔리전스 유닛은 `OnFailure=foundation-unit-failed@%n.service` 로
`scripts/ops/notify-unit-failure.sh` 를 부르고, 그 스크립트가 슬랙 봇 토큰으로 `chat.postMessage` 에 보낸다
(웹훅 대신 토큰은 2026-09-03 소유자 결정). 토큰은 자격증명이므로 저장소에 없다 — 서버의 파일
`/etc/foundation-platform/secrets/alertmanager-slack-bot-token` 하나가 정본이다(이름은 은퇴한 Alertmanager 때의 것).
슬랙 Web API 는 채널 오타·토큰 회수 같은 논리 실패에도 HTTP 200 에 `"ok": false` 를 돌려주므로, 스크립트는 그것을 실패로 끝낸다.

공식 참고 문서:

- Cloudflare R2 Bucket Locks: https://developers.cloudflare.com/r2/buckets/bucket-locks/
- Cloudflare R2 lock API: https://developers.cloudflare.com/api/resources/r2/subresources/buckets/subresources/locks/
