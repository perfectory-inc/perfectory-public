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
- PostgreSQL 복구는
  `FOUNDATION_PLATFORM_R2_POSTGRES_RECOVERY_BUCKET`. Do not Bucket Lock the whole pgBackRest repository because
  pgBackRest updates metadata such as `backup.info` and `archive.info`. Its controls are a dedicated
  bucket and credentials, client-side AES-256-CBC encryption, continuous WAL archiving, 35-day
  full-backup retention, and restore rehearsal.

공식 Cloudflare CLI로 설정된 레이크하우스 버킷에 저장소의 잠금 선언을 적용하고 즉시 확인한다.

```bash
CLOUDFLARE_ACCOUNT_ID=... CLOUDFLARE_API_TOKEN=... FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET=... \
  wrangler r2 bucket lock set "$FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET" \
  --file infra/cloudflare/foundation-platform-lakehouse-prod.bucket-lock.json --force
CLOUDFLARE_ACCOUNT_ID=... CLOUDFLARE_API_TOKEN=... FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET=... \
  wrangler r2 bucket lock list "$FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET"
```

완료된 백업 객체와 변경 가능한 저장소 메타데이터를 먼저 물리적으로 분리한 접두사로 옮기고
백업·만료 전체 테스트를 통과하기 전에는 pgBackRest 저장소에 잠금을 추가하지 않는다.

## 기준 부하 명령

API가 준비 상태를 보고한 뒤 읽기 경로 k6 smoke를 실행한다.

```bash
FOUNDATION_PLATFORM_API_URL=http://localhost:8080 \
FOUNDATION_PLATFORM_LOAD_DURATION=5m \
FOUNDATION_PLATFORM_LOAD_READ_RPS=20 \
FOUNDATION_PLATFORM_LOAD_HEALTH_RPS=5 \
k6 run --summary-export target/load/summary.json scripts/load/foundation-read-smoke.js
```

 k6 실행은 `target/load` 아래에 JSON 증거를 쓴다.

## 실행 없이 검증

k6가 설치되지 않은 환경에서는 부하를 실행하지 않고 스크립트만 검증한다.

```bash
k6 inspect scripts/load/foundation-read-smoke.js
```

스크립트 구문과 시나리오 해석만 확인하며 용량을 주장할 수 있는 검사는 아니다.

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

## PostgreSQL 백업 정책

복구 image는 `infra/postgres/Dockerfile.recovery`에 고정하고 pgBackRest 2.58.0을 사용한다.
`compose.recovery.yml`은 `archive_timeout=60s`로 synchronous WAL archive push를 켜고 application
host 밖 R2에 repository를 둔다.

- Full backup: 일요일 또는 유효한 full backup이 없을 때
- Differential backup: 이틀마다
- Schedule: local server 시각 매일 02:15, 최대 15분 random delay
- Retention: full backup은 35일 복구 가능, 필요한 WAL은 pgBackRest가 보존
- Encryption: Git 밖에 둔 passphrase를 사용하는 pgBackRest AES-256-CBC
- Access: credential은 전용 recovery bucket 범위여야 하며 lakehouse writer와 공유하지 않는다.
- RPO 목표: 최대 5분. 설정된 60초 archive timeout은 더 엄격하고 네트워크·알림 지연 여유가 있다.
- RTO 목표: 현재 배포 등급에서 최대 2시간
- Valkey는 폐기 가능한 cache/idempotency 상태이며 정본 데이터로 복구하지 않는다.

릴리스는 `/opt/foundation-platform/releases/<git-sha>` 아래에 설치한다. 배포 진입점은
`/opt/foundation-platform/current`를 원자적으로 전환하고 이전 대상을 `previous`에 기록한다.
변경 가능한 복구 증거는 변경 불가 릴리스 밖의 `/var/lib/foundation-platform/recovery`에 둔다.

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

`current`가 의도한 정확한 commit을 가리키고 `/etc/foundation-platform/recovery.env`가 mode
`0600`으로 존재한 뒤에만 scheduler를 설치한다. 해당 file에
`FOUNDATION_RECOVERY_EVIDENCE_DIR=/var/lib/foundation-platform/recovery`를 설정하거나 같은
systemd default를 사용한다.

