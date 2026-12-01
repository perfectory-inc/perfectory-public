# ADR 0628: 배포를 정하는 run 은 그 변경이 들여온 권고에서만 실패한다 — main 이 이미 가진 권고는 매일 run 이 알리고, 전이 의존성은 매주 lockfile 정비가 고친다

- Status: Accepted (사장 결정 2026-11-25 "보안 게이트는 대기업 표준: 그 PR 이 들여온 권고만", 코디네이터 2026-12-02 W117 Q3 "A, 매주")
- Date: 2026-12-02
- Supersedes: [ADR-0388](./0388-a-security-gate-refusal-alerts-from-the-first-run-that-sees-it-not-only-the-daily-one.md)
- 고치는 곳: [ADR-0414](./0414-the-osv-allow-list-is-osv-scanner-s-own-config-with-an-expiry.md) 2026-11-25 개정의 "main 의 판정(1·2·3항)은
  그대로다" — main 의 push 도 PR·머지 그룹처럼 판정한다. [ADR-0271](./0271-dependency-updates-arrive-as-renovate-pull-requests-and-main-keeps-one-advisory-issue.md) 의
  Renovate 설정(매주 lockfile 정비에 자기 한도).
- 그대로: 허용 목록과 만료(ADR-0414 1·2항), 매일 검사와 #alerts 경로(ADR-0271, ADR-0278), 배포 관문
  `scripts/deploy/release_checks.py`(ADR-0159·0167: 커밋의 check run 하나라도 실패하면 거부, `schedule`·`workflow_dispatch` run 은 보고라 세지 않는다).

## Context

**사고 (2026-11-29 ~ 12-01).** 권고는 커밋 없이 도착한다. 이미 main 이 잠근 판에 새 권고 일곱이 붙었다.

| 처음 본 main push | 권고 | lockfile |
|---|---|---|
| 2a8d86d8 (11-29 18:22Z, ec6cf85e 다음 커밋) | RUSTSEC-2026-0620 curve25519-dalek 5.0.0 (← ed25519-dalek 3.0.0 ← openidconnect 4.1.0) | `consoles/dawneer/Cargo.lock` |
| c7f1b0f4 (12-01 17:46Z) | GHSA-ghv9-86vm-4v8m cross-spawn 7.0.6, GHSA-qxr8-q827-836c glob 14.0.3 | gongzzang·게이트웨이 넷의 `pnpm-lock.yaml` |
| 6e73bd71·fd84baad (12-01) | 위에 더해 GHSA-37g9-w4hg-h9qr ws 8.21, GHSA-c859-jr93-m5j4·GHSA-cf2h-pxjq-68xw·GHSA-hqmv-qgp3-jx75 minimatch 11.0.3 | 같은 넷 |

main 의 push run 둘이 트리 전체를 판정했다: `monorepo-guard` 의 OSV 래칫(`cargo xtask ci osv-gate`)과, 영역 CI 의 `cargo-deny`
(그 영역이 변경 범위에 들 때 — dawneer 는 bcb1e5ba 부터). 둘 다 빨갛게 끝났고, 호스트 자동배포는 커밋의 check run 하나라도
실패하면 거부하므로 **ec6cf85e 뒤의 모든 main 커밋이 배포되지 않았다**(W109g 가 본 자동배포 일지: Dawneer Rust quality=failure,
required/dawneer=failure, required/repository=failure). 머지 큐는 같은 커밋들을 통과시켰다 — 큐는 ADR-0414 개정대로 변경이
들여온 권고만 본다.

**무엇이 main 을 빨갛게 두었나.** 2026-11-25 개정은 PR·머지 그룹만 "그 변경이 들여온 권고" 로 바꾸고 main 의 push 는 전체 판정으로
남겼다. push run 의 실패가 경보의 출처였기 때문이다(ADR-0388: main 의 가장 새 run, 이벤트 무관). 경보와 배포 관문이 한 run 에 묶여,
경보를 내려고 남긴 전체 판정이 배포를 막았다. 개정의 "main 에 이미 있는 권고는 어떤 PR 도 막지 않는다" 는 PR 만 말했고, 같은 권고가
push run 을 거쳐 배포를 막는 길은 말하지 않았다.

