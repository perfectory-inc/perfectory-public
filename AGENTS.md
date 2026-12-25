# AGENTS.md

코드와 도구가 알려 주지 못하고, 어기면 사고가 나는 것만 적는다. 나머지는 검사가 막는다. 막히면 그 메시지가 정본이다.

## 시작 순서

1. [README.md](./README.md) — 무엇이 어디 있는가
2. [ARCHITECTURE.md](./ARCHITECTURE.md) — 영역과 데이터가 어떻게 흐르는가
3. 작업할 경로의 `AGENTS.md` — 가장 가까운 것이 더해진다
4. [GLOSSARY.md](./GLOSSARY.md) · [TECH.md](./TECH.md) — 쓰는 말과 쓰는 기술

## 검증

| 바꾼 곳 | 명령 |
|---|---|
| 어디든 (push 전) | `python scripts/ci/verify_change.py` — 생성물, 저장소 전체 검사, 바뀐 크레이트 하나 clippy, 바뀐 시험 |
| Rust 영역 전체 | `cargo xtask verify <foundation\|identity\|gongzzang\|dawneer\|tooling>` (CI 가 돌린다) |
| Dagster 정의 | `python -m pytest orchestration/tests`. 레인을 옮기거나 이름을 바꾼 뒤에는 자산 키와 센서·작업 이름이 그대로인지 `DEFS_SAME=1 bash scripts/verify/foundation-dagster-aws.sh` (Linux). CI 가 돌린다 |
| `apps/gongzzang` 웹 | `pnpm -C apps/gongzzang lint && pnpm -C apps/gongzzang typecheck && pnpm -C apps/gongzzang test` |
| `apps/dawneer/web` | `pnpm -C apps/dawneer/web lint && pnpm -C apps/dawneer/web test` |
| 마크다운 링크 | `cargo xtask docs` |
| 저장소 전체 검사 | `python scripts/ci/aqua.py exec -- lefthook run checks` — CI 와 같은 목록(`lefthook.yml` 의 `checks`). 규칙은 각 도구의 규칙 파일에 있고, 막히면 코드를 고친다 |

- 노트북에서는 `cargo test` 와 여러 크레이트 빌드를 하지 않는다. 크레이트 하나 clippy 는 빈 RAM 4GB 이상일 때만. 나머지는 CI 가 한다.
- 결과가 비었거나 한도 오류로 끝난 검사는 통과가 아니다.

## 생성물

- 생성된 파일은 손으로 고치지 않는다. 생성기와 그 목록은 `scripts/ci/verify_change.py` 의 `GENERATORS` 하나다.
- 정본을 고친 뒤 `python scripts/ci/verify_change.py generated` 로 다시 쓰고 같이 커밋한다.
- 사실 하나는 계약 하나에 둔다. 나머지는 거기서 생성하거나 읽는다.

## 데이터

- 모든 데이터는 쌓기만 한다(append-only). Bronze 가 정본이고 Silver·Gold 는 다시 만들 수 있다.
- 공개 저장소다. 시험 자료에 실제 PNU·주소·개인정보를 넣지 않는다(합성 값 99999…만).
- 비밀과 키 파일은 열거나 출력하거나 복사하거나 커밋하지 않는다. 자격이 찍힐 수 있는 명령은 돌리지 않는다.
- 계정 번호·비용·내부 주소·사람의 결정은 코드·주석·문서에 쓰지 않는다.

## 자료 파이프라인

- 수집기는 Dagster 자산이다. 상태·재시도·파티션·백필은 Dagster 몫이고 우리 코드에 만들지 않는다.
- 계산은 발행기 안의 DuckDB 가 한다. Airflow·Trino 는 없고 Spark 는 Iceberg 표 유지보수에만 남았으니 새로 붙이지 않는다.
- PNU 가 들어오는 원천은 모두 장소 해석기를 지나고 법정동 코드 변경을 따라간다. 해석기를 건너뛰는 길을 만들지 않는다.
- 처리는 바뀐 것만 다시 한다. 전량은 계약에 이유와 잰 비용을 적은 예외다.
- 메모리는 공통 부품 안에서 시군구 하나나 한 번의 처리 단위로 묶는다. 레인마다 자기 루프를 만들지 않는다.
- 새 센서 이름은 켜진 채로 시작한다. 레인을 옮길 때 자산 키·센서·작업 이름을 바꾸지 않는다.
- Dagster 일은 `dagster:dagster-expert` 스킬부터 본다. Dagster+ 는 쓰지 않는다(OSS 만).

## 만들기 전에

