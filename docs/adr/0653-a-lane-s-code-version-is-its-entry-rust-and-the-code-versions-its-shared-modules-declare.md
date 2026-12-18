# ADR 0653: 레인의 판은 그 레인이 돌리는 Rust 로 한 번 정한다 — 진입 모듈의 코드와 공유 모듈이 선언한 CODE_VERSION, 단계마다의 손 해시는 지운다

- Status: Accepted — 코디네이터 2026-12-15(W147, msg_5a1312b779c8): "Dagster 가 말하는 code_version 은 논리의 판이지 소스 해시가 아니다. 출력을 바꾸는 배관 변경은 레인의 fixture 출력으로 CI 에서 잡는다. 손으로 고칠 목록은 새로 두지 않는다."
- Date: 2026-12-15
- Builds on: [ADR-0592](./0592-a-gold-is-rebuilt-for-code-only-when-its-author-bumps-its-declared-code-version-and-the-computed-hash-retires.md)(작성자가 판을 선언한다), [ADR-0635](./0635-the-root-switch-moves-the-place-identity-tables-and-every-load-that-pins-them-to-lakekeeper-in-one-release-and-rebuilds-them-from-bronze.md)(코드가 바뀌면 적재가 다시 돈다), [ADR-0321](./0321-a-gold-commit-records-the-code-that-built-it.md) §5(코드 변경 빌드는 그림자에서 바뀐 키만 발행), [ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md)(AWS 코드 위치 이미지)
- Supersedes in part: 단계 26 곳의 `fn code_version`(SQL 목록 손 해시)과 계약 `platform_files` 의 Rust·SQL 항목

## Context

사장 규칙(2026-10-31): 코드가 바뀌면 모든 자료가 따라간다. AWS 의 Dagster 는 자산의 `code_version` 이 바뀌면 적재를 다시 돌린다(`definitions.CODE_CHANGED`). 그런데 판을 만드는 곳이 네 갈래였다(W145, 로드맵 §12 의 3).

| 갈래 | 무엇을 쟀나 | 문제 |
|---|---|---|
| 단계 26 곳의 `fn code_version` | 단계가 손으로 고른 SQL 목록의 해시 | 목록 밖 Rust·SQL 이 바뀌면 안 돈다. 단계마다 모양이 다르다 |
| `collect_lane.code_version` | 계약 `platform_files` 와 그 import | 레인 103 개 가운데 78 개가 None — Rust 만 바뀐 레인은 다시 안 돈다 |
| Spark `gold_code_version.py` | Spark 잡 파일 | 호스트 전용 |
| 호스트 `job_code_version.py` | 호스트 잡 파일 | 호스트 전용 |

명령마다 크레이트 닫힘(의존 그래프) 전체를 digest 하는 안(W134)을 2026-12-01~15 의 main 으로 재 봤다(계산값). 레인 명령 110 개가 모두 바이너리 하나(`foundation-outbox-publisher`, 워크스페이스 크레이트 30 개)의 하위 명령이라 닫힘이 같다. PR 약 580 개 가운데 251 개가 **모든** 레인을 다시 돌린다. 모듈 단위로 좁혀도 232 개가 레인 50 개 이상을 돌린다 — 커밋·메모리·재시도 같은 배관 파일이 모두에게 닿기 때문이다.

## Decision

1. **레인의 판 = 진입 모듈의 코드 + 닿는 공유 모듈의 선언.** `orchestration/dagster/aws/code_versions.py` 가 레인마다 계산한다.
   - 진입: 레인의 BUILD 가 빌드 목록(`kind_versions_build/kinds.rs`)에 있으면 그 단계 상수를 정의한 모듈, 아니면 `main.rs` 의 명령 분기가 부르는 모듈과 그 분기가 이름 부르는 단계 모듈(`*_stage`). 자식 모듈과 `include_str!` 파일을 포함한다. 주석은 코드가 아니다.
   - 선언: 진입에서 닿는 모듈 가운데 `pub const CODE_VERSION: &str = "<n>";` 을 가진 모듈의 값과 그 모듈이 포함한 SQL·자료 파일. 행을 바꿀 수 있는 공유 모듈(법정동 변경 뷰, place_id 규칙, 공유 SQL, DuckDB 기록)이 선언하고, 행을 바꾸는 PR 이 올린다(ADR-0592 와 같은 방식).
   - 선언한 **공유 실행기**(단계가 아닌 진입, 예: `run-silver-refresh` 34 레인의 `remote_lakehouse_job`)는 바이트가 아니라 선언으로 센다. 단계 모듈은 언제나 바이트로 센다.
   - 선언하지 않은 공유 코드는 배관이고 판을 움직이지 않는다.
