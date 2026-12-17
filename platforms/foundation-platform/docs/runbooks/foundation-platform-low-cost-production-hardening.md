---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-10-02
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

## 프로세스 관리자 가드

운영을 주장하기 전 재시작·종료 동작이 명시된 프로세스 관리자를 사용한다.

- 실패 시 backoff를 두고 재시작한다. 빠른 무한 재시작 loop는 사용하지 않는다.
- startup timeout을 설정하고 `/readyz`가 `200`이 아니면 배포를 실패시킨다.
- process 종료 전에 in-flight 요청이 끝날 수 있도록 graceful stop timeout을 둔다.
- Git 밖에서 관리하는 environment file로 환경변수를 읽는다.
- log를 journald, Docker log 또는 보존되는 다른 sink로 보낸다.
- rollout note에 배포 commit SHA, container digest, environment file version을 기록한다.

## 릴리스 설치

릴리스는 `/opt/foundation-platform/releases/<git-sha>` 아래에 설치한다. 배포 진입점은
`/opt/foundation-platform/current`를 원자적으로 전환하고 이전 대상을 `previous`에 기록한다.

[root ADR-0134](../../../../docs/adr/0134-production-installs-only-canonical-main-and-keeps-artifacts-outside-the-release.md)에
따라 설치는 GitHub main에 병합된 커밋만 받는다. 배포기와 검증기는 관리자가 따로 둔 root 소유 제어
체크아웃 `/opt/perfectory-control/current`(모노레포 전체)에서 실행하며, 후보 압축파일 안의 코드를
관리자 권한으로 실행하지 않는다. 설치는 정본 main을 독립 fetch해 조상 여부와 압축파일의 모든 바이트를
대조하고, 압축파일을 풀지 않고 Git 객체에서 읽기 전용(`0444`/`0555`) 트리를 쓴다. 이어 같은 커밋의
publisher와 Spark JAR을 Buildx로 빌드해 `/opt/foundation-platform/artifacts/<sha>/`에 둔다(`build.json`이
파일별 sha256을 봉인). 운영자 설정은 `/opt/foundation-platform/config/<sha>/`에 둔다. 릴리스 안에는 어떤
파일도 추가하지 않는다 — 추가 파일·쓰기 가능·변조된 릴리스는 활성화·롤백·실행 전 검사에서 거부된다.

