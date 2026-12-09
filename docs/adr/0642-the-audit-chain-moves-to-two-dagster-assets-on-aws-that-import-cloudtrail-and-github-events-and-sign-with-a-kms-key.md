# ADR 0642: 감사 기록 사슬은 AWS 의 Dagster 자산 둘로 옮긴다 — 원천은 CloudTrail 과 GitHub Actions, 증인 열쇠는 KMS

- Status: Accepted
- Date: 2026-12-08
- Amends: [ADR-0569](./0569-every-change-to-the-platform-is-one-hash-chained-audit-event-keyed-by-the-staff-account-and-dawneer-shows-it-and-proposes-config-changes-as-pull-requests.md)
  §6(가져오기의 원천과 그 작업 `audit_import`), [ADR-0584](./0584-the-audit-record-is-witnessed-by-its-hourly-digest-over-ordered-rows-not-chained-row-by-row.md)
  §2(증인 열쇠는 호스트 root 의 파일)
- Builds on: [ADR-0616](./0616-data-jobs-run-as-dagster-assets-on-aws-ecs-and-the-host-job-layer-is-not-ported.md)(데이터 작업은
  AWS ECS 의 Dagster 자산), [ADR-0636](./0636-the-catalog-outbox-stays-a-postgres-table-and-a-dagster-asset-on-aws-delivers-it.md)(같은
  모양의 앞선 예: outbox 중계 자산), ADR-0627(CI 는 GitHub OIDC 로 역할을 맡는다)

## Context

ai-server 는 AI 전용이 된다(W127). 호스트에 남은 Airflow DAG 넷 중 감사 둘이 이 결정의 대상이다.

- `audit_import`(15분마다): 호스트 자동배포의 상태 파일과 git 미러(배포 한 번과 그 배포가 담은 PR), 그리고 root 가 쓴
  journal 의 `foundation-operator-start` 줄을 `audit.event` 에 붙인다. GitHub 원천(`github`·`merge_queue`·
  `repo_settings`)은 §8 의 GitHub App 을 기다리며 `waiting_for_credential` 이다. App 은 만들어지지 않았다.
- `audit_digest`(매시): digest 를 만들고, root 의 `audit-witness.sh` 가 `/var/lib/perfectory/audit-witness/cosign.key`
  로 서명해 공개 Rekor 에 올린다.

AWS 에는 그 파일들이 없다. 배포는 이제 GitHub Actions 의 `aws-apply` 가 하고, AWS 의 변경은 CloudTrail 이 기록한다.
감사 표 `audit.*` 는 W130 의 직원 평면 창(W127 P3)에서 RDS 로 온다.

실측(2026-12-08, 읽기 전용 CloudTrail LookupEvents, 서울): 이틀 동안 쓰기 사건(ReadOnly=false) 1,896건. 그중 사람(SSO 역할·
조직 접근 역할)과 CI 역할이 한 것이 420건(하루 약 210건)이고, 나머지는 AWS 서비스(ENI·Cognito·SSM 데이터 채널)와 플랫폼 자신의
실행 역할이다. 실행 역할의 일은 Dagster 의 run 기록이 이미 갖는다. us-east-1 은 같은 이틀 29건, 오사카는 0건.

## Decision

### 1. 자산 둘, 계약 하나

AWS 코드 위치에 `audit/import` 와 `audit/digest` 두 자산을 둔다. 모양은 outbox 중계(ADR-0636)와 같다: 각 run 은 계약의
자기 역할로, 발행기의 명령을 Dagster Pipes 로 돌린다. 설정은 `config/aws-platform.contract.json` 의 `audit` 하나다.

| | 언제 | 하는 일 | 역할이 가진 것 |
|---|---|---|---|
| `audit/import` | 하루 한 번(`audit.import.cron`) | 두 원천(§2)을 읽어 `import-audit-events` 로 붙인다 | DB 역할 비밀, `cloudtrail:LookupEvents`, 버킷 `github/` 읽기 |
| `audit/digest` | 매시(`audit.digest.cron`, ADR-0584 그대로) | `prepare-audit-digest` → cosign 서명(§3) → `record-audit-digest` | DB 역할 비밀, 증인 키의 `Sign`·`GetPublicKey`·`DescribeKey` |

`audit.enabled` 가 false 인 동안 두 자산은 정의되지 않는다(어둡게 세움). 감사 표가 RDS 에 온 뒤 한 PR 이 이것을 켜고 호스트의
`audit_import`·`audit_digest` 를 끈다.

### 2. 원천: CloudTrail 과 GitHub Actions. 새 장기 자격은 없다

