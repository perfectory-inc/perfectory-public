---
status: current
owner: repository-maintainers
doc_type: reference
last_reviewed: 2026-12-22
---

# 규모 장부: 지금 작게 한 것과 대기업식

출시 전 규모와 월 비용 상한(AWS 500 USD) 때문에 일부러 작게 고른 것을 모두 이 한 곳에 적는다.
줄마다 지금 어떻게 했는지, 대기업이라면 어떻게 하는지, 언제 바꾸는지, 대략 비용, 코드·계약 위치를 적는다.

무료인 것은 출시(2027-01-18) 전에 모두 바꾸고 날짜를 적는다. 사용자 수·비용·사고 같은 신호를 기다리는 것은 돈이 드는 줄,
실제 사용자 자료나 남의 일이 있어야 하는 줄, 바꾸면 나빠진다고 잰 줄뿐이다.

- 줄 번호(`S01`…)는 바뀌지 않는다. 바꿔서 끝난 줄은 지우지 않고 `끝남`과 날짜를 적는다.
- 코드·계약의 주석은 이 장부를 `scale-ledger S07` 처럼 가리킨다. 가리키는 번호는 이 장부에 있어야 하고,
  이 장부의 위치 칸에 적은 경로는 저장소에 있어야 한다(`scripts/guard/scale-ledger.py`).
- 새로 작게 고르는 것(코드의 `shortcut:` 주석 포함)이 생기면 줄을 더하고 그 자리에서 가리킨다.
- 비용은 월 USD, 서울 리전 기준 대략값이다. 적은 날의 값이라 바꾸기 전에 다시 잰다.

## 출시 전에 해야 싼 것

출시 뒤에 하면 데이터 이전, 무중단 전환, 옛 판 공존이 붙는 것과 출시가 곧 바꿀 때인 것.

| 번호 | 지금 | 대기업식 | 바꿀 때 | 대략 비용 | 위치 |
|---|---|---|---|---|---|
| S28 | **끝남 2026-12-20**: 회원은 Zitadel 의 자기 조직(Members)과 자기 프로젝트(members), 직원 조직은 닫혀 있고 2차 인증 필수, 직원 서비스는 직원 프로젝트 토큰만 받는다. 인스턴스는 하나(나누는 건 S29) | 직원 신원 시스템을 따로(사내 IdP), 회원은 고객 신원 | 끝남: 회원 신원이 이미 자기 조직에 있어 나중에 나눌 때 옮기는 것은 직원뿐이다 | 0 | `platforms/foundation-platform/infra/identity-zitadel/main.tf` |
| S31 | 메일은 SES 샌드박스, DMARC p=none(메일함 제공자의 레코드) | SES 운영 승인, DMARC 강제(none → quarantine 25%·100% → reject) | 출시 전: SES 운영 승인에 며칠 걸리고, 승인 전에는 회원에게 메일이 가지 않는다. 신청에 운영 연락 별칭(ops·privacy·security·dmarc)이 먼저 있어야 한다. 담당: 코디네이터(사장의 별칭 결정 뒤 별칭과 SES 신청) | 0 | `platforms/foundation-platform/infra/aws-mail-root`, `platforms/foundation-platform/infra/identity-edge/mail.tf` |
| S32 | Zitadel 마스터키의 AWS 밖 사본 없음 | 오프사이트 키 보관과 분기 복원 연습 | 출시 전: 실사용자가 생긴 뒤 키를 잃으면 모든 신원을 잃는다 | 약 1 | `platforms/foundation-platform/infra/aws/identity.tf` |
| S72 | main 에 직접 push, PR·머지 큐·필수 검사 없음. 출시 날 켤 두 번째 main 규칙(PR·머지 큐·필수 검사)과 머지 큐에서 aws-plan 이 도는 역할은 준비돼 꺼져 있다 | PR, 머지 큐, 필수 검사 | 출시 날: 그때부터 main 이 곧 운영이다. 스위치만 켠다. 담당: 스레드 5 | 0 | `scripts/guard/public-github-policy.sh`, `platforms/foundation-platform/infra/aws-ci-root/roles.tf` |
| S73 | **끝남 2026-12-20**: 개발 프로세스는 개발 버킷의 local 프로필만 쓰고, 운영을 가리키면 런타임 정책이 거절한다(예전: 출시 전 공유 스위치로 운영 R2·카탈로그에 썼다) | 개발 버킷의 local 프로필, 운영 쓰기는 운영 작업 역할만 | 외부 출시 전: 출시 뒤에는 개발 쓰기가 운영 데이터를 바꾼다 | 0 | `platforms/foundation-platform/crates/publisher/foundation-publisher-core/src/runtime_environment.rs` |
| S76 | 보존 기간이 모두 법무 확인 전 제안값 | 법무가 확정한 보존표 | 출시 전: 회원 데이터가 쌓인 뒤 기간이 바뀌면 이미 쌓인 것을 다시 지워야 한다 | 0 | `platforms/foundation-platform/config/privacy-retention.contract.json` |
| S77 | 약관은 회원 서비스 DB 가 정본(직원 초안 → 다른 직원 승인 → 시행일 게시, 게시 판은 트리거가 고침 거절). 첫 초안 넷에 빈칸(법인명·개인정보 보호책임자·제3자 수신자·시행일)이 있고 법률 검토 전이다 | 법률 검토를 마친 게시 약관 | 출시 전: 게시한 판 없이는 동의를 받을 수 없다 | 0 | `platforms/foundation-platform/services/foundation-member-api/src/consent.rs`, 더니어 「약관」 |
| S78 | **끝남 2026-12-20**: 연락처는 회원마다 다른 데이터 키(KMS 로 감싸 DB 백업 밖 키 버킷에)로 봉합하고, 탈퇴 지우기가 그 키를 지워 백업 속 연락처도 열 수 없다(지운 키의 옛 판은 7일 뒤 만료) | 사람별·묶음별 키 | 끝남 | 키 버킷 소액 | `platforms/foundation-platform/infra/aws/member-api.tf`, `platforms/foundation-platform/services/foundation-member-api/src/vault.rs` |
| S80 | 끝남 2026-12-20: 공짱은 매물을 플랫폼 매물 id(uuid) 하나로만 가리킨다. 옛 매물 표와 `lst_` id 형식을 지웠고, 신고도 플랫폼 id 로 가리킨다(옛 id 신고는 버림). 옛 공짱 매물의 id 는 이미 uuid 라 가져오기가 그대로 플랫폼 id 로 써서 대응표가 없다 | 플랫폼 매물 id 하나 | 끝남 | 0 | `products/gongzzang/migrations/20261220180000_a_listing_report_names_the_platform_listing_id.sql` |
| S85 | 공짱 웹(next.gongzzang.app)은 출시까지 Cloudflare Access 뒤에 있어 더니어 콘솔 정책이 들이는 직원(사장)만 연다 | Access 앱을 지워 누구나 연다 | 출시 날, 담당: 스레드 2(코디네이터가 알림) | 0 (Zero Trust 무료) | `platforms/foundation-platform/infra/identity-edge/gongzzang-edge.tf` |
| S89 | 본인인증은 NICE 통합인증 API v1.0 연동이 코드로 준비됐고 값이 없다(계약 전). 비밀 `perfectory-platform/member-api-identity-agency` 가 `{}` 라 본인인증 시작과 그것이 필요한 일(가입·중개사무소 대표 들기·사업자 인증·계정 합치기)은 503 이다(fail-closed). 결과는 CI 의 HMAC 만 남고 실명은 대조에만 쓴다 | 같은 연동에 계약 값(client id·secret)을 넣고, NICE 에 NAT 고정 주소(S20)를 등록 | 출시 전: 본인인증 없이는 중개사·직거래 매물을 낼 수 없다. 사장의 NICE 계약과 값, 주소 등록이 먼저다. 그때까지 가입도 503("본인인증 준비 중")이다: 가입·중개사·사업자 인증이 모두 같은 본인인증을 요구하고, 옛 공짱에서 CI 없이 가져온 회원은 다음 로그인 때 한 번 본인인증한다 | 계약에 따름 | `platforms/foundation-platform/services/foundation-member-api/src/nice.rs`, `platforms/foundation-platform/services/foundation-member-api/src/identity.rs`, `platforms/foundation-platform/infra/aws/member-api.tf` |
| S64 | Cloudflare 알림을 받지 않는다: 터널이 끊기거나 약해진 것도 15분 탐침으로만 안다 | 터널 상태를 포함한 Cloudflare 알림을 웹훅으로 Slack 에 | 출시 전: 늦게 아는 15분이 회원이 막힌 시간이다 | 0 | `platforms/foundation-platform/infra/cdn`, `platforms/foundation-platform/infra/identity-edge/main.tf` |
| S96 | DB 접속은 암호화만 하고 서버 인증서를 확인하지 않는다(`sslmode=require`) | RDS 인증서 묶음과 `verify-full` | 출시 전: 회원 정보가 그 접속으로 다닌다. 묶음을 이미지마다 넣고 접속 글자를 바꾼다 | 0 | `platforms/foundation-platform/infra/aws/identity.tf`, `platforms/foundation-platform/infra/aws-lakekeeper/catalog.tf`, `platforms/foundation-platform/orchestration/deploy/dagster.yaml` |
| S97 | Zitadel 의 지연과 실패, 두 RDS 의 1초 넘은 질의를 지표와 기록으로 남긴다. Lakekeeper·OpenFGA 는 아직 모으지 않는다: 첫 배포에서 카탈로그의 새 작업이 뜨지 못해 뺐다 | 카탈로그 곁의 지표 수집, 회원이 늘면 주소별 지표와 분산 추적 | 출시 전: 카탈로그의 새 작업 정의를 운영 서비스에 넣기 전에 한 번 띄워 보는 단계를 먼저 만든다 | 약 3.2 | `platforms/foundation-platform/infra/aws/identity.tf`, `platforms/foundation-platform/infra/aws-lakekeeper/catalog.tf`, `platforms/foundation-platform/infra/aws/dagster.tf` |

