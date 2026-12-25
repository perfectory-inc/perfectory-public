# ARCHITECTURE.md

산업용 부동산 제품(공짱)과 그것이 기대는 수평 플랫폼을 한 저장소에 둔다. 플랫폼은 공공데이터를 모아 필지·건물·산단의
정본을 만들고 내보내며, 제품과 콘솔은 그 공개 계약만 읽는다.

## 영역

```text
crates/ · apps/foundation-* · apps/edge/ · orchestration/ · datasets/ · infra/
                            플랫폼(Foundation): 공공데이터 수집, 레이크하우스, 카탈로그·데이터·매물·회원 API, 지도·by-PNU 서빙
apps/identity/              직원·서비스 신원의 인증과 정책 결정 (/identity/v1)
apps/document-text/ · infra/ai-node/   문서에서 글자·사실을 뽑는 작업과 AI 노드 설정
apps/gongzzang/             B2C 제품: 웹과 그 뒤의 API (web, services/gongzzang-api)
apps/dawneer/               직원 콘솔: 파이프라인·데이터·승인·감사 화면
scripts/ · tools/ · .github/   검증·가드·생성기·CI·버전 핀
```

영역 사이에는 공개 HTTP 계약(각 영역 `generated/openapi/*.json`, 서비스가 utoipa 로 낸다)과 이벤트(outbox)만 있다.
다른 영역의 DB 를 읽거나 Cargo path 로 의존하는 길은 없다.

## 데이터의 길 (Foundation)

```text
공공 API·파일 ──수집──▶ Bronze (R2, 원자료 그대로, 추가만)
                          │
                          ▼  DuckDB (Rust 발행기 안)
                     Silver · Gold (Iceberg 표, R2, Lakekeeper REST 카탈로그)
                          │
          ┌───────────────┼──────────────────────┐
          ▼               ▼                      ▼
   by-PNU 묶음·타일    PostgreSQL (다시 만듦)   ODCS 데이터 계약
   (R2 + 엣지 Worker)  카탈로그·데이터 API      (생성물)
```

- **실행**: 수집·변환 레인은 Dagster 자산이다(`orchestration/foundation_dagster`). 레인마다 Rust 발행기
  (`apps/foundation-outbox-publisher`)의 명령 하나를 돌린다. 레인 목록과 실행 설정은
  `config/aws-platform.contract.json`, 데이터셋과 그 사이의 간선은 `datasets/<층>/<이름>/dataset.definition.json` 과 `jobs/*.definition.json` 이 정본이고,
  파이프라인 그래프·작업 목록은 거기서 생성된다.
- **바뀐 것만**: 레인의 코드 판(Dagster `code_version`)은 그 레인이 실제로 읽는 코드와 계약의 내용으로 정해진다.
  경로나 줄 배치가 바뀌어도 판은 같다. 판이 바뀐 레인과 입력이 바뀐 파티션만 다시 돈다.
- **장소 신원**: PNU 가 들어오는 원천은 모두 장소 해석기를 지나 그날의 법정동 코드로 맞춰지고, 원천끼리는 장소 ID 로만
  잇는다([GLOSSARY.md](./GLOSSARY.md) "토지·장소").
- **서빙**: 화면이 읽는 필지 문서와 지도 타일은 미리 구워 R2 에 두고, Cloudflare Worker
  (`apps/edge/foundation-*-gateway`)가 엣지에서 낸다. 판 전환은 매니페스트 포인터 하나를 옮기는 일이다.
- **계약**: Rust 레이크하우스 계약(`crates/lakehouse-*`)이 표 모양의 정본이다. ODCS 계약·스키마 레지스트리
  (`contracts/`)·OpenAPI 는 그것에서 생성되거나 그것과 대조된다.

## 제품과 콘솔

- 공짱 웹(Next.js)은 공짱 API 와 플랫폼의 공개 API·엣지 경로만 부른다. 매물의 등록·검수·노출과 검색·필터·지도 표시는
  플랫폼 `/v1/listings` 가, 회원·관심 매물·알림은 회원 API 가 가진다.
- 더니어는 직원 토큰을 자기 Rust 서버에 두고, 플랫폼 API 를 대신 부른다.
- 직원·서비스 인증은 identity 플랫폼이 결정한다. 다른 영역은 인증 공급자를 직접 보지 않는다.

## 폴더 관례

| 폴더 | 쓰임 |
|---|---|
| `crates/<맥락>-{domain,application,infrastructure}` | 맥락별 Rust 라이브러리. domain 은 I/O 를 모른다 |
| `apps/<이름>` | 실행 파일 하나(HTTP 서버, CLI, Worker) |
| `migrations/` | 영역 DB 마이그레이션(`YYYYMMDDHHMMSS_<이름>.sql`, `.claude/skills/add-migration`) |
| `config/` · `contracts/` · `datasets/` · `jobs/` | 사람이 고치는 계약. 생성물의 정본(데이터는 datasets/, 작업은 jobs/) |
| `generated/` · `docs/catalog/*.json` | 생성물(OpenAPI·ODCS)과 카탈로그 |

기술 선택과 고정한 판은 [TECH.md](./TECH.md) 와 [docs/technology-stack.md](./docs/technology-stack.md) 에 있다.
