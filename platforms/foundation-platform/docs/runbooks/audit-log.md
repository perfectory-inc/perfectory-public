---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-10
---

# 감사 기록 (`audit.event`, `foundation-audit-import.service`)

결정: 루트 ADR-0569. 플랫폼의 모든 변경을 직원 계정을 열쇠로 한 해시 사슬 한 표에 남기고, 더니어 `#/audit` 가 보인다.

## 무엇이 도는가

| 조각 | 위치 |
|---|---|
| 표 | Foundation Postgres `audit.event`(사슬), `audit.digest`(증인), `audit.import_cursor`(원천 커서), `audit.source`(원천마다 쓰는 역할). 모두 덧붙이기만 한다 |
| 쓰는 문 | `audit.append`(원천은 `session_user` 로 제한)·`audit.advance_cursor`. 앱 역할에는 표의 INSERT·UPDATE·DELETE·TRUNCATE 가 없다 |
| 더니어 동작 | `catalog.operator_action` 의 트리거가 같은 트랜잭션에 요청·답을, API 가 커밋 뒤 스위치 결과를 쓴다 |
| 가져오기 | `foundation-outbox-publisher import-audit-events`, 작업 `audit_import`(`definitions/audit.definition.json`), 15분마다 |
| 어휘 | `config/audit-events.contract.json` — 원천·동작·호스트 명령 허용 목록 |
| 화면·API | 더니어 `#/audit`, `GET /data-catalog/v1/audit/events`·`/export`·`/import-status`(권한 `foundation.operations:audit_read`) |

## 가져오기가 읽는 것

| 원천 | 읽는 것 | 줄 하나 |
|---|---|---|
| `deploy` | `/var/lib/perfectory/autodeploy/{deployed,failed,refused}/` 전부(매번, 약 500개) | 상태 파일 하나, 그리고 그 배포가 담은 PR 마다 하나(`control-source.git` 의 first-parent 범위, 제목 끝의 `(#N)`) |
| `host_command` | journal `SYSLOG_IDENTIFIER=foundation-operator-start _UID=0`, 지난 커서 뒤 | 시작 요청 하나. 동작·대상·선언된 인자만 남기고 이유는 journal 에만 둔다 |
| `github`·`merge_queue`·`repo_settings` | GitHub App 이 생긴 뒤(ADR-0569 §8) | 지금은 `waiting_for_credential` |

가져오기는 호스트의 DB 자격(`recovery.env`)으로 연결한 뒤 `SET SESSION AUTHORIZATION foundation_audit_importer` 로 쓴다.
그 역할은 로그인하지 못하고, `audit.append` 가 그 역할에 허락한 원천만 받는다.

## 매시 digest 와 Rekor 증인

`foundation-audit-digest.service`(작업 `audit_digest`, 매시 5분)는 세 걸음이다.

| 걸음 | 누가 | 하는 일 |
|---|---|---|
| `audit-digest.sh prepare` | 서비스 사용자 | `audit.make_digest()`: 지금 스냅샷이 보고 지난 digest 의 스냅샷이 보지 않은 줄의 digest 를 `audit.digest` 에 먼저 남긴다(트리거가 줄과 대조). 새 줄이 없으면 만들지 않는다. 증인이 아직 없는 digest 마다 글을 `$RUNTIME_DIRECTORY/pending/<번호>.txt` 에 쓴다 |
| `audit-witness.sh`(컨트롤 checkout) | root | 증인 키(`/var/lib/perfectory/audit-witness/cosign.key`, 0600, 처음 한 번 만든다)와 고정 판 cosign 으로 오래된 것부터 서명해 공개 Rekor 에 올리고 `pending/<번호>.bundle.json` 을 받는다. 실패하면 거기서 멈추고 그 digest 는 다음 실행에 다시 올린다 |
| `audit-digest.sh record` | 서비스 사용자 | `audit.witness_digest(번호, 번들)`: 번들이 그 digest 의 해시에 대한 것일 때만 `audit.digest_witness` 에 남긴다(Rekor 위치는 번들에서 읽는다) |

digest 를 올리기 전에 남기므로, 올리기가 실패해도 같은 범위에 digest 가 둘 생기지 않는다. 다시 서명하면 Rekor 항목은 새로
생기지만(서명이 매번 다르다) 같은 digest 해시를 증언하고, 표에는 처음 남긴 하나만 들어간다.

