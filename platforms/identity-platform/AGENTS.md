# AGENTS.md — identity-platform

- 직원·서비스 신원의 인증과 정책 결정 API(`/identity/v1/*`)를 가진다. B2C 사용자 인증은 각 제품 몫이다.
- 다른 영역은 Zitadel을 직접 보지 않고 이 영역의 공개 계약을 쓰는 쪽으로 모은다.
- DB 역할은 최소 권한 7종이다(`infra/compose/bootstrap-identity.sql`). 런타임 서비스에 admin 자격을 주지 않는다.
- 검증: `bash scripts/verify/cargo-verify.sh platforms/identity-platform` (루트에서).