2. **한 곳에서 계산하고 바이너리는 받기만 한다.** 릴리스 이미지(`Dockerfile.aws` 의 `code-versions` 단계)가 모든 레인의 판을 `code-versions.json` 으로 굽는다. Dagster 자산의 `code_version` 은 이 Rust 판과 레인의 런타임 자료 파일(`platform_files`) digest 를 합친 값이다(`collect_lane.code_version`). 런은 같은 값을 `FOUNDATION_PLATFORM_CODE_VERSION` 으로 넘기고, 판 기록(gold-versions·kind-versions·place_id·place_link·세대 가격·관계 build id)은 그것을 쓴다(`gold_versions_commit::code_version`). 시간에 따라 달라지는 부분(실거래 빌드 달)만 단계가 덧붙인다(`KindVersionsStage::period`).
3. **단계의 손 해시를 지운다.** `fn code_version` 26 곳, 두 트레잇 메서드, 그것만 쓰던 SQL 목록·`RULES_VERSION` 상수, 계약 `platform_files` 의 Rust·SQL 항목을 지운다. 이미지는 판 계산 때문에 실어 나르던 Rust 소스를 더 싣지 않는다.
4. **배관이 출력을 바꾸면 CI 가 잡는다.** 레인마다 진입 모듈 시험 파일(fixture 기대 출력)의 digest 와 그 레인의 판을, 변경의 base(git 에서 꺼낸 나무, `tree_at`)와 head 에서 각각 계산한다. 시험 파일은 바뀌었는데 판이 그대로면 `test_code_versions` 가 실패하고, 올릴 선언 모듈 목록을 이름으로 댄다. 나무에 기록 파일을 두지 않는다 — 기록 파일은 다른 PR 이 판을 움직일 때마다 낡아 병합 큐를 막았다.
5. **빠진 단계가 없게 한다.** 어떤 레인의 진입도 아니고 선언도 없는 `*_stage.rs` 는 CI 가 거부한다(`uncovered_stages`).
6. **호스트 쪽 두 갈래**(Spark `gold_code_version.py`, 호스트 `job_code_version.py`)는 호스트 퇴역과 함께 지운다. 지금 켜진 호스트 잡은 넷(outbox_publish·asset_reconcile·bronze_epoch·bronze_ledger_export)이고 레인을 다시 돌리지 않는다.

## Consequences

- 같은 기간을 새 규칙으로 다시 재면(계산값) 커밋 794 개 가운데 648 개가 어떤 레인도 다시 돌리지 않는다. 다시 돌리는 커밋은 대부분 레인 15 개 이하다.
- 다시 돌리는 것은 입력으로 시작하는 적재 91 개뿐이다. 수집기는 원천의 박자로만 돈다(`start_condition`).
- 비용(실측: 지난 30 일 CloudWatch 의 런 시작~끝, Fargate ARM 서울 온디맨드 단가). 적재 한 번의 최대값은 레인마다 0.6~2.8 달러이고, 5 달러를 넘은 것은 24 시간 제한에 걸린 멈춤 한 번(`silver_refresh_land_transfer_history`, 보통 큰 런은 150 분 ≈ 0.54 달러)뿐이다. 이 PR 이 배포되면 판 공식이 바뀌므로 적재 84 개가 한 번씩 다시 돈다: 두 번째로 큰 런 기준 약 10 달러, 최대 런 기준 30 달러 이하. 그림자 빌드라 바뀐 키만 발행한다(ADR-0321 §5).
- 선언 모듈을 올리면 그 모듈에 닿는 모든 적재가 돈다. 닿음은 구문으로 넓게 잡으므로(넘치게 잡지 빠뜨리지 않는다) `remote_lakehouse_job` 을 올리면 적재 다수가 돈다.
- 진입 모듈 시험에 행을 바꾸지 않는 시험을 더해도 판을 올리라고 한다(거짓 양성). 진입 모듈의 시험이 같은 파일 안(`#[cfg(test)]`)이면 진입 바이트로 이미 잡힌다.
- fixture 시험이 없는 공유 실행기의 배관 변경은 CI 가 못 잡는다. 행을 바꾸는 변경이면 작성자가 선언을 올린다.

