---
status: current
owner: intelligence-platform
doc_type: README
last_reviewed: 2026-12-23
---

# Intelligence Platform

문서에서 글자와 사실을 뽑는 작업과, 그 작업이 부르는 로컬 모델 호스트의 설정이다.

```text
intelligence-platform/
├── jobs/document_text   산단 고시 첨부에서 쪽 글자와 사실을 뽑는 작업(Python)
├── jobs/model_runtime   모델 가중치 받기·확인, 런타임 견줌
├── infra/ai-node        AI 노드 설정(Ansible)
└── config/              위 셋이 읽는 계약과 예시 env
```

- 결과 표(`intelligence.document_*`)를 싣는 것은 Foundation 의 레인이다
  ([정의](../foundation-platform/datasets/intelligence/documents/dataset.definition.json)).
- 작업은 OpenAI 호환 주소(`MODEL_RUNTIME_BASE_URL`) 하나만 부른다. 엔진을 바꾸는 것은
  `config/model-runtime.contract.json` 의 `serving` 과 env 값이다. 로컬 모양은 `config/local-ollama.env.example`.
- 실제 모델 호스트의 이름과 주소는 커밋하지 않는다.

시험(표준 라이브러리만 쓴다):

```bash
cd platforms/intelligence-platform/jobs/document_text && python -m unittest discover -s tests
python -m unittest discover -s platforms/intelligence-platform/jobs/model_runtime/tests
```
