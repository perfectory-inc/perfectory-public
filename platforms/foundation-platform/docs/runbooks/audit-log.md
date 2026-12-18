---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-17
---

# 감사 기록 (`audit.event`)

결정: 루트 ADR-0569, AWS 에서는 ADR-0642. 플랫폼의 모든 변경을 직원 계정을 열쇠로 한 해시 사슬 한 표에 남기고, 더니어 `#/audit` 가 보인다.
사슬은 2026-12-11 호스트에서 플랫폼 RDS 로 옮겨졌고(W130c), 가져오기와 증인은 Dagster 자산 둘이다(`orchestration/foundation_dagster/audit.py`).

## 무엇이 도는가

| 조각 | 위치 |
|---|---|
| 표 | 플랫폼 RDS 의 Foundation 데이터베이스 `audit.event`(사슬), `audit.digest`(증인), `audit.import_cursor`(원천 커서), `audit.source`(원천마다 쓰는 역할). 모두 덧붙이기만 한다 |
| 쓰는 문 | `audit.append`(원천은 `session_user` 로 제한)·`audit.advance_cursor`. 앱 역할에는 표의 INSERT·UPDATE·DELETE·TRUNCATE 가 없다 |
| 더니어 동작 | `catalog.operator_action` 의 트리거가 같은 트랜잭션에 요청·답을, API 가 커밋 뒤 스위치 결과를 쓴다 |
| 가져오기 | 자산 `audit/import`, 매일(`config/aws-platform.contract.json` 의 `audit.import.cron`, UTC). 발행기의 `import-audit-events` 가 쓴다 |
| 어휘 | `config/audit-events.contract.json` — 원천·동작·호스트 명령 허용 목록 |
| 화면·API | 더니어 `#/audit`, `GET /data-catalog/v1/audit/events`·`/export`·`/import-status`(권한 `foundation.operations:audit_read`) |

## 가져오기가 읽는 것

| 원천 | 읽는 것 |
|---|---|
| CloudTrail | 계약의 `audit.cloudtrail.regions` 마다 이벤트 기록(LookupEvents)의 쓰기 이벤트 중 사람과 CI 가 한 것. 지난 실행의 끝에서 `overlap_minutes` 앞부터(처음엔 90일) |
| GitHub | 워크플로 `audit-events` 가 감사 버킷의 `github_prefix` 아래에 쓴 병합 PR·aws-apply 실행 |

가져오기는 감사 작성자의 DB 비밀(Secrets Manager)로 `foundation_audit_importer` 로 로그인해 쓴다.
그 역할은 `audit.append` 가 허락한 원천만 받는다.

## 매시 digest 와 Rekor 증인

자산 `audit/digest`(매시, 계약의 `audit.digest.cron`, UTC)는 세 걸음이다.

| 걸음 | 하는 일 |
|---|---|
| `prepare-audit-digest` | `audit.make_digest()`: 지금 스냅샷이 보고 지난 digest 의 스냅샷이 보지 않은 줄의 digest 를 `audit.digest` 에 먼저 남긴다(트리거가 줄과 대조). 새 줄이 없으면 만들지 않는다. 증인이 아직 없는 digest 마다 글을 쓴다 |
| cosign 서명 | 고정 판 cosign 이 KMS 증인 키(`awskms:///<별칭>`, 키는 KMS 를 떠나지 않는다)로 오래된 것부터 서명해 공개 Rekor 에 올린다. 실패하면 거기서 멈추고 그 digest 는 다음 실행에 다시 올린다 |
| `record-audit-digest` | `audit.witness_digest(번호, 번들)`: 번들이 그 digest 의 해시에 대한 것일 때만 `audit.digest_witness` 에 남긴다 |

digest 를 올리기 전에 남기므로, 올리기가 실패해도 같은 범위에 digest 가 둘 생기지 않는다. 다시 서명하면 Rekor 항목은 새로
생기지만(서명이 매번 다르다) 같은 digest 해시를 증언하고, 표에는 처음 남긴 하나만 들어간다.

매주 첫 실행(월요일 00시대 UTC)은 `audit.verify_all()` 로 모든 digest 를 줄에서 다시 계산하고, 남긴 모든 번들을 선언된 키(KMS 키, 또는 `config/audit-witness-keys` 의 은퇴한 키)와 대조한다.
증인 있는 digest 가 두 시간 넘게 덮지 못한 줄이 있으면 가져오기 작업이 실패해 알린다(증인이 멈췄다는 뜻).

누구나 하는 대조: 공개 키(호스트가 증인한 digest 1–260 은 저장소의 `config/audit-witness-keys/host.pub`, AWS 의 digest 는
KMS 키 `alias/perfectory-platform-audit-witness`, `cosign verify-blob --key awskms:///<별칭>`)로
`cosign verify-blob --key host.pub --bundle <번들> <digest 글>`. digest 글은
`audit.digest_text(digest_no, from_snapshot, to_snapshot, row_count, rows_sha256, previous_digest_sha256)` 다(루트 ADR-0584 §2).

## 확인

Dagster 의 `audit/import`·`audit/digest` 실행 기록과 로그를 본다. 사슬에 직접 묻는 것은 읽기뿐이다.

```sql
SELECT DISTINCT ON (source) source, state, advanced_at FROM audit.import_cursor ORDER BY source, advanced_at DESC;
SELECT source, count(*), max(occurred_at) FROM audit.event GROUP BY source ORDER BY source;
SELECT * FROM audit.verify_all();  -- 아무 줄도 없어야 한다
```

## 실패하면

| 증상 | 뜻 | 할 일 |
|---|---|---|
| `role ... may not write audit source ...` | 가져오기가 남의 원천을 쓰려 했다 | 코드 결함이다. 원천 표(`audit.source`)·계약을 고치지 말고 코드를 고친다 |
| `the audit chain is broken in seq ...` | 그 범위의 줄이 사슬을 이루지 않는다(누가 트리거를 끄고 고쳤다) | 증인은 그 범위를 올리지 않았다. 고치지 말고 사고로 다룬다: 마지막 증인 digest 와 Rekor 항목이 원래 값이다 |
| `does not verify against Rekor with any declared key` | 남긴 digest 와 Rekor 항목이 다르다 | 사고로 다룬다. 사슬과 digest 를 고치지 않는다 |
| `rows have waited more than two hours for a witnessed digest` | 매시 증인이 멈췄다 | Dagster 의 `audit/digest` 실행 로그로 이유를 본다(Rekor 연결, KMS 서명) |
| `lock timeout` | 다른 쓰기가 사슬 잠금을 오래 잡았다 | 다음 실행이 이어 간다. 계속되면 오래 도는 트랜잭션을 찾는다 |

줄은 고치거나 지우지 않는다. 잘못 들어간 줄은 그 줄을 바로잡는 새 사건으로 남긴다.