- 같은 일을 하는 것이 이미 있는지 저장소 전체를 찾는다. 같은 개념의 두 번째 구현은 그 자체가 결함이다.
- 오픈소스가 먼저다. 계산은 DuckDB(Rust 발행기 안), 상태·재시도·파티션·신선도는 Dagster 기본 기능. 쓰기 전에 고정한 버전의 공식 문서와 소스를 읽는다.
- 잘못된 것은 구조로 불가능하게 만들고, 안 되면 표준 도구(semgrep, ruff, clippy)로 막는다. 새 가드는 마지막 수단이다.
- 고칠 때는 같은 원인이 있는 곳을 모두 찾아 공통 부품 하나로 같이 고친다.
- 한 번만 하는 일(이전, 일회 보정)과 사고 기록은 이 저장소에 쌓지 않는다.

## 경계

| 경로 | 가진 것 |
|---|---|
| `crates` · `apps/foundation-*` · `apps/edge` · `orchestration` · `datasets` · `infra` · `migrations` | 플랫폼(foundation): 필지·건물·산단 카탈로그, 필지 도형·마커·공공 공간 레이어, 매물(가격·상태·노출·필터)과 회원의 정본과 API, 공공데이터 수집, 레이크하우스 |
| `apps/identity` | 직원·서비스 인증과 인가 |
| `apps/document-text` · `infra/ai-node` | 문서에서 글자·사실을 뽑는 작업과 AI 노드 설정 |
| `apps/gongzzang` | B2C 제품의 웹과 그 뒤의 API. 매물·회원·카탈로그는 플랫폼의 공개 계약으로만 읽고 쓴다 |
| `apps/dawneer` | 직원 콘솔 |
| `scripts/` · `tools/` · `.github/` | 검증·가드·CI·버전 핀 |

뿌리의 Cargo 작업공간은 플랫폼 하나다. `apps/identity` · `apps/gongzzang` · `apps/dawneer` · `tools/xtask` 는 저마다 자기 작업공간이고 뿌리 `Cargo.toml` 의 `exclude` 에 있다.
영역끼리는 공개 HTTP 계약(OpenAPI)과 이벤트로만 잇는다. 다른 영역의 DB 를 읽거나 Cargo path 로 의존하지 않는다.

## 문서

- 새 규칙은 그 규칙이 지켜지는 가장 좁은 경로의 `AGENTS.md` 에 두고 위로 반복하지 않는다.
- 코드·설정으로 알 수 있는 것과 일반론은 쓰지 않는다. 금지 규칙에는 대신 할 행동을 같이 쓴다.
- 주석은 코드가 보여 주지 못하는 "왜"만 한 줄로 쓴다. 코드에 `ADR-NNNN` 같은 결정 번호를 새로 달지 않는다.
- README 는 그 경로가 무엇이고 어떻게 돌리는지, AGENTS.md 는 작업자가 지킬 것만 쓴다.

## Git

- `w/<작업>` 브랜치에 커밋하고 `python scripts/ci/ci_wait.py --push --land` 하나로 push·대기·rebase·main 반영을 한다(배경 실행). CI 를 기다리는 손 루프는 짜지 않는다.
- GitHub Actions 에는 우선순위가 없어 온 순서대로 돈다. 그래서 `--push` 는 가지 실행이 줄에 많으면 기다렸다가 올린다. main 이나 운영이 깨져 급히 고칠 때만 `--urgent` 를 붙인다.
- 남은 대기 실행을 비워야 하면 `gh run cancel --force <번호>` 로 취소하고, 급한 일이 끝나면 `gh run rerun <번호>` 로 다시 돌린다. `--force` 없이는 `required` 작업(`if: always()`)이 줄에 남는다. 그 조건은 바꾸지 않는다: 건너뛴 작업을 GitHub 가 통과로 세므로, 취소한 커밋이 통과한 것이 된다.
- 기다리는 동안 그 작업트리에서 커밋·편집하지 않는다. 반영 시점의 HEAD 가 main 으로 간다.
- `--no-verify`, 손 squash, 공유 stash 의 `git stash pop` 은 쓰지 않는다.
- 커밋을 합쳐야 하면 바탕 기준으로 한다: `git reset --soft "$(git merge-base HEAD origin/main)"`. `reset --soft origin/main` 은 그 사이 main 커밋을 되돌린다. 의도한 되돌림은 `git revert` 로 한다.
- 내 push 뒤 main 의 빌드·배포 검사가 빨개지면 다음 일보다 먼저 고친다.
- 커밋 제목은 한글로 쓴다.