## 영역별

출시 뒤에 바꿔도 비용이 크게 늘지 않지만, 무료인 줄은 출시 전에 바꾼다.

### 계산과 가용성

| 번호 | 지금 | 대기업식 | 바꿀 때 | 대략 비용 | 위치 |
|---|---|---|---|---|---|
| S01 | 상시 서비스가 모두 작업 한 개, 한 구역(한 벌 출시). 작업이 죽으면 1~2분 멈춘다 | 서비스마다 두 구역에 2개 이상, 자동확장 | 유료 고객·제휴사와 SLA 를 맺을 때, 한 벌 때문에 회원 경로가 멈춘 첫 사고 | 서비스마다 +8~17 | `platforms/foundation-platform/config/aws-platform.contract.json` (`at_launch`, `*_service.desired_count`) |
| S02 | 신원(Zitadel·로그인·cloudflared) 작업 한 개, 자동확장 1~4 | 두 구역에 2개(`at_launch` 에 2개·0.25 vCPU 로 준비돼 있음) | S01 과 같음. 로그인 부하 시험 통과가 조건 | 두 개 작은 크기가 지금 한 개보다 싸다 | `platforms/foundation-platform/infra/aws/identity.tf` |
| S03 | Lakekeeper 카탈로그 작업 한 개, OpenFGA 작업 한 개(1 vCPU·2 GB) | 둘 다 2개(OpenFGA 0.5 vCPU·1 GB 씩, 1 vCPU 는 되돌림 값) | 업그레이드 카나리와 50 동시 시험(T13) 통과 뒤 | 두 번째 사본은 크기를 줄여 거의 0 | `platforms/foundation-platform/config/lakekeeper-prod.contract.json` (`at_launch`) |
| S04 | Dagster 데몬과 코드 서버 한 개씩 | 데몬은 배포에 하나가 Dagster 규칙이라 그대로. 코드 서버는 사본이 안전한지 확인한 뒤 2개 | 코드 서버가 죽어 run 이 멈춘 사고 | +8 안팎 | `platforms/foundation-platform/infra/aws/code-servers.tf`, `platforms/foundation-platform/infra/aws/dagster.tf` |
| S05 | 직원 작업 하나에 foundation-api·identity-api·더니어를 묶고 한 개 고정 | 서비스별로 나누고 각자 확장 | 직원 수가 늘거나 CPU 가 계속 높을 때 | 서비스마다 +8 | `platforms/foundation-platform/infra/aws/staff.tf` |
| S06 | 자동확장은 CPU 목표 60%(임시)와 자리값 상한 | 부하 시험에서 처음 SLO 가 깨지는 지점에서 여유를 뺀 서비스별 목표·상한, 메모리 기준, 로드밸런서 뒤 요청 수 기준 | 메모리 기준은 출시 전, 2027-01-10 까지. 서비스별 목표는 2차 부하 시험(데이터 API 를 켠 뒤)의 값으로 | 시험 한 번 10 이하 | `platforms/foundation-platform/config/load-test.contract.json`, `platforms/foundation-platform/infra/aws/autoscaling.tf` |
| S07 | 예측 확장(정기 부하 예측) 쓰지 않음 | 일·주 단위 반복 부하에 예측 확장 | 되풀이되는 실제 부하가 하루 이상 쌓인 뒤 | 0 | 없음 |
| S08 | Dagster 웹서버·코드 서버·run 을 Fargate Spot 으로 | 온디맨드나 예약 기준 용량 | Spot 회수로 멈춘 사고, 직원 화면 공백이 문제가 될 때 | 서비스마다 +5 | `platforms/foundation-platform/config/aws-platform.contract.json` (`ecs.service_capacity_reason`, `ecs.run_capacity_provider_strategy`) |
| S09 | API 서비스(매물·회원·데이터·공짱)는 가장 작은 크기(0.25 vCPU·0.5 GB) 한 개. 공짱과 공짱이 부르는 회원은 사장 확인용 한 대씩(공짱 2026-12-20, 회원 2026-12-21, 출시 때 그대로 운영), 데이터 API 는 12월에 0개 | 최소 2개, 측정한 크기, 자동확장 | 출시(회원·공짱 2개 이상), 2027-01(데이터 API 상시), 이후 S01 신호 | 회원 8.3, 공짱 16.6, 데이터 25.5 | `platforms/foundation-platform/infra/aws/member-api.tf`, `platforms/foundation-platform/infra/aws/gongzzang.tf`, `platforms/foundation-platform/infra/aws/data-api.tf`, `platforms/foundation-platform/infra/aws/listing-api.tf` |
| S10 | 동시 run 상한 8(DB 연결 150 을 모든 접속자에게 나눈 값. 12-22 공짱·매물 API 를 최대 3대로 늘리며 그 풀을 최대 대수로 세어 10 → 8) | 연결 풀러(RDS Proxy·PgBouncer) 뒤에서 더 많이 | run 대기가 길어질 때 | RDS Proxy 는 vCPU 당 과금 | `platforms/foundation-platform/config/aws-platform.contract.json` (`dagster.run_queue`, `database.connection_budget`), `platforms/foundation-platform/orchestration/deploy/dagster.yaml` (`max_concurrent_runs`) |
| S11 | 자동화 센서 300초 간격, 12월 말까지 일정·센서 모두 멈춤 | 데몬 크기에 맞춘 짧은 간격 | 데몬의 CPU 에 여유가 생길 때: 일정이 멈춘 날에도 평균 40%·최대 100% 였다(2026-12-17). S98 뒤에 다시 잰다 | 데몬 크기에 따름 | `platforms/foundation-platform/config/aws-platform.contract.json` (`dagster.automation`) |
| S98 | Dagster 데몬이 센서·일정·백필을 하나씩 평가한다(기본값) | `use_threads`·`num_workers` 로 나란히 | 출시 전: 켜고 DB 부하를 전후로 재서, 나빠지면 숫자를 적고 닫는다 | 0 | `platforms/foundation-platform/orchestration/deploy/dagster.yaml` |
| S12 | AI 노드는 물리 호스트 한 대(GPU 하나) | 여러 노드나 관리형 추론 | 모델이 그 호스트의 메모리·디스크에 안 맞을 때, 호스트 장애 | 미정 | `platforms/intelligence-platform/config/ai-node.contract.json` |