- **`aws`(새 원천, 주체를 검증함):** CloudTrail 의 이벤트 기록(LookupEvents, 리전마다 최근 90일, trail 없이)에서 쓰기 사건만,
  그리고 AWS 서비스(서비스 자신, 서비스 연결 역할)와 플랫폼 자신의 작업 역할(실행 경로 아래 역할, 루트 경로의 `<project>-*`;
  CI 의 apply 만 만들고 그것은 기록된다)이 한 것을 뺀 나머지를 들인다. 빼는 것만 적고 나머지는 들이므로(닫힌 쪽 실패) 아무도 선언하지
  않은 역할로 한 변경도 남는다. 사람은 SSO(identity store 사용자 id), 조직 접근 역할, IAM 사용자, root 로, CI(`ci.path`·
  `ci.root.path` 아래 역할)는 역할과 세션으로 이름을 남긴다. 행위자 검증 값은 가져오기가 늘 거짓으로 넘긴다.
  로그인(`ConsoleLogin`·`GetSigninToken`)은 변경이 아니라 접근이다(ADR-0569 §6). 리전은 서울·us-east-1(IAM 등 전역 서비스)·
  오사카(백업 사본). `source_event_id` 는 `cloudtrail:<EventId>`, 커서는 마지막 사건 시각이고 15분 겹쳐 읽는다(사건은 호출 몇 분 뒤에
  기록에 나타난다). 첫 run 은 90일 전부다.
- **`github`·`deploy`:** 워크플로 `.github/workflows/audit-events.yml`(매일, 가져오기 전)이 그 run 의 토큰으로 병합된 PR 과
  끝난 `aws-apply` run 을 읽고, apply 역할로(GitHub OIDC, 저장된 열쇠 없음) 버킷 `audit.bucket` 의 `github/` 아래에 사건마다
  객체 하나를 쓴다(`scripts/ci/audit_github_events.py`). 버킷에 없는 것만, `If-None-Match` 로 만들기만 한다. 배포 객체는 그
  run 이 담은 PR 을 갖는다: 앞선 성공 run 의 head 부터 자기 head 까지의 squash 제목 `(#N)`(main 은 선형). 가져오기는 PR 을
  `github` 원천 `pr:<n>:merged`(ADR-0569 §6 의 이름)로, 배포를 `deploy` 원천 `aws-apply:<run>-<attempt>` 와 그 PR 마다
  `…:pr:<n>` 으로 붙인다.
- **은퇴:** 호스트의 `deploy`(상태 파일)·`host_command`(journal) 읽기는 호스트와 함께 간다. ai-server 의 운영자 명령은 SSM
  하이브리드 노드가 되면 CloudTrail 의 `SendCommand`·`StartSession` 으로 같은 `aws` 원천에 온다. `merge_queue`·
  `repo_settings` 는 그대로 기다린다.

GitHub App(ADR-0569 §8)은 만들지 않는다: 장기 비밀 하나가 생긴다(코디네이터 2026-12-08, 사장 원칙 "새 장기 자격 없음").

### 3. 증인 열쇠는 KMS 비대칭 키

증인 열쇠는 KMS 의 P-256 서명 키(`SIGN_VERIFY`, `ECC_NIST_P256`, 별칭 `audit.witness_key_alias`)다. 비밀 반쪽은 KMS 밖으로 나오지
않는다. 고정된 cosign(`tools/cosign.env` 3.1.3)이 `sign-blob --key awskms:///<별칭>` 으로 서명하고 Rekor 에 올린다. cosign
3.1.3 은 AWS KMS 공급자를 바로 묶어 낸다(`cmd/cosign/main.go` 가 `sigstore/pkg/signature/kms/aws` v1.10.8 을 가져온다).
키 정책은 계정의 관리만 두고, 서명은 `audit/digest` 의 실행 역할 하나에만 준다(그 공급자가 부르는 `DescribeKey`·`GetPublicKey`·
`Sign`). 비대칭 키는 자동 회전이 없다(KMS 는 대칭 암호화 키만 자동 회전한다). 키를 바꾸면 새 키에 별칭을 옮기고, 옛 공개키는
그것이 서명한 번들을 확인하도록 선언에 남긴다. 호스트 키(`cosign.pub`)도 그렇게 남는다.

### 4. 감사 기록자는 자기 이름으로 접속한다