```bash
sudo install -o root -g root -m 0644 \
  infra/systemd/foundation-postgres-backup.service \
  /etc/systemd/system/foundation-postgres-backup.service
sudo install -o root -g root -m 0644 \
  infra/systemd/foundation-postgres-backup.timer \
  /etc/systemd/system/foundation-postgres-backup.timer
sudo systemctl daemon-reload
sudo systemctl enable --now foundation-postgres-backup.timer
sudo systemctl start foundation-postgres-backup.service
systemctl show foundation-postgres-backup.timer -p ActiveState -p NextElapseUSecRealtime
journalctl -u foundation-postgres-backup.service --since today
```

timer를 운영 상태로 인정하기 전에 첫 서비스 실행이 성공적으로 끝나야 한다.

백업 자체 외에 호스트 timer 하나가 더 붙는다. 백업이 아예 돌지 않은 두 달(2026-07-26 → 10-02)이
아무에게도 알려지지 않았기 때문이다. 릴리스가 설치·활성화한다(scripts/deploy/foundation-release.sh(SSOT 19 에서 지움)).

| 유닛(timer) | 언제 | 하는 일 |
|---|---|---|
| `foundation-postgres-backup-freshness` | 6시간마다 | pgBackRest 저장소에서 가장 새 백업이 26시간보다 오래됐으면 실패한다. 라이브 DB 가 아니라 저장소를 읽기 전용 키로 읽으므로 Postgres 가 떠 있을 필요가 없다. 백업 유닛이 아예 돌지 않은 경우도 여기서 잡는다. |
| `foundation-postgres-restore-drill` | 매주 일요일 05:30 (일요일 전체 백업·신원 드릴 뒤) | 읽기 전용 키로 가장 새 백업 세트를 받고 보관된 WAL 을 끝까지 재생해 임시 볼륨에 복원한다(`--archive-mode=off`: 승격된 사본은 WAL 을 저장소에 밀지 않는다). 보관 끄고 TCP 없이 띄운 뒤 운영과 견준다: 서버 버전·표 수·적용된 마이그레이션이 같고, 운영 통계(`pg_stat_user_tables.n_live_tup`)가 행이 있다고 하는 표마다 사본에도 행이 있어야 한다. 운영 쪽은 통계만 읽고 표를 훑지 않는다. 시작 전 docker 루트에 세트 크기 + 1/5 이 남았는지 보고, 끝나면 볼륨을 지운다. 증거는 `/var/lib/foundation-platform/recovery/postgres-restore-drill.json`. 2026-10-14 손 복원 실측: 130.1GB·23분. |

실패하면 `foundation-unit-failed@` 가 알린다(루트 ADR-0300 K). 주간 복원 드릴은
`scripts/recovery/run-postgres-restore-drill.sh` 다. 아래 "복구 리허설"의 `postgres-restore-drill.sh` 는 빈 저장소
prefix 로 백업부터 만드는 합성 리허설이라, 운영 저장소에 타이머로 걸면 안 된다. 주간 드릴은 백업을 만들지 않는다
(`deploy_contract` 시험이 `foundation-backup`·`stanza-create`·쓰기 키를 거부한다).

주간 드릴은 세트 전체를 복원한다. 부분 처리 원칙의 선언된 예외다: 복원이 되는지는 전체 복원만 증명한다. 비용은 R2
Class B 읽기(무시할 만함, egress 무료)와 한 시간 안쪽의 `/data` 디스크 IO 다. 같은 디스크의 굽기가 그 동안 느려질 수 있다.

### 신원 DB 백업 (로그인에 필요한 두 DB)

로그인에는 DB 두 개가 필요하다. Zitadel(compose project `zitadel-platform` 의 `zitadel-db`)과 신원
플랫폼(`identity-platform-runtime` 의 `identity-db`: `identity.staff`, `staff_role`, `service_principal`,
`revoked_jti`)이다. 둘 다 WAL 보관이 없는 작은 DB 라 pgBackRest 를 쓰지 않는다. 대상 목록은
`scripts/recovery/identity-backup-lib.sh` 한 곳에 있다.

