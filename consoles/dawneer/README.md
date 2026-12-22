---
status: current
owner: dawneer
doc_type: README
last_reviewed: 2026-12-23
---

# 더니어 (Dawneer) — 직원 통합 콘솔

직원이 파이프라인·인사·데이터·승인을 다루는 화면이다.
더니어는 틀만 가진다: 데이터와 규칙은 각 플랫폼의 API 에 있고, 더니어는 그 API 를 부른다.

## 구조

```
consoles/dawneer/
├── server/   Rust 서버(BFF): Zitadel 로그인, 세션, 허용된 플랫폼 경로 중계
└── web/      화면: React·TypeScript. API 타입은 Foundation OpenAPI 문서에서 생성(`pnpm api:generate`), 어긋나면 `api:check` 실패
```

서버가 하는 일:

| 경로 | 하는 일 |
|---|---|
| `GET /auth/login` → `GET /auth/callback` | Zitadel 로그인(인가 코드 + PKCE + nonce, 기밀 클라이언트). 브라우저는 발급자 discovery 의 `authorization_endpoint` 로 바로 간다(AWS 에서 발급자는 공개 주소). ID 토큰의 서명(RS256, 발급자가 공개한 키)·발급자·대상(클라이언트 id, 그 밖엔 프로젝트 id 만)·만료·nonce·`at_hash` 를 `openidconnect` 4.1 이 확인해야 로그인된다. 토큰은 서버에만, 브라우저엔 `HttpOnly` 세션 쿠키. 로그인은 시작한 브라우저에 묶인다: `/auth/login` 이 10분짜리 `__Secure-dawneer_login`(`HttpOnly`·`SameSite=Lax`·`Path=/auth/callback`)을 주고 그 SHA-256 을 대기 중 로그인에 두며, 콜백은 같은 쿠키가 없으면 400(로그인 CSRF, 보안 감사 run-1 §5.1) |
| `POST /auth/logout` | 세션을 끝내고 Zitadel 로그아웃 주소(발급자의 `end_session_endpoint`)를 돌려준다 |
| `GET /api/session` | 누가 로그인했는지 + CSRF 값(토큰은 주지 않는다) |
| `/api/foundation/<경로>` | 허용 목록(`server/src/relay.rs`)에 있는 Foundation 경로만 세션의 토큰을 실어 넘긴다. 쓰기는 `x-dawneer-csrf` 필수 |
| `/api/data-catalog/<경로>`·`/api/listing/<경로>`·`/api/member/<경로>` | 같은 중계: 데이터 카탈로그, 매물 검토(API 엣지), 회원 서비스가 낸 약관 판 읽기(API 엣지, `GET consents/terms/versions` 하나 — 판은 저장소에서 쓰고 게시는 회원 서비스가 한다) |
| 그 밖 | 화면(`web/dist`) |

데이터 흐름 화면의 「서비스 점검」 탭은 서버가 매시 잰 한국→서비스 주소 경로(colo·p50·p95)와 주별 PR CI 시간을
보인다.

감사 기록:
플랫폼의 모든 변경(더니어 동작·PR·배포·호스트 명령·지도 편집)을 직원 계정별 한 표로 보이고, 코드에 든 설정은 더니어가 PR 로 제안한다. 단계별로 만드는 중이다.

## 어디서 도나

AWS 에서 돈다.
주소는 `https://console.perfectory.io` 하나이고 Cloudflare Access → Zitadel 순서로 들어온다. 둘 다 같은 직원 계정이고, 2차 인증은 켠 사람만 한다.

| 무엇 | 어디 |
|---|---|
| 이미지 | `Dockerfile`. CI 가 서명한 릴리스에 든다. 호스트는 빌드하지 않는다 |
| 컨테이너 | AWS 직원 작업(`platforms/foundation-platform/infra/aws/staff.tf`, 계약 `aws-platform.contract.json` 의 `staff`)의 `console`. 같은 작업의 foundation-api·identity-api 를 루프백으로 부르고, 같은 작업의 cloudflared 가 콘솔 터널에 붙는다. 데이터 호스트의 콘솔은 W130e 에 은퇴했다 |
| 켜지는 조건 | 계약 `staff.serving`(issuer 가 AWS 에서 답한 뒤) |
| 설정 | `DAWNEER_PUBLIC_BASE_URL`, `DAWNEER_ZITADEL_ISSUER_URL`, `DAWNEER_ZITADEL_PROJECT_ID`, `DAWNEER_ZITADEL_ORG_ID`(직원 조직, 로그인이 그 조직에서만 찾음), `DAWNEER_FOUNDATION_API_BASE_URL`, `DAWNEER_LISTING_API_BASE_URL`(매물 검토, API 엣지), `DAWNEER_BIND`, `DAWNEER_WEB_DIR`, 그리고 신원 설정(`infra/identity-zitadel` 의 결과 비밀)이 준 `OIDC_CLIENT_ID`·`OIDC_CLIENT_SECRET` |

처음 한 번의 설정(Zero Trust·Access·터널 토큰·Zitadel)은 소유자가 한 번 하는 일이다. 노트북 실행은
은퇴했다 — 노트북에 client secret 을 복사하지 않는다. 화면을 고칠 때는 `cd web && pnpm build` 뒤 `bff.rs` 의 가짜 issuer 로 시험한다.

## 콘솔이 안 열릴 때

컨테이너 안으로 들어가는 길(ECS Exec)은 꺼 두었다. 순서대로 한다.

1. **로그:** CloudWatch 로그 그룹 `/perfectory-platform/staff`. 새 작업이 뜨지 못했으면 ECS 서비스 `perfectory-platform-staff` 의 멈춘 작업에서 `stoppedReason` 을 읽는다.
2. **이전 판으로:** 새 작업이 건강해지지 못하면 ECS 가 스스로 앞 판으로 돌아간다. 뜨기는 했는데 고장이면 그 커밋을 `git revert` 해 main 에 올린다. 릴리스 빌드와 aws-apply 가 앞 상태로 되돌린다. 옛 aws-apply 실행을 다시 돌리지 않는다.
3. **다시 배포:** 코드는 그대로 두고 작업만 새로 띄운다: `aws ecs update-service --region ap-northeast-2 --cluster perfectory-platform --service perfectory-platform-staff --force-new-deployment`

## 검증

`cargo xtask verify dawneer` — fmt, clippy, 시험, 그리고 화면의 typecheck·test·build·api:check. 로그인 시험(`server/tests/bff.rs`)은 가짜 발급자와 가짜 Foundation 을
스스로 띄운다.
