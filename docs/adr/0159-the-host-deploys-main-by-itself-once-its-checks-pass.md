# ADR 0159: 서버는 검사를 통과한 main 을 스스로 받아 배포한다

- Status: Superseded by [ADR-0659](./0659-decisions-voided-by-the-host-retirement-and-the-removal-of-airflow-datahub-kafka-and-trino.md)(2026-12-17 호스트 은퇴); 이전 상태: Accepted
- Date: 2026-10-07
- Builds on: [ADR-0134](./0134-production-installs-only-canonical-main-and-keeps-artifacts-outside-the-release.md)(릴리스 인증),
  [ADR-0136](./0136-release-admission-reads-the-public-repository-identity-without-a-github-login.md)(공개 저장소 익명 읽기),
  [ADR-0122](./0122-airflow-starts-each-jobs-systemd-unit-and-waits-systemd-runs-it.md)(Airflow 는 유닛을 시작만 한다)

## Context

2026-10-07 까지 ai-server 배포는 사람이 했다. 절차(DAG 멈춤 → 작업 끝나기 기다림 → 제어 체크아웃 → 인증 빌드 →
FLOOR 설정 → 활성화·마이그레이션·타이머 → Airflow → 작업 한 번씩 → DAG 재개)는 저장소가 아니라 작업자 임시 폴더의
스크립트 사본에 있었고, 작업 목록도 그 사본에 손으로 적혀 있었다. 그날 하루에 병합 3번마다 작업자가 사본에 커밋을
채워 넣고 SSH 로 띄우고 끝나기를 지켜봤다(배포 1회 약 15분 + 기다림).

- 배포는 Airflow 자신도 다시 띄운다(`airflow-runtime.sh up -d`). Airflow 가 배포를 SSH 로 시작하고 기다리면
  ADR-0122 의 시작 명령은 연결이 끊길 때 그 유닛을 멈추므로, 배포가 자기 스케줄러를 재시작하는 순간 배포도 멈춘다.
- main 의 커밋은 머지 큐에서 필수 검사를 통과한 그 트리다. 그 커밋의 check run 은 공개 API 로 익명으로 읽힌다
  (2026-10-07 실측: f57c845b 의 check run 49개 모두 success).
- 사례: 대규모 운영의 배포 에이전트는 배포 대상 밖에서 돌고, 저장소의 원하는 상태를 스스로 가져와 맞춘다(pull 방식,
  Argo CD·Flux 의 GitOps). 사내망 서버는 밖에서 들어오는 연결 없이 이 방식으로 배포된다.

## Decision

1. **배포 절차는 저장소에 있다.** `platforms/foundation-platform/scripts/deploy/foundation-deploy.sh <sha>` 가 위
   절차 전체다. 멈추고 기다리고 재개하는 작업, 배포 뒤 한 번 돌리는 작업은 모두 `orchestration/jobs.v1.json` 에서
   읽는다(`enabled`, `systemd_service`, 새 칸 `started_once_after_deploy`, 각자의 `timeout_minutes`). 사람이 돌려도
   같은 스크립트다.
2. **서버가 스스로 배포한다.** `foundation-autodeploy.timer` 가 10분마다 root 로
   `foundation-autodeploy.sh` 를 돌린다. 그것은 main 의 머리를 익명으로 읽고, 서버가 이미 그 커밋이면 아무것도 하지
   않는다. 그 커밋의 check run(`release_checks.py`)이 모두 성공·건너뜀·중립이면 배포하고, 하나라도 진행 중이면 다음
   번에 다시 보고, 하나라도 실패면 그 커밋은 배포하지 않는다.
3. **배포는 지금 믿는 제어 체크아웃의 코드가 한다.** 배포할 커밋의 스크립트가 자기를 배포하지 않는다. 경로는 고정이고
   환경 변수로 바꿀 수 없다(ADR-0134 와 같은 이유).
4. **실패는 한 번 알리고 다시 하지 않는다.** 검사 실패로 거부했거나 배포가 실패한 커밋은 상태 폴더
   (`/var/lib/perfectory/autodeploy/{refused,failed}/<sha>`)에 남고, 그 한 번만 유닛이 실패해 기존 Slack 알림
   (`OnFailure`)이 간다. 넘어가는 길은 main 의 더 새 커밋이다. 배포 뒤 작업이 실패하면 DAG 는 멈춘 채로 둔다.
5. **켜고 끄기는 서버의 파일이다.** 서버가 배포자 계정을 `/etc/foundation-platform/release-deploy.conf`
   (`FOUNDATION_DEPLOYER=<계정>`)에 적은 뒤에만 릴리스의 `timers` 가 타이머를 켠다.
   `/etc/foundation-platform/autodeploy.off` 가 있으면 아무것도 하지 않는다.