월요일 00:05 KST 에는 `audit.verify_all()` 로 모든 digest 를 줄에서 다시 계산하고, 모든 번들을 Rekor 와 대조한다.
증인 있는 digest 가 두 시간 넘게 덮지 못한 줄이 있으면 가져오기 작업이 실패해 알린다(증인이 멈췄다는 뜻).

누구나 하는 대조: 공개 키(호스트가 증인한 digest 1–260 은 저장소의 `config/audit-witness-keys/host.pub`, AWS 의 digest 는
KMS 키 `alias/perfectory-platform-audit-witness`, `cosign verify-blob --key awskms:///<별칭>`)로
`cosign verify-blob --key host.pub --bundle <번들> <digest 글>`. digest 글은
`audit.digest_text(digest_no, from_snapshot, to_snapshot, row_count, rows_sha256, previous_digest_sha256)` 다(루트 ADR-0584 §2).

## 데이터베이스를 옮길 때 (루트 ADR-0584 2026-12-10 덧붙임)

사슬은 데이터베이스마다 한 시기(epoch)로 이어진다. 옮기는 쪽이 할 일:

1. 호스트의 쓰는 이(가져오기, foundation-api)를 멈춘다.
2. 마지막 쓰기 뒤 digest 를 한 번 더 만들고 증인에 올린다(`foundation-audit-digest.service`).
3. `pg_dump --data-only -n audit` 을 R2 에 만들기만으로 쓴다. 옮기기 전 해시: `SELECT audit.rows_sha256(ARRAY(SELECT e FROM audit.event e))`.
4. 새 데이터베이스의 `audit.event`·`audit.digest` 가 비었는지 본다. 한 트랜잭션에서 표 주인으로 `DISABLE TRIGGER USER` → COPY(`seq`·`txid` 그대로) →
   `setval` → `ENABLE TRIGGER USER` → `SELECT * FROM audit.record_move('<덤프 키>', '<덤프 SHA-256>'::bytea)` → 커밋.
5. `audit.record_move` 가 거부하면(증인 없는 줄, 증인 없는 digest, 시퀀스, `verify_all`) 커밋하지 않는다. 그 메시지가 할 일이다.

옮긴 뒤 첫 digest 는 `from_snapshot` 이 비어 있고 앞 digest 의 해시를 잇는다. `SELECT * FROM audit.verify_all()` 이 아무 줄도 내지 않아야 한다.

## 확인

```bash
# 원천마다 최신 커서(읽기만)
docker exec -i foundation-platform-runtime-postgres-1 sh -c 'psql -X -At -U "$POSTGRES_USER" -d foundation' <<'SQL'
SELECT DISTINCT ON (source) source, state, advanced_at FROM audit.import_cursor ORDER BY source, advanced_at DESC;
SELECT source, count(*), max(occurred_at) FROM audit.event GROUP BY source ORDER BY source;
SQL
journalctl -u foundation-audit-import.service --since -1h --no-pager | tail
```

## 실패하면

| 증상 | 뜻 | 할 일 |
|---|---|---|
| `the host command journal has a gap` | 지난 커서가 journal 에 없다(회전·재부팅). 그 사이 줄은 사슬에 없다 | 사슬에 `audit.import_gap` 이 남았다. 다음 실행은 journal 처음부터 다시 읽고, 이미 있는 줄은 건너뛴다. 사라진 기간을 사후 기록에 적는다 |
| `role ... may not write audit source ...` | 가져오기가 남의 원천을 쓰려 했다 | 코드 결함이다. 원천 표(`audit.source`)·계약을 고치지 말고 코드를 고친다 |
| `the audit chain is broken in seq ...` | 그 범위의 줄이 사슬을 이루지 않는다(누가 트리거를 끄고 고쳤다) | 증인은 그 범위를 올리지 않았다. 고치지 말고 사고로 다룬다: 마지막 증인 digest 와 Rekor 항목이 원래 값이다 |
| `does not verify against Rekor` | 남긴 digest 와 Rekor 항목이 다르다 | 사고로 다룬다. 사슬과 digest 를 고치지 않는다 |
| `rows have waited more than two hours for a witnessed digest` | 매시 증인이 멈췄다 | `journalctl -u foundation-audit-digest.service` 로 이유를 본다(Rekor 연결, cosign 받기) |
| `lock timeout` | 다른 쓰기가 사슬 잠금을 오래 잡았다 | 다음 실행이 이어 간다. 계속되면 오래 도는 트랜잭션을 찾는다 |

줄은 고치거나 지우지 않는다. 잘못 들어간 줄은 그 줄을 바로잡는 새 사건으로 남긴다.
