---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-04
---

# 보안 권고 알림 (#alerts) — CI 경보 런북

[루트 ADR-0278](../../../../docs/adr/0278-security-advisories-reach-slack-through-the-existing-alertmanager.md)(2026-12-04 덧붙임, W123o)의
운영 절차다. main 의 열린 보안 알림은 GitHub Actions 가 매시 세고, 바뀔 때만 플랫폼의 알람 토픽에 한 번 알린다. AWS Chatbot 이
그것을 Slack `#alerts` 로 나른다. 서버 토큰도, 호스트 중계도 없다(2026-12-04 까지는 데이터 호스트의 service checks 가 읽어
foundation-api `/metrics`·Prometheus·Alertmanager 로 보냈다).

| 무엇 | 정본 |
| --- | --- |
| 읽기 (매시 23분) | `.github/workflows/security-alerts.yml` 의 `Open security alerts`, `scripts/ci/security_alerts.py` |
| 출처 | `dependabot`(열린 Dependabot 알림, 워크플로 토큰의 `vulnerability-alerts: read`), `code-scanning`(main 의 열린 코드 스캐닝 알림: CodeQL·OSV, `security-events: read`), `cargo-advisories`(매일·수동 `Cargo advisories` 가 `advisory` 주석으로 이름 댄 권고, [루트 ADR-0628](../../../../docs/adr/0628-a-run-that-decides-a-deploy-fails-only-on-the-advisories-its-change-brings-main-s-advisories-are-the-nightly-s-alert-and-the-weekly-lockfile-maintenance-s-fix.md)) |
| 판정 | 열린 것이 있으면 run 이 실패하고 `security-alert-count` 와 출처마다 `security-alert` 주석(예: `dependabot: high 19, medium 1`)을 남긴다. 공개 주석이라 개수만 말한다 |
| 알림 | `scripts/ci/ci_alert.py decide`(직전에 `#alerts` 가 들은 판정과 비교) → `alert` 잡(역할 `perfectory-ci-alarm`, 환경 `ci-alarm`) → 알람 토픽 |

## 알림이 왔을 때

메시지는 `:rotating_light: CI security-alerts.yml: red` 와 바뀐 줄(`new:`·`cleared:`)과 run 주소다.

| 줄 | 할 일 |
| --- | --- |
| `dependabot: …` | 저장소 Security 탭의 Dependabot 알림을 본다. 고치는 판은 Renovate PR 로 온다([루트 ADR-0271](../../../../docs/adr/0271-dependency-updates-arrive-as-renovate-pull-requests-and-main-keeps-one-advisory-issue.md)) |
| `code-scanning: …` | Security 탭의 Code scanning 을 본다(CodeQL 은 코드, `osv-scanner` 범주는 lockfile 의 권고). 고칠 판이 없는 권고는 [루트 ADR-0414](../../../../docs/adr/0414-the-osv-allow-list-is-osv-scanner-s-own-config-with-an-expiry.md) 의 만료 있는 허용 목록으로 |
| `cargo-advisories: N (…)` | 이름 댄 권고와 작업공간이다. 같은 길로 고치고, 고칠 판이 없으면 그 작업공간의 `deny.toml` `ignore` 에 만료와 이유를 단다 |
| `cargo-advisories: no verdict …` | `dependency-advisories.yml` 의 `Cargo advisories` 작업이 최근 세 run 동안 판정 전에 실패했다. 그 run 의 실패 단계를 고친다(2026-12-04: 자체 시험이 지운 단계를 시험해 매일 실패) |

GitHub 를 못 읽은 run 은 주석 없이 실패한다: 판정이 없고, 직전 판정이 그대로 선다. 같은 판정이 이어지면 다시 알리지 않는다.

## 확인

- 지금 무엇이 열렸나: Actions 의 `security-alerts` 가장 새 run 의 주석, 또는 `gh workflow run security-alerts.yml` 뒤 그 run.
- 전달이 되나: run 의 `Tell the alarm topic` 잡 로그에 `ci-alert: told the alarm topic:` 이 찍힌다.

## 옛 서버 토큰

데이터 호스트의 `/etc/foundation-platform/security-alerts.env`(Dependabot 읽기 전용 fine-grained 토큰)는 더 읽히지 않는다.
토큰을 만든 사람이 GitHub 의 Settings → Developer settings → Fine-grained tokens 에서 Revoke 하고, 호스트 관리자가 그 파일을 지운다.
