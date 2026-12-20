---
status: current
owner: gongzzang-제품
doc_type: README
last_reviewed: 2026-11-05
---

# services/gongzzang-api

공짱 HTTP API 서버 (Axum). `app.rs`가 도메인 라우트와 상태 점검 라우트
(`/healthz` · `/readyz` · 운영 밖 전용 `/readyz/db`)를 조립하는 정본이다.

## 구조 (도메인 그룹 수준)

- `app.rs` — 라우터 조립의 정본 (모든 라우트를 등록하는 곳)
- `routes/` — 도메인별 처리기: `health`, `users`, `listings`, `admin_listings`, `bookmarks`,
  `notifications`, `auth_event`. 모듈 목록 정본은 `main.rs`의 `mod routes`.
- `http/` — 문제 상세 형식, 요청 식별자, 변경 문맥 등 HTTP 공통
- 인프라 모듈 — `startup`, `observability`,
  `backend_authorization`, `backend_rate_limit`,
  `traffic_auth_policy`
- `bin/` — `generate-traffic-auth-policy`(정책 산출물 5종 재생성; CI가 어긋남 검사)

## 로컬 실행

```bash
# products/gongzzang 루트에서 — .env의 DATABASE_URL 사용
bash scripts/sqlx-migrate.sh      # DB 생성 + 마이그레이션
cargo run -p gongzzang-api        # API_LISTEN_ADDR, 기본 0.0.0.0:8080
curl http://localhost:8080/healthz
```

## 시험

CI와 같은 명령은 모노레포 루트의 `cargo xtask verify gongzzang`이다(DB 없는 시험 묶음; 단계 정의 정본은
`tools/xtask`). DB가 필요한 저장소 통합 시험은 `cargo xtask integration gongzzang postgres`.

Docker 실행 틀(모노레포 루트): `bash scripts/verify/cargo-verify.sh products/gongzzang`

## 생성 산출물 경로

- **트래픽/인증 정책**: `cargo run -p gongzzang-api --bin generate-traffic-auth-policy` —
  정본 `contracts/traffic-auth-policy-registry.v1.json`에서 산출물 6종을 다시 만든다.
- **플랫폼 API → TS 타입**: `apps/web`의 `pnpm api:generate`가 플랫폼의 `generated/openapi/*.json`에서 만든다.
