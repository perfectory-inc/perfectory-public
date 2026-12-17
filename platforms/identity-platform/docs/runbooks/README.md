---
status: current
owner: identity-platform
doc_type: README
last_reviewed: 2026-11-05
---

# Identity 운영 런북

서비스 신원 발급·회전 절차를 둔다. 운영 신원(Zitadel·identity-api)은 AWS 에서 돌고 그 설정은 OpenTofu 가 맡는다
(`platforms/foundation-platform/infra/identity-zitadel`, 루트 ADR-0644).

- [Workload identity 발급·회전](./workload-identity-provisioning.md)

인증·인가 구조의 결정은 [Identity ADR](../adr/README.md), HTTP 계약은 `openapi/`가 소유한다.