### 데이터베이스

| 번호 | 지금 | 대기업식 | 바꿀 때 | 대략 비용 | 위치 |
|---|---|---|---|---|---|
| S13 | 플랫폼 DB 는 db.t4g.small 한 구역(단일 AZ, SLA 99.5%) | 다중 AZ(SLA 99.95%) | 유료 SLA, 단일 AZ 장애로 회원 경로가 멈춘 사고, 매물 쓰기가 매출에 묶일 때. 플랫폼 DB 먼저 | +37 | `platforms/foundation-platform/config/aws-platform.contract.json` (`database`, `at_launch`), `platforms/foundation-platform/infra/aws/foundation-database.tf` |
| S14 | 카탈로그 DB 도 db.t4g.small 단일 AZ | 다중 AZ(플랫폼 DB 다음) | S13 과 같음 | 39.85 → 79.70 | `platforms/foundation-platform/config/lakekeeper-prod.contract.json`, `platforms/foundation-platform/infra/aws-lakekeeper/database.tf` |
| S15 | 읽기 복제본 없음. 부하는 클래스를 한 단계씩 올려 받는다 | 읽기 복제본, t4g.medium → m7g.large | CPU 평균 70% 15분, CPU 크레딧 과금 3일 연속, 메모리 200 MB 미만, 연결 80% 넘음 | 클래스마다 약 2배 | `platforms/foundation-platform/infra/aws/dagster.tf` (RDS 경보) |
| S16 | 한 RDS 에 Dagster·Bronze 원장·매물·회원·신원(Zitadel)·공짱이 같이 산다 | 업무별 인스턴스(공짱·회원 경로 분리) | 연결 압박, CPU 크레딧, 한 업무 때문에 다른 업무가 멈춘 사고. S82 로 서비스마다 자기 스키마만 써서, 나누기는 DB 를 옮기고 매물 중계의 받은편지함 싱크를 큐·웹훅 배달로 바꾸는 일만 남는다 | 공짱 단독 t4g.micro 약 21 | `platforms/foundation-platform/config/aws-platform.contract.json` (`database.reason`, `database.connection_budget`) |
| S82 | 매물·회원은 자기 스키마에만 쓴다: 매물 사건은 `listing.outbox_event`, 감사 사건은 `listing.audit_event`·`member.audit_event`(감사 가져오기가 `audit.chain_service_events` 로 사슬에 넣음), 중개사 명부는 명부 레인이 채우는 `member` 사본, 회원 알림함은 중계기가 매물 사건을 넣어 주는 자기 받은편지함 `member.listing_event`·`member.listing_report_event` 에서 판·신고 결정 사건을 읽는다. 남은 것: 받은편지함 배달은 foundation-api(직원 태스크) 의 배경 작업이 매물 아웃박스를 5초마다 읽어 같은 DB 의 받은편지함에 넣는 것이고, 서비스 감사 사건이 사슬에 묶이는 건 가져오기 주기(하루)만큼 늦다 | 받은편지함 배달은 큐·웹훅, 감사는 사건 버스로 거의 실시간 | DB 를 나눌 때(S16): 중계 배경 작업의 받은편지함 싱크만 큐·웹훅 배달로 바꾸면 된다. 감사 지연이 요구에 걸릴 때 가져오기를 자주 돌린다 | 0 | `platforms/foundation-platform/services/foundation-api/src/listing_relay.rs`, `platforms/foundation-platform/services/foundation-outbox-publisher/src/audit_import.rs` |
| S17 | 연결 풀이 회원이 없다는 전제로 작다: 공짱은 대당 5(api 3·web 2)·매물 API 대당 2, 각각 최대 3대, 그 몫을 빼고 동시 run 이 8(S10) | 회원 사용량으로 다시 잰 풀 | 출시 뒤 회원이 쓰기 시작할 때 | 0 | `platforms/foundation-platform/config/aws-platform.contract.json` (`database.connection_budget`) |
| S18 | Performance Insights 7일(무료), 모니터링 60초 | 긴 보존과 세밀한 모니터링 | 사고 분석에 7일이 모자랄 때 | 소액 | `platforms/foundation-platform/config/aws-platform.contract.json` (`database.performance_insights_retention_days`) |

