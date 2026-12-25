---
status: current
owner: gongzzang
doc_type: README
last_reviewed: 2026-12-25
---

# 공짱 (Gongzzang)

산업용 부동산 정보 플랫폼 — 공장·창고·산업단지·지식산업센터 매물과 입지·규제 정보를
매수자(투자자·기업), 매도자, 공인중개사, 시행사에게 제공한다. 한국 시장 고정(한국어·KRW·KST),
반응형 웹 + PWA. 필지·건물·산단 카탈로그 데이터는 파운데이션이 공개한 계약으로만
소비한다 — 공공 API 직접 수집 금지.

## 책임 트리

```text
gongzzang/
├── apps/web/                 B2C 웹
├── packages/                 웹 공유 패키지
├── infra/                    로컬 Docker
└── contracts/                코드가 읽는 경계·연동 계약(JSON)
```

## 모노레포 내 위치

perfectory 모노레포의 `products/gongzzang` 영역이다. 모든 영역의 공통 규칙은 [루트 README](../../README.md)가 정본이다.

## 빠른 시작

```bash
pnpm install                  # Node·pnpm 버전: package.json engines ← tools/technology-versions.contract.json
cp apps/web/.env.local.example apps/web/.env.local

# 웹이 세션을 두는 DB (PostgreSQL). 표는 처음 뜰 때 packages/web-session/session.sql 과 apps/web/db/limits.sql 로 만들어진다.
cp infra/docker/.env.example infra/docker/.env
docker compose -f infra/docker/docker-compose.yml --env-file infra/docker/.env up -d

pnpm dev                      # apps/web `next dev`
```

매물·회원·카탈로그는 플랫폼 서비스에서 읽고 쓴다. 주소는 `apps/web/.env.local.example` 에 있다.

## 워크스페이스 구조

pnpm 워크스페이스는 저장소에 하나이고 잠금 파일도 하나다(정본 [`pnpm-workspace.yaml`](../../pnpm-workspace.yaml)). 이 영역의 것은 `apps/web`(Next.js)이고, 두 제품이 같이 쓰는 부품은 저장소의 [`packages/ui`](../../packages/ui/README.md) 다.

## 기술 구성 (요약)

Next.js + React + TypeScript · PostgreSQL(웹 세션) · Zitadel(OIDC) · Biome. 버전·전체 목록과 정본 지도는 [TECH.md](./TECH.md)가 정본이다.

## 진입점 (라우팅)

- [AGENTS.md](./AGENTS.md) — AI 에이전트 규칙 (소유 범위·규칙과 강제 장치·검증 명령)
- [CLAUDE.md](./CLAUDE.md) — Claude Code 한 줄 위임
- [TECH.md](./TECH.md) — 기술 구성 + 정본 지도
- [GLOSSARY.md](../../GLOSSARY.md) — 도메인 용어 (코드 식별자의 정본)

## 라이선스

[루트 LICENSE](../../LICENSE) — 모든 권리 보유(All Rights Reserved). 공개 열람은 사용·복제·배포 허가가
아니다.
