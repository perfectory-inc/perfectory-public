---
status: current
owner: gongzzang-제품
doc_type: README
last_reviewed: 2026-12-17
---

# 보안 인프라

트래픽·인증 엣지 정책의 생성 산출물을 둔다.

- `traffic-auth-edge-policy.generated.json`은 `docs/architecture/traffic-auth-policy-registry.v1.json`에서
  생성한, 제공자에 묶이지 않는 엣지 유입 투영이다.
- `aws-wafv2-edge-policy.generated.json`은 그 투영에서 나온 AWS WAFv2 규칙 목록이다.

생성 파일을 직접 수정하지 않는다. 레지스트리를 바꾼 뒤 다음 명령으로 다시 생성한다
(CI `policy` 잡 가 같은 명령으로 어긋남을 검사한다).
`cargo run -p gongzzang-api --bin generate-traffic-auth-policy`.

현재 상태: 이 규칙 목록을 읽어 WebACL 을 만드는 코드는 없다. Pulumi 프로그램은 지웠다
([ADR-0660](../../../../docs/adr/0660-gongzzang-pulumi-programs-are-removed.md)).
