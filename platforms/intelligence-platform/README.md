---
status: current
owner: intelligence-platform
doc_type: README
last_reviewed: 2026-12-23
---

# Intelligence Platform

문서에서 글자와 사실을 규칙으로 뽑는 작업과 AI 노드 설정이다.

```text
intelligence-platform/
├── jobs/document_text   산단 고시 첨부에서 쪽 글자와 사실을 뽑는 작업(Python)
├── infra/ai-node        AI 노드 설정(Ansible)
└── config/              위 둘이 읽는 계약
```

- 결과 표(`intelligence.document_*`)를 싣는 것은 Foundation 의 레인이다
  ([정의](../foundation-platform/datasets/intelligence/documents/dataset.definition.json)).
- AI 노드의 실제 이름과 주소는 커밋하지 않는다.

시험(표준 라이브러리만 쓴다):

```bash
cd platforms/intelligence-platform/jobs/document_text && python -m unittest discover -s tests
```