**왜 자동 고침 PR 이 오지 않았나.** 일곱 모두 전이 의존성이다. Renovate 문서(`osvVulnerabilityAlerts`)는 "OSV 기반 경보는 직접
의존성에만" 이라고 하고, 최소 릴리스 나이 문서는 "Renovate 는 전이 의존성을 관리하지 않는다 — 패키지 관리자와 `lockFileMaintenance` 에
맡긴다" 고 한다. 그 매주 lockfile 정비는 설정돼 있었지만(`before 9am on monday`) **한 번도 열리지 않았다**: 의존성 대시보드(#1532)에
"Awaiting Schedule" 로만 있고 PR 목록에 없다. 월요일 창마다 열린 Renovate PR 여섯(#1519, #1622, #1624, #1625, #1810, #1811 — 넷은 사람
검토를 기다리는 minor 초안)이 저장소 한도 `prConcurrentLimit: 6` 을 채웠다. Renovate 소스(`lib/workers/global/limits.ts` `calcLimit`,
2026-12-02 main, 최신 릴리스 45.10.0)는 가지의 한도를 그 가지 갱신들의 가장 낮은 값으로 정하고, 0 은 한도 없음이다.
`lib/workers/repository/updates/flatten.ts` 는 `lockFileMaintenance` 객체와 `packageRules` 를 그 갱신에 합친다.

## Decision

1. **배포를 정하는 run 은 그 변경이 들여온 권고에서만 실패한다.** 배포 관문이 세는 이벤트 — `pull_request`, `merge_group`, `push` — 는
   OSV-Scanner 자신의 PR 모드로 판정한다(`scripts/ci/osv-scan.sh`: 고정 이미지의 `osv-scanner` 가 base 와 head 를 스캔하고 `osv-reporter`
   가 head 가 더한 발생에서만 실패). push 의 base 는 `github.event.before`(직전 main)다. 오늘 공개된 권고는 커밋이 아니므로 배포를 막지 않는다.
2. **트리 전체 판정은 배포를 정하지 않는 run 만 한다.** `schedule`·`workflow_dispatch`(`release_checks.py` 의 `REPORT_EVENTS`)가
   `cargo xtask ci osv-gate` 로 허용 목록 밖의 모든 권고를 판정하고, `advisory` 주석이 #alerts 로 간다(ADR-0278). `dependency-advisories.yml`
   의 매일 `Cargo advisories`(RustSec 의 관리 중단·unsound·yank 까지)와 코드 스캐닝 SARIF 도 그대로다.
3. **영역 CI 의 `cargo-deny` 는 어느 이벤트에서도 권고를 보지 않는다.** `cargo xtask ci cargo-deny` 는 `check bans licenses sources` 만
   돌린다. cargo-deny 에는 변경이 들여온 권고와 main 에 있던 권고를 가르는 방법이 없으므로, 권고의 집은 둘이다: 변경의 것은 1항(RustSec 은
   OSV 에 있다), main 의 것은 2항의 매일 검사. 영역의 매일 run 도 큐와 같은 것을 본다.
4. **경보는 트리 전체를 본 run 만 읽는다.** 호스트의 `scripts/ops/service-checks.py` `ratchet()` 은 main 의 `schedule`·`workflow_dispatch`
   run 중 판정을 아는 가장 새 것을 main 의 노출로 본다. push·PR·머지 그룹 run 은 자기 변경만 봤으므로 묻지 않는다 — 초록 push 가 열린 권고를
   "고쳐짐" 으로 알리지 않는다. ADR-0388 의 PR·머지 그룹 증거 길(그 변경이 lockfile 을 안 건드렸을 때 main 의 것으로 셈)은 11-25 개정 뒤로
   늘 빈 답이었으므로 지운다. 고친 뒤 다음 매일 run 전에 경보를 닫으려면 `monorepo-guard`·`dependency-advisories` 를 손으로 한 번 돌린다.
5. **고침 PR: 직접 의존성은 Renovate 보안 PR, 전이 의존성은 매주 lockfile 정비.** `.github/renovate.json` 의 `lockFileMaintenance` 에
   `prConcurrentLimit: 0`·`branchConcurrentLimit: 0`·`prHourlyLimit: 0` 을 둔다(Renovate 의 updateType 범위 설정, 위 소스대로 그 가지만
   한도 없음). 일정은 그대로 매주(`before 9am on monday`), 자동 병합도 그대로다. 우리 고침 PR 생성기는 두지 않는다.
