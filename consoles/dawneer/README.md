---
status: current
owner: dawneer
doc_type: README
last_reviewed: 2026-12-26
---

# 더니어 (Dawneer) — 직원 통합 콘솔

직원이 파이프라인·인사·데이터·승인을 다루는 화면이다.
더니어는 틀만 가진다: 데이터와 규칙은 각 플랫폼의 API 에 있고, 더니어는 그 API 를 부른다.

## 구조

`web/` 하나가 화면과 서버를 다 가진 Next.js 앱이다.

| 경로 | 가진 것 |
|---|---|
| `web/src/app` | 주소마다 한 파일: 화면의 주소, 로그인(`auth/`), 중계(`api/`) |
| `web/src/screens` · `web/src/components` | 화면 |
| `web/src/parts` | 공통 부품(`packages/ui`)에 없는 콘솔만의 틀. 날것의 태그와 CSS 는 여기에만 둔다 |
| `web/src/api` | 이 서버 자신에게 묻는 것: 누가 로그인했나, 로그아웃 |
| `web/src/lib` | 화면이 함께 쓰는 말과 셈. 플랫폼 API 는 `packages/platform` 이 OpenAPI 문서에서 만든 부름으로 부른다 |
| `web/src/testing` | 화면 시험이 함께 쓰는 답하기(`serves`)와 보이기(`shows`) |
| `web/src/server` | 서버에서만 도는 것: 설정, 로그인과 세션, 중계 |

서버가 답하는 주소:

| 주소 | 하는 일 |
|---|---|
| `GET /auth/login` → `GET /auth/callback` | Zitadel 로그인. 무엇을 확인하는지는 공짱 웹과 같이 쓰는 `packages/web-session` 에 있다. 토큰은 서버에만 두고 브라우저에는 세션 쿠키만 준다 |
| `POST /auth/logout` | 세션을 끝내고 Zitadel 로그아웃 주소를 돌려준다 |
| `GET /api/session` | 누가 로그인했는지, 가진 역할(메뉴가 이것으로 정해진다), CSRF 값. 토큰은 주지 않는다 |
| `/api/platform/<경로>` | 플랫폼의 OpenAPI 문서가 직원이나 모두에게 연 것만(`packages/platform/generate.mjs`) 세션의 토큰을 실어 그 서비스에 넘긴다. 쓰기는 `x-csrf` 가 있어야 한다. 요청마다 Zitadel 에 토큰이 아직 살아 있는지 물으므로, 꺼진 직원은 다음 요청부터 막힌다 |

## 어디서 도나

주소는 `https://console.perfectory.io` 하나이고 Cloudflare Access → Zitadel(비밀번호. 2단계와 패스키는 원하는 직원만) 순서로 들어온다.

로그인은 12시간 이어진다. 쓰든 안 쓰든 그때 끊기고, 다시 들어올 때 Zitadel 이 비밀번호를 새로 묻는다.
로그인·로그아웃과 회원·매물·신고를 본 일은 직원, 때, 접속한 주소와 함께 감사 기록에 남는다. 주소는 Cloudflare 가 적은 `cf-connecting-ip` 만 믿는다.

| 무엇 | 어디 |
|---|---|
| 이미지 | `Dockerfile`(짓는 자리는 저장소 맨 위: 화면이 `packages/` 와 맨 위 잠금 파일을 읽는다). CI 가 서명한 릴리스에 든다 |
| 컨테이너 | AWS 직원 작업(`platforms/foundation-platform/infra/aws/staff.tf`)의 `console`. 같은 작업의 foundation-api 를 루프백으로 부르고, 같은 작업의 cloudflared 가 콘솔 터널에 붙는다 |
| 설정 | `web/src/server/settings.ts` 에 이름과 뜻이 있다. 빠진 것이 있거나 세션 표를 못 열면 그 이름을 적고 멈춘다 |
| 세션 표 | `packages/web-session/session.sql`. 배포 앞의 `database_bootstrap` 작업이 `dawneer_session` 로그인의 스키마에 만든다 |

## 검증

`web/` 에서 `pnpm lint`, `pnpm typecheck`, `pnpm test`, `pnpm build`. 만들어지는 타입과 부름은 저마다 먼저 만든다(`pnpm platform`).

로그인·세션·중계의 시험(`web/src/server/server.test.ts`)은 가짜 발급자와 서비스를 스스로 띄우고 Postgres 만 바란다. CI 는 늘 돌리고, 손으로는 `DATABASE_URL` 을 줄 때만 돈다.

```sh
docker run -d --name dawneer-test-db -e POSTGRES_HOST_AUTH_METHOD=trust -p 127.0.0.1:55440:5432 postgres:17-alpine
DATABASE_URL=postgres://postgres@127.0.0.1:55440/postgres pnpm test
docker rm -fv dawneer-test-db
```

이미지로 도는 흐름(직원을 들이고, 권한을 바꾸고, 내보내면 곧바로 막히는 것)은 `e2e/staff.spec.ts` 가 본다.