`audit.append` 는 `session_user` 를 본다. 데이터 호스트에서는 소유자 자격으로 접속해 `SET SESSION AUTHORIZATION
foundation_audit_importer` 로 그 역할이 되었지만(ADR-0569 §6), RDS 의 master 는 superuser 가 아니라 그럴 수 없다. 그래서 AWS 에서
`foundation_audit_importer` 는 LOGIN 역할이고 자기 비밀(`database.foundation.audit_importer_secret`, foundation_runtime 과 같은 꼴,
쓰기 전용 암호)을 갖는다. 그 비밀을 읽는 것은 감사 run 의 역할 둘과 부트스트랩 작업뿐이다. 발행기는 접속한 역할이 이미 기록자면
역할을 바꾸지 않는다(코드 PR).

### 5. 비용(계산, 서울, 월)

KMS 키 1.00 + DB 비밀 하나 0.40 + 서명 약 720회 0.01 미만, 버킷 0.01 미만(KB 객체, PUT·LIST 수백 회), Fargate digest 720 run × 약 1분 × 0.25 vCPU/0.5 GB
약 0.10, import 30 run 약 0.01, LookupEvents 무료. 합 약 1.52 USD(코디네이터 승인 2026-12-08: 1.12 + 비밀 0.40).

## Consequences

- 감사 사슬의 원천에 새 장기 자격이 없다. GitHub 은 Actions 의 run 토큰, AWS 는 각 run 역할의 일시 자격뿐이다.
- 버킷의 객체는 입력이고 기록이 아니다. 기록은 `audit.event` 이고 그 digest 가 Rekor 에 증인을 둔다. 버킷은 버전을 남겨 덮어쓴
  객체도 첫 판이 남는다. 버킷 정책은 없다(CI 는 만들 수 없다, ADR-0627 §4). 버킷을 이름으로 부르는 것은 apply 역할(쓰기, `github/`
  만)과 import 역할(읽기)의 IAM 정책뿐이다.
- **무엇을 막고 무엇을 못 막나(ADR-0569 위협 모형에 덧붙임).** apply 역할은 자기 배포의 사건을 쓴다. 그래서 그 쓰기는
  만들기만 된다(IAM 조건 `s3:if-none-match`; 지우기·수명 주기·버킷 정책 없음): 한 번 쓴 사건을 고쳐 쓸 수 없다. apply 역할은
  플랫폼의 배포자라 프로젝트 키의 정책을 바꿀 수 있고(`KeepTheProjectsKeys`), 그러면 증인 키로 서명할 수도 있다. 그것을 막는 것은
  이 결정이 아니다. 대신 (1) 키 정책 변경은 CloudTrail 에 남고 `aws` 원천으로 사슬에 들어오며, (2) Rekor 의 기록 시각(integrated
  time)은 뒤늦게 다시 서명한 옛 digest 를 새 항목으로 드러낸다. 호스트에서 root 가 키 파일을 가졌던 것과 같은 크기의 신뢰이고,
  사람의 열쇠(SSO)만 쓰는 층(aws-ci-root)으로 옮기는 것은 이후의 선택이다.
- CI 의 개별 API 호출(하루 약 200건)이 사슬에 들어온다. ADR-0569 §5 의 하루 100줄 예상보다 많다. 한 해 약 7만 줄이고 digest 는
  SQL 안의 해시라 1초 안이다.
- 순서: 이 PR(버킷·키·역할·CI 권한·워크플로, ADR) → 코드 PR(마이그레이션: 원천 `aws`·행동 `aws.change`·`github.pull_request_merged`,
  발행기의 파일 입력, 두 자산, 실행 이미지의 cosign, 어둡게) → W130 의 P3 뒤 전환 PR(`audit.enabled` true, 호스트 둘 끔).

## 버린 대안

- **GitHub App 설치 토큰(ADR-0569 §8):** 장기 비밀 하나와 그 회전이 생긴다.
- **익명 GitHub REST:** IP 당 시간당 60회를 NAT 주소 하나가 다른 일과 나눈다. ADR-0569 §6 도 쓰지 않기로 했다.
- **CloudTrail trail 을 S3 로:** trail·버킷·수명 주기가 늘어난다. 하루 한 번 가져오기에는 90일 이벤트 기록이 충분하다.
- **호스트가 R2 에 써 주고 AWS 가 가져오기:** 호스트를 남기는 다리다(사장 2026-12-04: 다리 없음).
- **모든 쓰기 사건:** 하루 약 950건 중 대부분이 서비스와 실행 역할의 소음이다. 그 일은 Dagster run 기록이 갖는다.

## 출처