6. **급한 전이 권고는 그 주를 기다리지 않는다.** 매일 run 의 경보를 본 사람이 손으로 올린다: 대시보드(#1532)의 lock file maintenance 상자를
   눌러 지금 돌리거나, npm 은 실패한 매일 run 이 준비한 고침(`cargo xtask npm open-advisory-fix-pr <run-id>`, ADR-0158), Cargo 는
   `cargo update -p <crate> --precise <수정판>` 하나의 PR(#1817 이 그 꼴이다).

**가드** (ADR-0001: 막는 사고 = 위 2026-11-29 ~ 12-01 배포 정지). `scripts/ci/test_osv_scan_events.py` 가 `required/repository` 에서 래칫 바로
앞에 `osv-scan.sh` 를 다섯 이벤트로 돌리고(`docker`·`cargo` 는 대역), 배포 관문의 `REPORT_EVENTS` 에 든 이벤트만 전체 판정으로, 나머지는 모두
PR 모드로 가는지 본다. 이 결정 전의 스크립트에서는 `push: whole-tree (want pr-mode)` 로 실패하고, 뒤에서는 통과한다(2026-12-02, Linux
컨테이너에서 잼). xtask 의 `an_area_judges_bans_licenses_and_sources_never_advisories` 가 3항을, `orchestration/tests/test_service_checks.py`
의 `SecurityVerdictIsTheWholeTreeRun` 다섯이 4항(빨간 매일 run 뒤의 초록 push 는 권고를 닫지 않음, 수동 run 은 닫음, push 만 있으면 판정 없음,
래칫 전에 죽은 run, 시간당 예산)을 본다.

## Consequences

| | 전 | 후 |
|---|---|---|
| 이미 main 에 있는 판에 권고가 공개된 날의 배포 | 그 뒤 모든 main 커밋 거부(이번 2.5일) | 그대로 배포 |
| 그 권고의 첫 경보 | 다음 push run 또는 매일 run | 다음 매일 run(`monorepo-guard` 21:17Z, `dependency-advisories` 21:41Z) + 다음 매시 41분 점검; Dependabot 알림 출처는 그대로 |
| 전이 의존성의 고침 PR | 없음(사람) | 다음 월요일 lockfile 정비, 급하면 6항 |
| 영역 CI 의 cargo-deny | PR·큐: bans·licenses·sources / push·매일: 전부 | 모든 이벤트: bans·licenses·sources |

- **늦어진 경보.** ADR-0388 이 push run 으로 줄인 경보 지연(최악 약 25시간 → push 뒤 1시간)은 되돌아간다: 이미 main 에 있는 판의 새 권고는
  매일 run 까지 기다린다(최악 약 25시간). 사장의 2026-11-25 결정("main 에 이미 있는 권고는 매일 경보")이 받아들인 대가다. 변경이 들여온 권고는
  여전히 그 PR 에서 바로 실패한다.
- **매일 run 의 `required/repository` 는 권고가 열린 동안 빨갛다.** `main_health.py`(ADR-0554)는 그것을 main-red 로 세고, 같은 작업의 다음 push
  run 이 초록이면 지운다. 전에는 push run 도 빨개서 main-red 가 계속 켜져 있었으므로 늘지 않는다.
- **lockfile 정비는 이번이 처음 열린다.** 다음 창은 2026-12-07 월요일 09시 KST 전(12-06 15:00Z~24:00Z)이다. pnpm 12 두 문서 lockfile·
  `security-overrides` 가 렌더한 override 와 함께 Renovate 의 결과가 CI(잠금 신선도 가드 포함)를 통과하는지는 그 PR 이 처음 보여 준다.
  실패하면 그 PR 에서 고치고, 이 결정은 그대로다.
- **지운 것.** `tools/osv-gate.contract.json`(ADR-0568 의 유예 계약 — 읽던 판정기는 2026-11-25 #1719 에서 지워졌다), xtask 의 `change_base()`,
  호스트의 `changes_a_lockfile()`·PR 증거 목록 요청. 네 영역 워크플로와 foundation 의 cargo-deny 단계에서 `CHANGE_SCOPE_*` 환경.

## Rejected alternatives

| 대안 | 판정 |
|---|---|
| 배포 관문이 권고 작업·단계를 이름으로 빼고 센다 | 기각. 관문이 검사 이름을 아는 흩어진 손 규칙이다. cargo-deny 는 `Dawneer Rust quality` 작업 안의 한 단계라 작업으로 뺄 수도 없다. |
| push 의 전체 판정을 경고로만(실패하지 않게) | 기각. 실패할 수 없는 검사이고, 호스트는 실패한 작업의 주석만 읽는다. 경보는 이미 매일 run 이 낸다. |
| push 에서 OSV 를 아예 돌리지 않는다(큐가 같은 차이를 봤다, ADR-0313) | 기각. 큐를 거치지 않은 push(규칙 집합 변경·비상) 를 아무도 판정하지 않는다. PR 모드는 #1817 의 PR run 에서 10초였고(잰 값), 코드 길은 큐와 하나다. |
| 매일 lockfile 정비 | 기각(코디네이터 2026-12-02). 모든 lockfile 을 매일 흔들어 큐에 매일 전 영역 검증을 세운다. |
| 매일 run 이 준비한 고침을 GitHub App 토큰으로 PR 로 여는 우리 생성기 | 기각(코디네이터 2026-12-02, ADR-0158 B·C). 쓰기 토큰을 쥔 워크플로와 우리 코드다. Renovate 의 기본 기능이 같은 일을 매주 한다. |
| Dependabot 보안 갱신을 함께 켠다 | 기각. GitHub 의존성 그래프는 pnpm 12 두 문서 lockfile 을 읽지 못하고(ADR-0414 개정), 두 봇이 같은 lockfile 에 겨루는 PR 을 연다(ADR-0271 2항). |
