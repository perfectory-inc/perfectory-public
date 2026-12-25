---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-12-25
---

# Foundation 정규화

건축물대장의 층·호실 표기를 정해진 규칙으로 읽어 층 번호·호 번호와 그 까닭으로 바꾸는 순수 규칙이다.
DB·HTTP·모델을 쓰지 않는다. 규칙이 못 정한 행은 `proposal_required` 와 까닭을 달고 그대로 둔다.

- 검증: `cargo test -p foundation-normalization-domain`
