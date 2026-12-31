# platforms/identity-platform

로그인 서버(Zitadel)의 앱·로그인 정책 설정과 운영 안내를 가진다. 실행하는 프로그램은 없다.

## 규칙

- Zitadel 은 콘솔이나 관리 API 로 손수 고치지 않는다. `config/` 를 고쳐 배포한다. 직원의 계정과 역할만은 더니어의 직원 화면에서 바꾼다.
- 직원 역할의 이름은 `config/member-applications.v1.json` 의 `roles` 가 정본이고, `foundation-api` 의 `roles.rs` 와 같아야 한다(시험이 견준다).
- DB 역할은 일마다 하나씩, 최소 권한이다(`platforms/foundation-platform/infra/aws-base/identity-bootstrap.sql`). 런타임 서비스에 admin 자격을 주지 않는다.
