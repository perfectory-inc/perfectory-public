---
status: current
owner: intelligence-platform
doc_type: README
last_reviewed: 2026-12-23
---

# AI 노드

AI 노드에 무엇이 깔리고 무엇을 건드리지 않는가다. Systems Manager 가 main 의 커밋에서 `site.yml`(Ansible)을 하루 한 번, 그리고
이 폴더가 바뀐 배포 때 돌린다. 값은 `ai-node.contract.json` 하나에 있다.

- 노드의 역할과, 이 폴더를 읽는 문서는 [infra/aws-ci-root](../aws-ci-root/ai-node.tf)에 있고 사람의 로그인으로만 적용된다.
  그래서 이 폴더의 자리를 바꾸는 배포는 그 적용과 같은 날에 나간다.
- AI 노드의 실제 이름과 주소는 커밋하지 않는다.
