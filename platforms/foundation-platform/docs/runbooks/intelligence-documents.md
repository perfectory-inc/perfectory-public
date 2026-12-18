---
status: current
owner: intelligence-platform
doc_type: runbook
last_reviewed: 2026-12-18
---

# 고시 첨부 텍스트·사실 작업 런북

루트 ADR-0477(문서 경계: foundation 이 문서와 place_id 를 넘기고, 인용 달린 사실을 intelligence 만 쓰는 표로 돌려받는다)과
ADR-0478(로컬 모델 런타임)의 작업이다. **지금은 돌지 않는다.** ai-server 의 호스트 작업 둘
(`intelligence_document_text`·`intelligence_document_fact`: 유닛·작업 스크립트·이미지 compose·패널 접기 규칙 Python)은
2026-11-20 부터 멈춰 있었고 한 번도 첫 run 을 하지 않은 채 2026-12-18 에 지웠다(SSOT 24). 표 네 개와
`gold.complex_document_facts` 는 계약만 있고(`contract_only`) 비어 있다.

## 남은 것

| 무엇 | 어디 |
|---|---|
| 추출기 판·쪽 기준·상한·컨테이너 메모리 | `platforms/intelligence-platform/config/document-extraction.contract.json` |
| 추출 코드(텍스트·OCR·사실) | `platforms/intelligence-platform/jobs/document_text` |
| 계획·쌓기 단계(퍼블리셔 안의 DuckDB) | `services/foundation-outbox-publisher/src/intelligence_documents_load.rs`, `crates/publisher/foundation-publisher-silver/src/intelligence_documents_stage.rs` |
| 표와 계보 | `definitions/intelligence-documents.definition.json` |

## 다시 켤 때

작업을 그대로 되살리지 않는다. 재설계 방향은 `docs/roadmap/production-readiness.md` 의 산단 고시 문서 추출 줄이다:
공식 구조화 원천(ILIS 등)을 먼저 쓰고 문서는 빈 곳만, 변경 고시의 부분 개정 처리, 손 표본 관문 대신 매칭과 같은 측정 정확도
표시. 옛 작업 스크립트·유닛·접기 규칙은 git 의 삭제 커밋에 있다. 실행 자리는 AWS 레인이다(호스트 작업은 은퇴, 루트 ADR-0659).
