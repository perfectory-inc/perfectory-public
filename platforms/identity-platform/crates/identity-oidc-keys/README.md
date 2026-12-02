---
status: current
owner: identity-platform
doc_type: README
last_reviewed: 2026-12-02
---

# identity-oidc-keys

Identity 플랫폼의 bearer 검증기 둘(스태프 `staff-identity-infrastructure::zitadel`, 서비스
`service-identity-infrastructure::zitadel_service_token_verifier`)이 함께 쓰는 Zitadel 서명 키 하나입니다.
발견 문서(`/.well-known/openid-configuration`)의 `jwks_uri` 에서 키 묶음을 읽어 `jsonwebtoken` 의 `JwkSet`
으로 두고, `kid` 로 `DecodingKey::from_jwk` 를 돌려줍니다.

- 키 묶음은 `JWKS_CACHE_MAX_AGE` 동안 씁니다.
- 모르는 `kid` 는 마지막으로 받은 뒤 `UNKNOWN_KID_REFRESH_MIN_INTERVAL` 이 지나야 다시 받습니다. 아무 `kid` 나 붙인
  토큰이 요청마다 IdP 를 부르게 하지 못합니다.
- 동시에 온 요청은 받기 하나를 기다립니다.

두 값은 루트 계약 [`tools/token-verification.contract.json`](../../../../tools/token-verification.contract.json)
이 정하고, `scripts/guard/one-jwks-verifier.py` 가 이 파일의 상수와 계약을 맞춰 보고 다른 곳의 JWKS 받기를 거부합니다.