### 네트워크와 앞문

| 번호 | 지금 | 대기업식 | 바꿀 때 | 대략 비용 | 위치 |
|---|---|---|---|---|---|
| S19 | NAT 인스턴스 한 대(c6g.medium, 한 구역). 상시 작업·run·DB 를 그 구역에 묶어 구역 간 전송비를 피한다 | 구역마다 NAT(안 B), 작업을 구역에 나눔 | 운영 시작(결정 2026-12-11 안 B). 한 벌 출시 결정(2026-12-19)과 같이 다시 확인. NAT 포화 경보면 크기부터 | +39 | `platforms/foundation-platform/infra/aws/nat.tf`, `platforms/foundation-platform/config/aws-platform.contract.json` (`network.egress`) |
| S20 | 나가는 주소 하나를 제공자가 허용 목록에 둔다 | 주소 여럿(구역마다) | S19 를 바꿀 때 제공자마다 두 번째 주소 등록 | 0 | `platforms/foundation-platform/config/aws-platform.contract.json` (`network.egress.address`) |
| S21 | 로드밸런서 없이 작업마다 Cloudflare Tunnel 사이드카 | ALB·NLB 와 AWS WAF, 요청 수 기준 확장 | 요청 수 기준 확장이나 AWS 쪽 WAF 가 필요할 때 | ALB 하나 약 20 | `platforms/foundation-platform/infra/aws/identity.tf` (cloudflared) |
| S22 | Cloudflare 무료 플랜: 속도 제한 규칙 하나(IP 당), 태그 퍼지 분당 5회, 한국 통신사 경로가 느린 주소 대역 | Pro·Business, WAF 규칙 묶음, 봇 관리 | 낡은 답이 보이거나 경로 지연 불만이 쌓일 때 | Pro 약 20, Business 약 200 | `platforms/foundation-platform/infra/identity-edge/main.tf`, `platforms/foundation-platform/infra/identity-edge/api-edge.mjs` |
| S23 | API 앞문은 방문자 IP 당 제한, API 키 원장이 비어 있다 | 제휴사별 키·범위·월 할당량, 셀프 발급 | 2027-01-10 까지 | 약 1 | `platforms/foundation-platform/config/r2-connections.contract.json` (`visitor_rate_limit`) |
| S24 | CloudFront 가장 싼 한국 포함 등급(PriceClass_200), 예산 1 USD | 넓은 등급 | 해외 사용자가 생길 때 | 사용량 비례 | `platforms/foundation-platform/config/cdn-front-door.contract.json` |
| S26 | 네이버 로그인 userinfo 를 Worker 가 표준 모양으로 바꿔 준다(임시) | 중간 변환 없이 신원 서버가 바로 받는 연동 | 신원 서버가 네이버를 직접 붙일 수 있을 때 | 0 | 없음(main 에 아직 없음) |
| S27 | 공짱 웹이 Fargate 에서 돌고 응답이 NAT 를 지난다 | 엣지(Workers) 배포 | 결정 대기. 새 실행 환경에서 로그인·세션·이미지 처리를 다시 확인해야 한다 | 사용량 비례 | `platforms/foundation-platform/infra/aws/gongzzang.tf` |

### 신원