선행 조건(root의 자격증명 없는 공개 identity 조회와 HTTPS fetch — `gh` 불필요, ADR-0136 — 그리고 Docker Buildx), 기존 배치에서의 1회 전환, 비상 절차는
[lakehouse-compute-engines 런북의 "릴리스 인증 전환"](./lakehouse-compute-engines.md#릴리스-인증-전환-1회)이
정본이다. sudo는 아래 제어 경로 하나만 허용한다(`foundation-release.sh deployer-access <계정>`).

```bash
release_id="$(git rev-parse HEAD)"
# 릴리스는 platforms/foundation-platform 을 루트로 하는 트리다 — 모노레포 전체가 아니다.
# "${release_id}" 만 주면 모노레포 루트가 통째로 싸이고, 설치는 되고 활성화까지 된 다음에야
# 스키마 검증이 scripts/deploy/ 를 못 찾아 거부한다(2026-09-03 실측, exit 66). 그 시점에는
# 그 release id 가 잘못된 아카이브의 sha256 로 봉인되어 같은 id 로 다시 설치할 수 없다.
git archive --format=tar.gz --output="/tmp/foundation-${release_id}.tar.gz" \
  "${release_id}:platforms/foundation-platform"
sudo /opt/perfectory-control/current/platforms/foundation-platform/scripts/deploy/foundation-release.sh install \
    "${release_id}" "/tmp/foundation-${release_id}.tar.gz"
```

같은 릴리스 진입점은 변경 불가 소스 트리 밖에 레이크하우스 계산 상태를 준비한다.

- `/var/lib/foundation-platform/lakehouse`
- `/var/lib/foundation-platform/remote-lakehouse`

두 디렉터리는 설정된 레이크하우스 runtime UID/GID(기본 `185:185`)가 소유하고
`compose.lakehouse.yml`이 마운트한다. 릴리스는 `/opt/foundation-platform/releases/<git-sha>/target`
아래에 변경 가능한 Spark·레이크하우스 출력을 절대 쓰지 않는다.

롤백은 어느 릴리스도 변경하지 않고 심볼릭 링크만 전환한다. 전환 후 영향을 받는 서비스를 재시작하고
준비 상태 검사를 다시 실행한다.

```bash
sudo FOUNDATION_PLATFORM_RELEASE_ROOT=/opt/foundation-platform \
  FOUNDATION_PLATFORM_STATE_ROOT=/var/lib/foundation-platform \
  /opt/foundation-platform/current/scripts/deploy/foundation-release.sh rollback
readlink /opt/foundation-platform/current
```

## 알림은 슬랙에 닿는다

Alertmanager 의 `prelaunch-audit` 수신자는 슬랙 봇 토큰으로 `chat.postMessage` 에 보낸다
(웹훅 대신 토큰은 2026-09-03 소유자 결정). 토큰은 자격증명이므로 저장소에 없다 — 서버의 파일
하나가 정본이고, 없으면 Alertmanager 가 건강 검사에 실패하며 `foundation-api` 의 `depends_on` 이
다음 배포를 막는다. 받을 곳 없는 수신자가 조용히 여섯 주를 버린 사건이 이 결합의 근거다.

1. 슬랙 앱을 만들고 봇 토큰을 발급한다: api.slack.com/apps → Create New App →
   OAuth & Permissions 의 Bot Token Scopes 에 `chat:write` + `chat:write.public` →
   Install to Workspace → Bot User OAuth Token(`xoxb-…`) 복사. 대상 채널은
   `alertmanager.yml` 의 `channel` 값이다.
2. 서버에 파일로 둔다 (한 줄, 개행 하나):

```bash
sudo install -d -m 0750 -g docker /etc/foundation-platform/secrets
# 토큰은 셸 히스토리에 남지 않게 표준입력으로 넣는다.
sudo tee /etc/foundation-platform/secrets/alertmanager-slack-bot-token >/dev/null
sudo chmod 0640 /etc/foundation-platform/secrets/alertmanager-slack-bot-token
sudo chgrp docker /etc/foundation-platform/secrets/alertmanager-slack-bot-token
```

3. Alertmanager 를 다시 띄우고, **배달을 증명한다** — 설정이 실렸다는 것과 슬랙에 닿았다는
   것은 다른 주장이다:

```bash
cd /opt/foundation-platform/current
sudo scripts/deploy/foundation-runtime.sh up -d alertmanager
curl -sS -XPOST 127.0.0.1:19093/api/v2/alerts -H 'Content-Type: application/json' -d \
  '[{"labels":{"alertname":"slack-delivery-proof","service":"runbook","environment":"prod"},
     "annotations":{"summary":"배달 증명 시험 알림 — 이 메시지가 슬랙에 보이면 성공"}}]'
```

슬랙 채널에 메시지가 도착해야 완료다 — **이 확인은 생략할 수 없다.** 슬랙 Web API 는 채널
오타·토큰 회수 같은 논리 실패에도 HTTP 200 을 돌려주므로, Alertmanager 로그가 조용하다는 것은
배달의 증거가 아니다. 도착하지 않으면 토큰 파일과 `channel` 값을 먼저 의심한다.

공식 참고 문서:

- Cloudflare R2 Bucket Locks: https://developers.cloudflare.com/r2/buckets/bucket-locks/
- Cloudflare R2 lock API: https://developers.cloudflare.com/api/resources/r2/subresources/buckets/subresources/locks/