| 유닛(timer) | 언제 | 하는 일 |
|---|---|---|
| `foundation-identity-backup` | 매일 01:45 (foundation 백업 앞) | DB 마다 `pg_dump --format=custom` 을 복구 cipher pass 로 gpg 대칭 암호화(AES256, 무결성 검사 포함)한다. 복구 bucket `postgres/<zitadel\|identity>/<UTC 14자리>.dump.gpg` 로 흘려 보낸다(호스트 디스크에 쓰지 않음). 먼저 `.partial` 로 올리고 크기를 되읽은 뒤 제 이름으로 옮긴다. 실패하면 `.partial` 을 지운다. 35일(`repo1-retention-full`)보다 오래된 것은 지운다. 한 DB 가 실패해도 다른 DB 는 백업한다. |
| `foundation-identity-backup-freshness` | 6시간마다 | 두 DB 중 어느 하나라도 가장 새 덤프가 26시간보다 오래됐으면 실패한다. 백업 유닛이 아예 돌지 않은 경우도 여기서 잡는다. |
| `foundation-identity-restore-drill` | 매주 일요일 04:30 | 읽기 키로 가장 새 덤프를 받아 운영과 같은 이미지의 임시 컨테이너에 복원하고, 표 수와 증인 행 수를 운영과 견준다. 그다음 운영 Zitadel 의 이미지·설정·masterkey 로 복원 DB 위에 Zitadel 을 띄운다. 운영 토큰(`LoadCredential=` 로 받음)으로 `/auth/v1/users/me` 가 200 인지 본다. 모든 것은 바깥으로 길이 없는 internal 네트워크에서 돌고, 끝나면 지운다. |

세 유닛 모두 실패하면 `foundation-unit-failed@` 가 알린다. 복원 연습이 `/oauth/v2/keys` 만 보지 않는 이유가
있다. 공개 키는 틀린 masterkey 로도 돌아온다(2026-10-12 실측). 토큰은 masterkey 가 봉인한 암호화 키로
봉인돼 있어서, masterkey 가 틀리면 401(`decrypt access token`)이 난다.

복원에 필요한 것 셋 가운데 R2 덤프만 서버 밖에 있다.

> **위험 (보류된 TODO, 2026-10-12 사장 결정으로 나중에)**: 아래 두 열쇠는 지금 이 서버에만 있다. 서버를
> 잃으면 R2 의 백업은 남아도 foundation·신원 백업 전체를 읽을 수 없고, Zitadel 로그인도 되살릴 수 없다.
> 두 열쇠를 서버 밖에 한 벌씩 두기 전까지 이 위험은 열려 있다.

- **Zitadel masterkey**: `system.encryption_keys` 를 봉인한다. 이것이 없으면 덤프를 복원해도 로그인할 수
  없다. 서버의 원본은 `/etc/identity-platform/zitadel.env` 의 `ZITADEL_MASTERKEY` 이다.
- **복구 cipher pass**: 이것이 없으면 foundation 백업도 신원 덤프도 읽을 수 없다. 서버의 원본은
  `/etc/foundation-platform/recovery.env` 의 `FOUNDATION_RECOVERY_REPOSITORY_CIPHER_PASS` 이다.
- 서버 밖 보관 위치: 아직 없음(위의 위험). 정하면 이 줄에 위치를 이름만으로 적는다.
- 서버 밖 사본을 만들면, 서버 것과 같은지 sha256 앞 12자리로 견준다. 복원 연습 증거
  (`/var/lib/foundation-platform/recovery/identity-restore-drill.json` 의 `masterkey_sha256_prefix`)가
  서버 쪽 값이다. 둘 중 하나를 바꾸면 서버 밖 사본도 같은 날 바꾼다.

손으로 복원할 때(서버를 잃은 경우): 새 호스트에서 신원 플랫폼의 `bootstrap-identity.sql` 로 역할부터
만든다(덤프에는 역할이 없다). 그다음 덤프를 `gpg --decrypt` 하고 `pg_restore` 한다. Zitadel 은 같은 버전
이미지를 서버 밖의 masterkey 로 `start --masterkeyFromEnv` 한다.

손으로 연습을 돌릴 때는 recovery.env 를 읽은 셸에서 토큰 파일을 지정한다.

```bash
FOUNDATION_RECOVERY_EVIDENCE_DIR=/var/lib/foundation-platform/recovery \
ZITADEL_DRILL_TOKEN_FILE=/etc/identity-platform/secrets/zitadel-bootstrap-pat \
  scripts/recovery/identity-restore-drill.sh
```

롤백은 어느 릴리스도 변경하지 않고 심볼릭 링크만 전환한다. 전환 후 영향을 받는 서비스를 재시작하고
준비 상태 검사를 다시 실행한다.