## 2026-12-16 덧붙임 (W136, W147 합의, 코디네이터 msg_f888ce54955e)

§4 의 fixture 는 이제 **기대 행 파일**이다. 시험 코드는 세지 않는다. 진입 모듈 옆 `fixtures/` 디렉터리(`a.rs` → `a/fixtures/`, `a/mod.rs` → `a/fixtures/`)의 파일이 레인의 fixture 이고, 그 digest 를 base 와 head 에서 비교한다(`code_versions.fixtures_beside`). 행을 기대하는 시험은 기대 행을 그곳에 데이터로 둔다(expect-test 의 `expect_file!`, 갱신은 `UPDATE_EXPECT=1`; expect-test 는 이미 `Cargo.lock` 에 있다).

- 왜: 시험 파일 원문 digest 는 행이 아니라 글자를 쟀다. 호스트 은퇴(C1)가 `silver_refresh` 시험에서 지운 호스트 파일 확인 두 곳 때문에 `run-silver-refresh` 34 레인이 걸렸다. 행은 하나도 안 바뀌었다. 위 Consequences 의 거짓 양성이 실제로 일어난 것이다.
- 결과: 행과 상관없는 시험을 고치거나 지워도 가드에 안 걸린다. 시험을 특별한 모양으로 다시 쓸 일도 없다.
- 남는 빈칸: 2026-12-16 현재 저장소에 `fixtures/` 를 둔 진입 모듈은 없다. 그래서 기대 행을 파일로 옮긴 레인부터 가드가 잡는다. 손으로 고칠 목록은 두지 않는다. 그동안 행을 바꾸는 배관 변경은 작성자가 선언을 올린다(위와 같다).

## 2026-12-18 덧붙임 (저장소 대개편 v3 0단계, 코디네이터)

레인 판에서 폴더를 뺀다. 진입 파일·include 한 파일·platform_files 는 내용 digest 만 정렬해 합친다(`code_versions.rust_version`, `job_code_version._version_of`). 선언(CODE_VERSION)은 파일 경로 대신 모듈의 Rust 이름(`<crate>::a::b`, `code_versions._rust_name`)으로 센다.

- 왜: 저장소 대개편(데이터셋 하나 = 폴더 하나)이 파일을 옮긴다. 경로를 세면 옮기기만 해도 모든 레인의 판이 바뀌고, 입력으로 시작하는 load 는 전부 사장 승인 전국 실행을 기다린다.
- 결과: 이 바꿈 자체가 모든 레인의 판을 한 번 바꾼다. 12월은 자동 실행이 STOPPED 라 아무것도 돌지 않고, 1월 1일 재개 때 계획된 전국 실행이 흡수한다. 그 뒤 이동은 판을 움직이지 않는다.
- 못 보는 것: 같은 내용의 두 파일이 자리를 바꾸는 경우. 행에는 영향이 없다. 파일 **이름**은 계약의 row-neutral 규칙이 아직 읽는다(`without_row_neutral` 의 이름 인자). 이름을 바꾸는 이동은 그 규칙도 같이 옮긴다.
- 레인 상태 디렉터리의 digest(`collect_lane.digest`)는 판이 아니다. 저장소 이동과 무관하다.
