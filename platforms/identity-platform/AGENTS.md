# platforms/identity-platform

직원·서비스 신원의 인증과 정책 결정 API(`/identity/v1/*`)를 가진다. B2C 회원은 여기 것이 아니다(`foundation-member-api`).

## 검증

- `bash scripts/verify/cargo-verify.sh platforms/identity-platform` (루트에서, Docker 필요). CI 는 `cargo xtask verify identity`.

## 규칙

- 다른 영역은 인증 공급자(Zitadel)를 직접 보지 않고 이 영역의 공개 계약을 쓴다.
- DB 역할은 일마다 하나씩, 최소 권한이다(`platforms/foundation-platform/infra/aws-base/identity-bootstrap.sql`). 런타임 서비스에 admin 자격을 주지 않는다.
