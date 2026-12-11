---
status: current
owner: identity-platform
doc_type: runbook
last_reviewed: 2026-12-11
---

# 직원 콘솔(더니어) 로그인 준비

2026-12-10 부터 더니어와 신원은 AWS 에서 돈다(W130). 데이터 호스트의 Zitadel·신원 API·콘솔은 W130e 에 은퇴했다.

| 무엇 | 어디 |
|---|---|
| 콘솔 | `https://console.perfectory.io` — AWS 직원 작업(`platforms/foundation-platform/infra/aws/staff.tf`)이 콘솔 터널에 붙는다 |
| 로그인 | `https://id.perfectory.io` 의 Zitadel(루트 ADR-0644). Cloudflare Access 도 이 Zitadel 로 들어온다 |
| 앱·로그인 정책 | `config/staff-console-applications.v1.json`·`config/staff-login-policy.v1.json` 을 신원 설정 작업(`platforms/foundation-platform/infra/identity-zitadel`)이 적용한다. 사람이 콘솔에서 고치지 않는다 |
| 첫 직원 | 사장 한 명. 신원 원장을 덤프·복원으로 옮기며 AWS Zitadel 의 사장 계정에 다시 이었다(소유자 D2, ADR-0644 2026-12-09 덧붙임) |

## 역할 주기

그 뒤의 직원은 `MASTER_ADMIN` 이 `POST /identity/v1/staff/{staff_id}/roles` 로 역할을 준다
(`LINEAGE_STEWARD` 검토, `LINEAGE_ADJUDICATOR` 검토 + 승인, `JOB_OPERATOR` 예약 작업 멈춤·재개·한 번 돌리기·중지 —
Foundation 루트 ADR-0282; 처음에는 아무에게도 주지 않아 `MASTER_ADMIN` 인 사장만 쓴다).

## 확인

더니어에 로그인해서 필지 검토 목록이 열리면 끝이다. 401 이면 토큰(발급자·audience·`principal_kind`), 403 이면 역할을 본다.