```bash
sudo FOUNDATION_PLATFORM_RELEASE_ROOT=/opt/foundation-platform \
  FOUNDATION_PLATFORM_STATE_ROOT=/var/lib/foundation-platform \
  /opt/foundation-platform/current/scripts/deploy/foundation-release.sh rollback
readlink /opt/foundation-platform/current
```

## 운영 Compose 진입점

모든 운영 런타임 Compose 작업은 scripts/deploy/foundation-runtime.sh(SSOT 19 에서 지움)를 거쳐야 한다. 진입점은
항상 `docker-compose.yml`과 `compose.recovery.yml`을 합치므로 API·관측성 서비스를 시작해도 복구
설정 PostgreSQL 이미지가 로컬 개발 이미지로 바뀌거나 WAL 보관이 꺼지지 않는다.

```bash
cd /opt/foundation-platform/current
sudo scripts/deploy/foundation-runtime.sh up -d --build \
  postgres valkey foundation-api alertmanager prometheus
sudo scripts/deploy/foundation-runtime.sh ps
```

레이크하우스 서비스도 같은 복구 안전 wrapper를 사용하지만 별도 Compose 프로젝트로 실행한다. 계산을
API·데이터베이스 런타임과 독립적으로 운영하기 위해서다.

```bash
sudo env FOUNDATION_PLATFORM_COMPOSE_PROJECT=foundation-platform-compute \
  scripts/deploy/foundation-runtime.sh --profile lakehouse-query up -d trino
sudo env FOUNDATION_PLATFORM_COMPOSE_PROJECT=foundation-platform-compute \
  scripts/deploy/foundation-runtime.sh --profile lakehouse-batch up -d spark
```

제어된 API 장애 알림 리허설에도 같은 진입점을 사용한다.

```bash
sudo scripts/deploy/foundation-runtime.sh stop foundation-api
sudo scripts/deploy/foundation-runtime.sh up -d foundation-api
```

복구가 켜진 운영에서 루트 Compose 파일만 단독 호출하지 않는다. 루트 파일은 로컬 개발 계약이기도
해서 표준 PostGIS 이미지를 의도적으로 사용한다. pgBackRest, `archive_mode=on`, 외부 저장소 설정은
복구 overlay가 추가한다.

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

## 복구 리허설

전용 빈 repository prefix와 임시 암호화 passphrase로 격리 리허설을 실행한다.

```bash
run_id="$(date -u +%Y%m%d%H%M%S)"
FOUNDATION_RECOVERY_RUN_ID="${run_id}" \
FOUNDATION_RECOVERY_EVIDENCE_DIR="target/recovery/${run_id}" \
  scripts/recovery/postgres-restore-drill.sh
```

드릴은 정확한 bootstrap·migration·runtime-grant·finalize chain을 수행하고 전체 암호화 백업을
encrypted backup; writes a marker after the full backup; creates a named PostgreSQL restore point;
archives the WAL; restores into a new volume; promotes the restored database; reruns migrations; and
proves both application tables and the post-backup marker are readable.

## 증거 처리

모든 복구 리허설은 schema version, run identifier, 시작·종료 시각, 이름이 지정된 restore
point, migration 수, read/PITR 검증 결과와 최종 결과를 비공개 운영 증거 저장소에 기록해야
한다. 같은 run에 배포·rollback commit 식별자, container digest, timer 상태, backup 식별자,
RPO/RTO 시간, alert 전환, daemon 재시작 결과, bucket 접근 성공·실패 probe를 함께 보존한다.
이 값, 실제 resource binding, token 이름, account 식별자와 host inventory는 공개 소스
저장소에 커밋하지 않는다.

복구 게이트는 대상 환경의 비공개 증거가 다음을 모두 입증할 때만 완료다.

- `pgbackrest check`, full 또는 differential backup, WAL archival, 격리 volume 복원
- PITR 후 application read와 post-backup marker
- immutable release directory 밖에서 active/enabled scheduling과 성공 실행
- recovery credential이 전용 bucket만 접근하고 lakehouse bucket은 거부되는지
- 제어된 service·daemon 복구가 필요한 모든 health/readiness check를 반환하는지
- 관측한 RPO와 RTO가 선언한 목표 안에 있는지

공식 참고 문서:

- Cloudflare R2 Bucket Locks: https://developers.cloudflare.com/r2/buckets/bucket-locks/
- Cloudflare R2 lock API: https://developers.cloudflare.com/api/resources/r2/subresources/buckets/subresources/locks/
- pgBackRest user guide: https://pgbackrest.org/user-guide.html