| 번호 | 지금 | 대기업식 | 바꿀 때 | 대략 비용 | 위치 |
|---|---|---|---|---|---|
| S29 | 직원 MFA 선택(패스키·OTP 스스로 등록, 12-21 사장 결정으로 12-20 강제를 되돌림), 회원과 같은 Zitadel 인스턴스(조직만 분리), 외부 IdP 꺼짐, 비상 계정 있음(12-20, 읽으면 Slack 급한 경보) | 직원 신원 시스템 분리(별도 인스턴스나 직원 SSO), 비상 계정을 하드웨어 보안 키로 | 직원이 늘거나 직원 SSO 를 들일 때 | 0 | `platforms/identity-platform/config/staff-login-policy.v1.json` |
| S30 | 관리·로그인 토큰이 오래 산다 | 짧은 수명과 자동 교체 | 출시 전, 2027-01-10 까지 | 0 | `platforms/foundation-platform/config/aws-platform.contract.json` (`identity.zitadel`) |
| S33 | 직원 주체가 한 명이다 | 직원 디렉터리와 역할별 권한 | 직원을 들일 때 | 0 | `platforms/foundation-platform/config/aws-platform.contract.json` |
| S99 | Zitadel 인스턴스 관리자와 로그인 클라이언트가 직원 조직 안에 있다. 고객이 없는 조직이라 공식 안내도 허용한다 | 관리 전용 조직 | 출시 전: 비상 계정으로 들어가지는 것을 먼저 확인하고 코드로 옮긴다 | 0 | `platforms/foundation-platform/infra/identity-zitadel/main.tf` |
| S100 | 틀린 비밀번호에 계정 잠금이 없다. 지연(최대 10초)과 IP 제한이 막는다. 잠금은 남의 계정을 잠그는 장난에 쓰인다 | 위험 신호를 보는 잠금·추가 확인 | 출시 전: 장난으로 남을 잠그지 못하는 횟수와 풀리는 길을 정해 건다 | 0 | `platforms/foundation-platform/infra/identity-zitadel/main.tf` |
| S101 | Lakekeeper 와 OpenFGA 사이 gRPC 가 평문이다. 사설망 안이고, 인증서를 만들고 돌리는 일이 더 크다 | 서비스 사이 TLS | 출시 전 | 인증서 관리 | `platforms/foundation-platform/infra/aws-lakekeeper/authz.tf`, `platforms/foundation-platform/infra/aws-lakekeeper/catalog.tf` |
| S83 | Zitadel 메일은 SES SMTP 자격(IAM 사용자 키 하나), 손으로 바꾼다(SSO 적용) | 키 자동 교체(Secrets Manager 교체 함수) | 출시 전, 2027-01-10 까지, S65 와 같이 | 0 | `platforms/foundation-platform/infra/aws-mail-root/smtp.tf` |

### 세션, 검색, 서빙

| 번호 | 지금 | 대기업식 | 바꿀 때 | 대략 비용 | 위치 |
|---|---|---|---|---|---|
| S34 | 세션·거부 토큰·갱신 잠금·속도 창이 플랫폼 DB 의 표다(더니어도 Postgres 세션) | Redis·Valkey 묶음(코드는 이미 Redis 프로토콜 클라이언트) | 세션·제한 부하나 DB 연결 압박 | Valkey Serverless 약 7.5 | `platforms/foundation-platform/config/aws-platform.contract.json` (`gongzzang_app.reason`), `consoles/dawneer/server/src/session.rs` |
| S35 | 검색 엔진(Meilisearch)이 데이터 API 작업 안의 컨테이너(대마다 하나)이고, 시작할 때마다 전국 이름을 다시 색인한다. 색인 레인은 끝에 스냅숏을 작업 저장소에 남기지만 작업은 아직 읽지 않는다 | 작업이 그 스냅숏으로 시작(`--import-snapshot`, 같은 엔진 판), 더 크면 별도 검색 묶음(색인 빌드와 서빙 분리, 복제) | 스냅숏 시작: 2026-12-26 까지. 별도 검색 묶음: 검색 부하나 색인 크기가 작업 하나를 넘을 때 | 데이터 API 25.5 안 | `platforms/foundation-platform/config/search-index.contract.json`, `platforms/foundation-platform/infra/aws/data-api.tf` |
| S36 | 데이터 API 작업마다 전국 DuckDB 사본 파일을 통째로 받아 들고, 새 판도 통째로 받아 재배포 없이 바꾼다(`copy.rs`) | 별도 서빙 층(작업이 사본을 들지 않음) | 사본 두 벌이 작업 디스크를 넘거나 판 갱신이 한 시간보다 잦아질 때 | 미정 | `platforms/foundation-platform/infra/aws/data-api.tf` |
| S37 | 매물 필터를 메모리에서 하고(수백 행) 웹이 지도 상자의 모든 쪽을 가져온다 | 같은 필터를 SQL 과 타일로 | 출시 전, 2027-01-10 까지: 같은 필터를 SQL 과 타일로 | 0 | `platforms/foundation-platform/services/foundation-listing-api/src/lib.rs`, `products/gongzzang/apps/web/lib/listings/platform.ts` |
| S38 | 카탈로그 검색이 `ILIKE '%…%'` 전체 스캔(약 1,448 행) | `pg_trgm` GIN 인덱스 | 출시 전, 2027-01-10 까지 | 0 | `platforms/foundation-platform/crates/catalog/catalog-infrastructure/src/sqlx_repository.rs` |
| S39 | 공짱 API 가 인증 요청마다 회원 서비스를 한 번 부른다 | 토큰 만료까지 sub→member_id 캐시 | 출시 전, 2027-01-10 까지 | 0 | `products/gongzzang/crates/product-identity-infrastructure/src/middleware.rs` |
| S41 | 공개 GET 캐시에서 검색 결과·매물 목록은 캐시하지 않거나 30초 | 목록 단위 무효화 | 출시 전, 2027-01-10 까지, S37 다음 | 0 | `platforms/foundation-platform/infra/identity-edge/api-edge.mjs` |
| S91 | **끝남 2026-12-21**: 닫은 매물의 공개 사진은 사진 주소(원본과 표시 크기마다)를 큐로 purge 한다 | 닫을 때 그 사진 주소를 purge | 끝남 | 0 | `platforms/foundation-platform/infra/cdn/photos.tf` |
| S42 | **끝남 2026-12-22**: 서비스는 모두 ECS 가 보내는 SIGTERM 에 진행 중 요청을 마치고 멈춘다. foundation 의 서비스와 outbox 발행기는 `stopped()` 하나를 같이 쓰고, 작업 공간이 다른 identity-api·더니어 서버·공짱 API 는 같은 함수를 제 파일에 둔다(예전: 매물·회원·공짱 API 는 우아한 종료가 없었고, 나머지는 Ctrl-C 만 들었다) | 우아한 종료 | 끝남 | 0 | `platforms/foundation-platform/crates/foundation-shared-kernel/src/stop.rs`, `platforms/identity-platform/services/identity-api/src/main.rs`, `consoles/dawneer/server/src/main.rs`, `products/gongzzang/services/gongzzang-api/src/app.rs` |
| S43 | 회원 서비스 수신함에 플랫폼 서비스 토큰이면 누구나 쓸 수 있다 | 신원 서버에 요청한 권한(capability) | 출시 전, 2027-01-10 까지 | 0 | `platforms/foundation-platform/services/foundation-member-api/src/inbox.rs` |
| S44 | 중개사 확인은 매일 받는 명부만 본다(하루 이틀 늦음) | 실시간 등록부를 함께 | 등록부 응답에 사무소 키가 실릴 때 | 0 | `platforms/foundation-platform/services/foundation-member-api/src/lib.rs` |
| S90 | 직거래 매물은 내는 사업자만 확인한다(국세청 진위·계속사업자, 대표자=본인인증 실명). 그 공장·땅을 그 사업자가 가졌는지는 보지 않고 신고·검토로 거른다 | 등기부 소유자와 대조 | 직거래 허위매물 신고가 쌓일 때 | 등기 조회 건당 과금 | `platforms/foundation-platform/services/foundation-member-api/src/business.rs` |

