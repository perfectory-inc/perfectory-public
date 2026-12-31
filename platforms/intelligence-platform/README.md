---
status: current
owner: intelligence-platform
doc_type: README
last_reviewed: 2026-12-31
---

# Intelligence Platform

문서를 읽는 작업과 AI 노드 설정이다.

```text
intelligence-platform/
├── jobs/document_text   산업단지 고시의 표와 쪽, 경매·공매 서류의 쪽을 읽는 작업(Python)
├── infra/ai-node        AI 노드 설정(Ansible)
└── config/              문서를 읽는 Foundation 의 레인과 AI 노드가 읽는 계약
```

- 읽은 것을 표에 싣는 것은 Foundation 의 레인이다
  ([정의](../foundation-platform/datasets/intelligence/documents/dataset.definition.json)).
- AI 노드의 실제 이름과 주소는 커밋하지 않는다.

시험(표준 라이브러리만 쓴다):

```bash
cd platforms/intelligence-platform/jobs/document_text && python -m unittest discover -s tests
```
