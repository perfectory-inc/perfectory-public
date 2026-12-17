---
status: current
owner: foundation-platform
doc_type: runbook
last_reviewed: 2026-12-17
---

# ai-server 메모리 예산

ai-server 에 남은 것은 인텔리전스다: 로컬 모델 런타임(`intelligence-model-runtime-ollama.service`)과 고시 첨부 작업 둘
(`foundation-intelligence-document-{text,fact}.service`)과 그 실패 알림(`foundation-unit-failed@.service`). 데이터 평면은 AWS 로 옮겨
은퇴했다(루트 ADR-0659). 규칙은 [루트 ADR-0455](../../../../docs/adr/0455-one-job-cannot-take-the-host-every-unit-declares-its-memory-and-batch-is-killed-first.md):
유닛마다 메모리를 선언하고, 배치가 먼저 죽는다.

## 어디에 적혀 있나

| 무엇 | 정본 |
|---|---|
| 유닛마다의 상한·등급·실측 | `definitions/platform.definition.json` 의 `artifacts` 아래 `tools/host-memory-budget.contract.json` → `systemd_units.unit_files`. 그 생성물(git 밖)은 `bash scripts/ci/generate-declared.sh` 가 만든다 |
| 유닛 파일의 `MemoryHigh=`·`MemoryMax=`·`OOMScoreAdjust=` | 위에서 `scripts/ci/unit_memory.py` 가 그린다. 손으로 고치지 않는다 |
| 작업이 띄우는 컨테이너의 상한 | 그 스크립트의 `docker run --memory`. 고시 첨부 이미지는 자기 계약(`platforms/intelligence-platform/config/document-extraction.contract.json` 의 `containers`)에서 읽는다 |
| 합계 검사 | [`scripts/guard/every-container-has-a-memory-cap.sh`](../../../../scripts/guard/every-container-has-a-memory-cap.sh) |

지금의 합계는 가드에게 묻는다.

```bash
PERFECTORY_MEMORY_BUDGET_VERBOSE=1 bash scripts/guard/every-container-has-a-memory-cap.sh
```

모델 런타임(24G)은 혼자 뜨지 않는다. 그것을 `Requires=` 하는 작업이 돌 때만 뜨고 같이 멈추며, 그 작업은 시작할 때 호스트에
그만큼 남아 있어야 승인된다(루트 ADR-0563, [모델 런타임 런북](./model-runtime.md)).