### 데이터 처리

| 번호 | 지금 | 대기업식 | 바꿀 때 | 대략 비용 | 위치 |
|---|---|---|---|---|---|
| S84 | juso 도로명주소 Silver 는 base 한 달(202610)만 싣고 일변동분(update.juso.go.kr)은 다시 틀지 않는다 | base 뒤 일변동분을 날짜순으로 덧붙여 매일 현재 상태 | 출시 전, 2027-01-10 까지 | 0 | `platforms/foundation-platform/datasets/silver/juso-road-address/juso-road-address-source-objects.json` |
| S45 | 점수 쌍 내보내기가 전국 거래를 모두 읽는다 | 주소 코드로 좁혀 읽기 | 출시 전, 2027-01-10 까지, 전국 학습 전에 | 0 | `platforms/foundation-platform/services/foundation-outbox-publisher/src/scoring_pairs_export.rs` |
| S46 | by-PNU 내보내기는 run 마다 행 상한 | PNU 앞자리로 run 을 나눔(큰 힙 아님) | 2027-01-10 까지 S47 과 한 번에(건물 레인을 한 번 다시 굽는다) | 0 | `platforms/foundation-platform/crates/publisher/foundation-publisher-by-pnu/src/building_by_pnu_serving_export.rs` |
| S47 | 건물 묶음이 법정동마다 하나(최대 14.2 MiB) | PNU 범위로 쪼갠 묶음 | 2027-01-10 까지 S46 과 한 번에(건물 레인을 한 번 다시 굽는다) | 소액 | `platforms/foundation-platform/crates/publisher/foundation-publisher-by-pnu` |
| S48 | DuckDB 단계의 저장소 비밀 둘이 글자라 갱신되지 않는다: `work_store`(작업 역할)와 `lakehouse_objects`(R2, 1시간). Iceberg 세션은 이미 스스로 갱신한다 | `work_store` 는 aws 확장의 `credential_chain` + `REFRESH auto`, `lakehouse_objects` 는 우리 자격 명령을 부르는 `process`(되는지 시험) | 전국 실행 전. 담당: 스레드 3 | 0 | `platforms/foundation-platform/crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage.rs` |
| S102 | DuckDB 가 같은 표를 다시 읽을 때마다 카탈로그에 묻는다 | `MAX_TABLE_STALENESS`(읽기 단계만. 방금 커밋한 판을 못 볼 수 있다) | 출시 전: 카탈로그 요청과 DB 부하를 재고 켜거나, 숫자를 적고 닫는다 | 0 | `platforms/foundation-platform/crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage.rs` |
| S103 | 카탈로그 토큰 갱신이 손 코드다. iceberg-rust 0.11.0 에 없다 | 라이브러리의 갱신과 표마다 받는 자격 | 새 판이 나올 때 손 코드를 지울 수 있는지 본다 | 0 | `platforms/foundation-platform/crates/publisher/foundation-publisher-core/src/lakehouse_rest_catalog.rs` |
| S49 | **끝남 2026-12-22**: 시작 조건이 읽는 검사 넷(준비·시간 상한·규칙 멈춤·재시도 예산)은 시도 파티션별이다. 예전에는 다른 시도가 마지막에 끝나면 멈춘 시도의 검사가 읽히지 않아 15분마다 다시 요청될 수 있었다 | 파티션별 검사 | 끝남 | 0 | `platforms/foundation-platform/orchestration/foundation_dagster/lanes.py` |
| S50 | 일부 적재는 표마다 한 번 커밋하는 길에 아직 없다 | 모두 그 길로 | 출시 전, 2027-01-10 까지: 남은 둘은 실거래와 인텔리전스 문서 | 0 | `tools/semgrep/rules/one-commit-per-table-per-pass.yml` |
| S51 | 공고 수집은 글자·OCR 추출을 하지 않는다 | 인텔리전스 노드의 문서 추출 | 출시 전, 2027-01-10 까지. AI 노드가 새 배포 길에 오른 뒤 | AI 노드 안 | `platforms/foundation-platform/services/foundation-outbox-publisher/src/industrial_complex_notice_collect.rs` |
| S52 | 이벤트 버스가 없다. 카탈로그 아웃박스는 Dagster 자산 하나가, 매물 아웃박스는 foundation-api 배경 작업이 5초 폴링으로 중계한다(아웃박스마다 길 하나) | 관리형 이벤트 버스(EventBridge·MSK)나 CDC | 5초 폴링이 부하나 지연 문제를 내거나, 한 이벤트를 받는 곳이 둘이 될 때. 지금은 문제가 없어 하지 않는다 | 미정 | `platforms/foundation-platform/orchestration/foundation_dagster/outbox.py`, `platforms/foundation-platform/services/foundation-api/src/listing_relay.rs` |
| S53 | Iceberg 스냅샷 30일, 지운 표 7일 복구. 고아 파일 정리는 정비 단계(`remove_orphan_files`, 안전 기간 3일)가 표가 바뀐 날마다 하지만 운영에서 지운 결과를 아직 읽지 않았다(12월은 자동 실행이 멈춰 있다) | 정기 고아 정리, 긴 창 | 전국 실행이 끝나고 사흘 안: 첫 정비 run 의 결과를 읽고 닫는다 | R2 바이트 | `platforms/foundation-platform/contracts/lakehouse/lakehouse-maintenance.contract.json`, `platforms/foundation-platform/config/lakekeeper-prod.contract.json` |
| S93 | 주변 시설(주변 kind)은 시설 파일 하나가 바뀌면 전 시도를 다시 계산한다(시설 파일은 표 통째 입력) | 바뀐 시설 둘레(H3 링 안)의 영향받는 필지만 다시 계산 | 2026-12-26 까지 | 전 시도 재계산 run 비용 | `platforms/foundation-platform/crates/publisher/foundation-publisher-silver/src/parcel_nearby_stage.rs` (`whole_table_inputs`) |
| S94 | 레인 크기가 가장 큰 시도에 맞춰져 있다(136 레인 중 xlarge 73). 메모리 묶음은 이제 크기로 자른다: 공용 부품 하나가 시군구를, 150만 행을 넘으면 그 안을 법정동 경계로 더 자르고(`build_in_parts`), 건물 프로필의 전국 읽기는 묶음 없이 DuckDB 가 디스크로 넘기게 했다(실제의 1/10 크기 합성 자료에서만 확인, 실제 크기는 미확인). 시도 단위로 남긴 루프 둘: 장소 연결(`Part`)은 메모리 묶음이지만 패널 문서 하나가 한 장소의 시도 전체 행을 모으고 그 행이 여러 시군구에 걸칠 수 있어 시도보다 작게 못 자르고, 필지 경계 적재(`parcel_boundaries_stage`)는 메모리가 아니라 커밋 단위(시도 하나의 파일을 한 커밋이 기록)다 | 레인 크기를 묶음 목표에 맞춰 줄임 | 전국 실행이 끝나고 사흘 안: run 마다 남는 `peak_rss_mib` 로. 재지 않은 값으로 줄이지 않는다 | 큰 레인 비용 | `platforms/foundation-platform/crates/publisher/foundation-publisher-silver/src/kind_versions_parts.rs` (`PART_ROWS`), `platforms/foundation-platform/config/aws-platform.contract.json` |
| S95 | 검색 사본은 전국 창 문장을 DuckDB 가 한 번에 못 돌려 시도 루프로 돈다 | 한 문장에 막는 연산 하나로 나누고 루프 삭제 | 전국 실행이 끝나고 사흘 안: 검색 사본의 첫 전국 실행 다음 | 넘침 재실행, 루프 코드 | `platforms/foundation-platform/services/foundation-outbox-publisher/src/search_name_index_sync.rs` |