- cosign v3.1.3: https://github.com/sigstore/cosign/blob/v3.1.3/cmd/cosign/main.go , go.mod(`sigstore/pkg/signature/kms/aws v1.10.8`)
- sigstore AWS KMS 공급자: https://github.com/sigstore/sigstore/blob/pkg/signature/kms/aws/v1.10.8/pkg/signature/kms/aws/client.go
- CloudTrail LookupEvents: https://docs.aws.amazon.com/awscloudtrail/latest/APIReference/API_LookupEvents.html ,
  이벤트 기록 90일: https://docs.aws.amazon.com/awscloudtrail/latest/userguide/view-cloudtrail-events.html
- KMS 키 회전(비대칭 키 제외): https://docs.aws.amazon.com/kms/latest/developerguide/rotate-keys.html
- S3 조건부 쓰기(If-None-Match): https://docs.aws.amazon.com/AmazonS3/latest/userguide/conditional-writes.html
- KMS 가격: https://aws.amazon.com/kms/pricing/

## 2026-12-09 덧붙임: GitHub 사건의 기록자는 자기 역할이다 — 감사받는 apply 역할은 제 입력을 쓰지 않는다 (W136, W130 의 검토)

**왜.** 원래 설계(§2, Consequences)에서는 apply 역할이 GitHub 사건을 썼다. 그 쓰기는 만들기만 되어 고쳐 쓰기는 막혔지만, 먼저 쓰기는
막지 못했다. apply 역할이 `github/deploy/<run>.json` 을 꾸민 내용으로 먼저 쓰면, 만들기만 되는 규칙 때문에 진짜 기록자가 그 키에
쓰지 못한다. 감사받는 쪽이 자기 기록의 입력을 쥔 셈이다.

**결정.** 워크플로 `audit-events` 는 자기 역할 `perfectory-ci-audit`(계약 `ci.audit`)로 쓴다.

| 무엇 | 어디 | 누가 바꾸나 |
|---|---|---|
| 역할과 신뢰: GitHub 환경 `audit-events`(main 만, 관리자 우회 없음)의 토큰만 | `infra/aws-ci-root/roles.tf`(0층) | SSO 뿐 |
| 정책: `github/` 접두만 나열하고 만들기만 쓴다(`s3:if-none-match`). 지우기·수명 주기·버킷 설정은 없다 | `infra/aws-ci/audit.tf`(1층) | IAM 파이프라인 역할뿐(천장 `OnlyTheIamPipelineChangesTheCi`) |
| apply 역할: 감사 버킷의 객체 권한 없음. 버킷을 만들고 설정을 지키며, HeadBucket 용 `s3:ListBucket` 은 `ReadOnlyAccess` 에 있다(바닥이 막지 않는다) | `infra/aws-ci/apply.tf`, `infra/aws-ci-root/reads.tf` | — |

apply 역할은 이 역할을 맡을 수 없다(`apply_guards` 의 `NeverATrustOrAnAssume` 가 `sts:AssumeRole*` 를 거부). 바꿀 수도 없다
(천장의 `NeverTheCiRolesThemselves`·`OnlyTheIamPipelineChangesTheCi`).

**증인은 여전히 성립한다.** 증인(ADR-0584, §3)은 `audit.event` 행의 digest 를 KMS 키로 서명해 Rekor 에 남긴다. 한 번 증언된 행을
고치면 주간 확인에서 드러난다. 그 행이 오는 두 원천은 이제 apply 역할의 손 밖이다.

- **CloudTrail(`aws`):** AWS 가 쥔 기록이다. 어떤 역할도 고치지 못한다.
- **GitHub 사건(`github`):** 위 역할만 만들기만으로 쓴다.

그래서 apply 역할은 자기 배포의 기록을 꾸미지도, 먼저 써서 막지도 못한다.

**남는 신뢰(바뀌지 않음, Consequences 그대로).**
- apply 역할은 증인 키의 정책을 바꿀 수 있다. 바꾸면 그 호출이 CloudTrail 로 사슬에 들어오고, Rekor 의 기록 시각이 늦은 서명을
  드러낸다.
- IAM 파이프라인 역할은 기록자의 정책을 바꿀 수 있다. 다만 main 에 병합된 변경으로만 바꾸며, 그 병합도 GitHub 사건으로 남는다.

**비용:** IAM 역할과 GitHub 환경은 무료라 0 USD 다.

**같은 날의 일.** #2085 의 첫 적용이 버킷을 만들었지만 HeadBucket 대기가 거부되어 상태에 남지 않았다. 그래서 그 뒤의 platform
적용이 409 로 멈췄다. 두 CI 역할의 읽기 정책에 감사 버킷의 `s3:ListBucket` 을 더하고(#2131), `import` 블록으로 버킷을 상태에
들였다(#2140).
