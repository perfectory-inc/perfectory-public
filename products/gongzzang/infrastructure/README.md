---
status: current
owner: gongzzang-제품
doc_type: README
last_reviewed: 2026-12-17
---

# infrastructure/

공짱의 로컬 개발 스택과 엣지 정책 생성물을 둔다. 클라우드 자원을 만드는 코드는 여기 없다
([ADR-0660](../../../docs/adr/0660-gongzzang-pulumi-programs-are-removed.md)).

- `docker/` — 로컬 개발용 Docker Compose([docker/README.md](docker/README.md)).
- `security/` — 트래픽·인증 정책 레지스트리에서 생성한 엣지 정책([security/README.md](security/README.md)).