### 백업과 복구

| 번호 | 지금 | 대기업식 | 바꿀 때 | 대략 비용 | 위치 |
|---|---|---|---|---|---|
| S54 | DB 백업은 같은 리전만(일 35일, 월 1년, 월 복원 연습). 다른 리전 사본은 비용 때문에 뺐다 | 다른 리전·계정 사본 | 새 이유로 다시 열 때(리전 장애 대비 요구) | 1년 39~167 | `platforms/foundation-platform/config/aws-platform.contract.json` (`backup`), `platforms/foundation-platform/infra/aws/backup.tf` |
| S55 | Bronze 는 R2 한 버킷 한 벌(무기한 잠금) | 다른 제공자·리전 사본 | 미정(저장비 2배) | 저장비 2배 | `platforms/foundation-platform/config/lakehouse-bucket.contract.json` |
| S56 | 월간 DB 백업은 Vault Lock(governance)으로 잠겼다(2026-12-22, 풀 수 있는 것은 사람의 관리자 SSO 와 루트뿐). 감사 버킷은 버전만(Object Lock 없음). 자동 교체가 되는 KMS 키는 모두 켜져 있고, 서명 키와 HMAC 키는 KMS 가 자동으로 바꾸지 못한다 | 감사 기록도 Object Lock | 보안 기록만 담는 AWS 계정을 만들지 정한 뒤 | 0 | `platforms/foundation-platform/infra/aws/audit.tf`, `platforms/foundation-platform/infra/aws/backup.tf` |
| S57 | **끝남 2026-12-20**: 복원 연습이 복원한 DB 에 로그인해 표와 행을 세고 카나리 연락처를 연 뒤 지운다. 첫 연습은 2027-01-02 | 복원본 내용 검증 | 끝남 | 소액 | `platforms/foundation-platform/config/aws-platform.contract.json` (`backup.restore_test`) |
| S58 | **끝남 2026-12-19**: 카탈로그 DB 도 월 1년 스냅샷과 월 복원 연습에 들어 있다 | 월 1년 스냅샷과 복원 연습 | 끝남 | 두 DB 약 4 | `platforms/foundation-platform/config/lakekeeper-prod.contract.json`, `platforms/foundation-platform/infra/aws/backup.tf` |
| S59 | 고객 사진 사본은 하나(버전 30일, Object Lock·다른 리전 없음) | Object Lock, 다른 리전 사본 | 2027-01-10 까지. 회원이 탈퇴할 때 사본까지 지울 수 있음을 먼저 확인한다 | 1 이하 | 없음(main 에 아직 없음) |

### 보안과 감시