6. **배포는 Airflow 작업이 아니다.** DB 백업처럼 서버의 systemd 타이머다(ADR-0118 §1). 유닛 시간 한도(17h)는
   기다림 5h + 빌드·마이그레이션 1h + 배포 뒤 작업 한도의 합보다 크고, 시험이 그 관계를 지킨다.

## Consequences

- 병합하면 서버가 10분 안에 알아채고 배포한다. 작업자가 배포 사본을 만들고 띄우고 지켜보는 일이 없어진다.
- main 에 병합하는 것이 곧 운영 배포 승인이다. 머지 큐와 필수 검사가 그 문이다.
- GitHub Actions 사용량은 늘지 않는다(배포는 서버에서 돈다). 비공개로 바꾸면 익명 읽기 두 곳(머리, check run)에
  읽기 토큰 하나가 필요하다(ADR-0136 의 후속).
- Cloudflare Worker 배포와 단계 배포 판정의 자동화는 이 다음이다. 단계 배포 판정은 양쪽 모두 처음 읽는 PNU 로
  비교하게 고친 뒤에 자동으로 돌린다(2026-10-07 건물 묶음 1% 단계의 불공정 비교).
- 출처: [Argo CD](https://argo-cd.readthedocs.io/en/stable/), [Flux](https://fluxcd.io/flux/concepts/),
  [GitHub check runs API](https://docs.github.com/en/rest/checks/runs#list-check-runs-for-a-git-reference).

---

2026-10-09: §2 의 배포 판정은 [ADR-0167](./0167-the-host-deploys-the-tree-the-merge-queue-passed.md) 이 고쳤다. 머지 큐 실행이 모두 통과한 커밋은 main 의 두 번째 검사를 기다리지 않고 배포한다.

2026-10-10: §4 마지막 문장(배포 뒤 작업이 실패하면 DAG 는 멈춘 채로 둔다)은 [ADR-0173](./0173-a-failed-post-deploy-run-does-not-pause-the-schedule.md) 이 바꿨다. 그 실패는 배포를 실패로 만들지 않고 DAG 를 다시 켜며, 유닛의 `OnFailure` 와 배포 로그 한 줄로 알린다.

2026-10-10: Consequences 의 "Cloudflare Worker 배포 … 의 자동화는 이 다음이다"는 [ADR-0175](./0175-workers-deploy-themselves-after-the-host-deploys-main.md) 가 했다. 서버가 main 을 배포한 뒤 소스가 바뀐 Worker 를 미리보기 → 운영 순서로 배포하고, 스모크가 실패하면 옛 버전으로 되돌린다. 단계 배포 판정의 자동화는 여전히 다음이다.

2026-10-12: §2 의 "10분마다"는 [ADR-0187](./0187-the-host-looks-for-main-every-minute-and-asks-the-checks-sparingly.md) 이 1분으로 바꿨다. 판정이 없는 커밋의 검사 결과는 5분에 한 번만 묻고, 통과 판정은 저장한다.

---

개정 2026-11-07: "운영자의 유닛이 돌면 배포 틱은 기다린다"는 [ADR-0441](./0441-a-deploy-never-waits-for-a-running-job-or-an-operators-run-each-keeps-the-release-it-started-with.md) 이 대체한다 — 운영자의 실행은 시작한 릴리스를 지키고, 배포는 릴리스가 작업을 잡을 때만 그것을 기다린다.

2026-12-02 (W101c, 코디네이터 결정): **릴리스는 더는 싣지 않는 것을 지운다.** 릴리스는 제가 싣는 유닛 파일(`.service`·`.timer`·
`.path`), 작업 서비스마다의 승인 드롭인, tmpfiles 파일을 설치만 했고 지우지는 않았다. 그래서 AWS 로 옮긴 작업들의 유닛이 호스트에
남았다(root ADR-0623 덧붙임 2026-12-02). 이제 `install_release_units` 끝에 `scripts/deploy/release_installed.py` 가 돈다
(`release-units.sh` 의 `prune_release_installed`):

- 릴리스가 설치한 것의 목록(매니페스트, root 의 것, 배포 단계 기록 옆 `release-installed.v1.json`)과 지금 릴리스가 싣는 것을 비교한다.
- 목록에 있는데 더는 싣지 않는 것을 지운다(유닛은 먼저 `disable --now`, 템플릿은 인스턴스가 없어 파일만). 그리고 지금 싣는 것을
  목록으로 쓴다.
- 목록이 아직 없는 첫 실행은 호스트에 있는 우리 파일 전부를 설치한 것으로 본다: `foundation-*` 유닛 파일, 그 `10-release-admission.conf`,
  `foundation-*.conf` tmpfiles.
- FLOOR 설정이 설치를 막은 FLOOR 유닛은 지우지 않는다. 50-* 인스턴스 드롭인은 원래대로 instance-limits.sh 가 지운다.
- 우리가 쓰지 않은 드롭인이 든 디렉터리는 남는다.

자동 배포 길 그대로 돌므로 호스트에서 사람이 할 일은 없다. 시험: `test_release_installed.py`.
