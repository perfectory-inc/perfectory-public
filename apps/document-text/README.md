---
status: current
owner: intelligence-platform
doc_type: README
last_reviewed: 2027-01-04
---

# 문서 읽기

산단 고시 첨부에서 쪽 글자와 사실을 규칙으로 뽑는 작업(Python)이다. 값은 `config/*.contract.json` 에 있고, Foundation 데이터를
직접 바꾸지 않는다. 읽은 것을 표에 싣는 것은 Foundation 의 레인이다
([정의](../../datasets/intelligence/documents/dataset.definition.json)).

시험(표준 라이브러리만 쓴다):

```bash
cd apps/document-text && python -m unittest discover -s tests
```