| 번호 | 지금 | 대기업식 | 바꿀 때 | 대략 비용 | 위치 |
|---|---|---|---|---|---|
| S60 | GuardDuty·Security Hub·Config·VPC 흐름 로그 없음(비용으로 거절) | 켠다 | 보안 사고, 감사 요구 | 서비스마다 소액~수십 | `platforms/foundation-platform/config/aws-platform.contract.json` (`trail.reason`) |
| S61 | CloudTrail 은 관리 이벤트 트레일 하나, 1년 | 조직 트레일, 데이터 이벤트, Object Lock | 계정을 나눌 때(S66) | 데이터 이벤트 과금 | `platforms/foundation-platform/config/aws-platform.contract.json` (`trail`) |
| S62 | 외부 탐침 15분마다, 공개 주소의 5xx 비율이 5분 이어 5% 를 넘으면 경보(CloudFront 지표), SLO 소진율 경보 없음(한 벌로는 99.9% 를 못 지킨다) | Synthetics, 소진율 경보, 지킬 수 있는 SLO | S01 을 바꿀 때 | 지금 약 3.7, Synthetics 서비스마다 수 USD | `platforms/foundation-platform/config/aws-platform.contract.json` (`edge_probe`) |
| S92 | 운영 합성 확인이 없다: 로그인·매물·신고 흐름을 시험 계정으로 도는 canary 가 없고, 인증 쓰기 흐름은 CI Postgres 시험과 1월 실행 때 한 번 손 확인뿐(prod-check 는 읽기와 부하 시험만) | 시험 계정으로 상시 synthetic check(회원 로그인→매물 올리기→신고→결정→알림, 끝나면 지움) | 출시 전, 2027-01-10 까지: 배포 뒤 로그인·매물 목록 확인은 이미 있다. 같은 시험 계정으로 올리기→신고→결정→알림까지, 정해진 때마다 | Synthetics 흐름마다 수 USD | `platforms/foundation-platform/orchestration/foundation_dagster/prod_check.py` |
| S87 | CI 천장(모든 CI 역할의 권한 경계) 하나가 크기 한도의 89%(약 5487/6144자, 2026-12-20). 줄을 더하려면 먼저 줄여야 하고, 런타임 토큰 비밀(사진 purge)은 천장이 따로 쥐지 않는다(읽기는 NoWorkloadData 가 막음) | 경계는 작게, 막을 것은 SCP·자원 정책으로 나눈다(조직 SCP 는 한도 5120자씩 여러 개) | 출시 전, 2027-01-10 까지 | 0 | `platforms/foundation-platform/infra/aws-ci-root/boundaries.tf` |
| S63 | 로그 30일(검사·러너 7일), Container Insights 끔 | 중앙 로그 보관, 추적, Container Insights | 사고 분석에 보존이 모자랄 때 | 사용량 비례 | `platforms/foundation-platform/config/aws-platform.contract.json` (`ecs.log_retention_days`) |
| S104 | run 출력은 Dagster 화면에 없고 CloudWatch 에만 있다 | `S3ComputeLogManager` | CloudWatch 에서 run 출력을 찾는 일이 고장 대응을 늦출 때. 지금은 CloudWatch 로 충분하다 | 소액 | `platforms/foundation-platform/orchestration/deploy/dagster.yaml` |
| S65 | 비밀은 한 번 넣고 자동 교체하지 않는다(지도 편집 키만 두 키 교체) | 자동 교체 | 출시 전, 2027-01-10 까지: 우리가 만든 비밀부터 | 비밀마다 0.40 | `platforms/foundation-platform/config/aws-platform.contract.json` (`collect.source_secrets_reason`) |

### 비용과 운영

| 번호 | 지금 | 대기업식 | 바꿀 때 | 대략 비용 | 위치 |
|---|---|---|---|---|---|
| S66 | AWS 계정 하나에 CI·운영·상태 버킷, 공짱도 같은 계정 | 운영·스테이징·보안 계정 분리, 공짱 계정 분리(VPC 공유) | 결정 대기. DB·비밀·권한을 모두 옮긴다 | 3~5일 작업 | `platforms/foundation-platform/config/aws-platform.contract.json` (`account`) |
| S67 | 스테이징 없음. 부하 시험이 운영에 합성 매물과 시험 조직을 쓴다 | 격리된 시험 환경 | 실제 운영을 시작할 때 | 미정 | `platforms/foundation-platform/config/load-test.contract.json` |
| S68 | Savings Plan·RDS 예약을 사지 않았다 | 1년 무선결제 Compute SP(약 −21%)와 RDS 예약(약 −22%) | 출시 2~4주 뒤 바닥 사용량을 잰 다음 | −38~−54 | 없음 |
| S69 | 월 상한 500 USD 하나가 모든 크기 결정을 이끈다 | 서비스·환경별 예산과 비용 도구 | 출시 전, 2027-01-10 까지: 서비스별 비용 꼬리표와 예산 | 0 | `platforms/foundation-platform/config/aws-platform.contract.json` (`budget`) |
| S70 | 운영 점검을 AWS CodeBuild 자가 러너로(GitHub Free 동시 작업 20개를 공개 CI 와 나눔) | 유료 플랜이나 전용 러너 | 큐 막힘이 다시 날 때 | 빌드 분당 0.00385 | `platforms/foundation-platform/config/aws-platform.contract.json` (`ci.check.runner`) |
| S71 | GitHub Actions·캐시 예산 0 USD 고정 | 유료 분·큰 러너 | CI 대기가 일을 막을 때 | 사용량 비례 | `scripts/github/check-billing-budgets.sh` |
| S74 | 노트북 사전 검사는 바뀐 크레이트 하나만 clippy(빈 메모리 4 GB) | 전체 검사 | 개발 장비를 늘릴 때 | 0 | `scripts/ci/verify_change.py` |
| S75 | 비싼 전국 실행은 사람이 비용을 승인하고, 레인 하나는 코드 판마다 하루 한 번 | 변경분만 자동 실행 | 전국 실행이 끝나고 사흘 안: 바뀐 것만 자동 실행 | run 마다 0.01~0.15 | `platforms/foundation-platform/config/aws-platform.contract.json` (`checks.launch`) |
| S86 | Cloudflare·AWS 에 손으로 만든 것·안 쓰는 자원·코드 밖 자원이 남아 있을 수 있다(2026-12-20 Cloudflare 토큰은 전부 코드로, 주인 모르는 임시 토큰 둘은 지움) | 두 계정 전수 조사: 코드(OpenTofu 상태) 밖 자원 목록을 뽑아 코드로 들이거나 지우고, 그 뒤 매일 드리프트 검사로 다시 생기지 않게 | 출시 전, 2027-01-10 까지 | 0, 안 쓰는 자원만큼 절감 | `platforms/foundation-platform/infra/cloudflare-tokens` |

### 코드 속 지름길

| 번호 | 지금 | 대기업식 | 바꿀 때 | 대략 비용 | 위치 |
|---|---|---|---|---|---|
| S79 | 한 함수가 인자를 너무 많이 받는다(clippy 허용) | 구조체 | 2026-12-27 까지 | 0 | `platforms/foundation-platform/crates/publisher/foundation-publisher-silver/src/legal_dong_pairing_stage.rs` |
| S81 | aqua 캐시에 올린 도구의 옛 판이 남는다 | 캐시 키를 올려 비움 | 출시 전, 2027-01-10 까지 | 0 | `.github/workflows/monorepo-guard.yml` |
