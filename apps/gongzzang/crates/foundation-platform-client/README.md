---
status: current
owner: gongzzang-제품
doc_type: README
last_reviewed: 2026-11-11
---

# foundation-platform-client

공짱이 Foundation 의 공개 HTTP 계약을 쓰는 클라이언트입니다. 공공데이터
제공기관을 직접 호출하지 않습니다. 주소 검증, Zitadel 작업 신원 인증, 회원 API 클라이언트(`MemberApiClient`, 호출은
`circuit-breaker` 를 거침), 매물·신청·소속·서류를 그대로 넘기는 클라이언트(`PlatformApiClient`, 회원 토큰 그대로 한 번만 보냄)를 제공합니다.

- 검증: `cargo test -p foundation-platform-client`
