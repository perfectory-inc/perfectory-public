---
status: current
owner: foundation-platform
doc_type: README
last_reviewed: 2026-12-22
---

# foundation-member-api

API 플랫폼 도메인 3(회원과 고객)의 서비스입니다. 첫 경로는 로그인한 회원 자신 `GET /v1/me`, 그 사람의 소속 `GET /v1/me/memberships` 입니다. 경로마다 문(누가 부르나)이 `src/routes.rs` 한 표에 있고, 문·오류·기록은 공통 껍데기(`crates/technical/service-shell`)가 합니다. 거절은 모두 `application/problem+json` 이고 `code` 로 가릅니다(`src/refusal.rs`). 매물 서비스만 묻는 소속·사업자 상태 경로는 그 서비스가 도는 AWS 역할의 토큰으로만 열리고 공개 문서에는 없습니다. 누가 부르나는 부르는 서비스의 `service.json` `calls` 가 말합니다.

- 자원 정본: [`config/member.contract.json`](../../config/member.contract.json) — 속성마다 개인정보 등급(`x-member.pii`)이 있고, 개인정보는 `Contact` 에만 있습니다.
- 계약 문서: [`generated/openapi/member.v1.json`](../../generated/openapi/member.v1.json) — `cargo run -p foundation-member-api --bin export-member-openapi -- generated/openapi/member.v1.json`
- 저장소: 플랫폼 RDS `foundation` 의 `member` 스키마. 이 서비스 밖의 스키마는 읽지 않습니다. 중개사무소의 상호·영업 상태는 명부 레인이 이 스키마에 채우는 중개사 명부 사본(`member.real_estate_broker_office`)의 현재 행에서 읽습니다. 감사 사건은 같은 트랜잭션에서 플랫폼의 감사 기록 하나(`audit.event`)에 넣기만 하고 읽지 않습니다. 번호와 고른 말만 적고, 이름·연락처·사람이 쓴 글은 적지 않습니다.
- 로그인 토큰: 플랫폼의 검증기 하나(`crates/technical/foundation-identity-token`).
- 조직(`member.organization`): 중개사무소(`brokerage`)와 사업자(`business`)는 종류가 다른 같은 표입니다. 소속·신청·초대·서류도 표 하나씩이고, 열렸는지·멈췄는지·닫혔는지(`standing`)와 언제부터 일할 회원이 있는지(`acting_from`)는 그 표의 제 줄에 있습니다. 그 값은 명부, 국세청의 답, 소속, 정지가 바뀌는 트랜잭션에서 DB 가 뷰 `member.organization_standing` 으로 세어 적고, 서비스는 적지 않습니다. 한 사람은 한 종류의 조직에만 속합니다(DB 가 막음).
- 신청 `POST /v1/me/claims`: 대표가 되거나 대표의 위임을 받은 사람만 이 길로 듭니다. 중개사무소는 명부의 대표자명으로, 사업자는 국세청 확인으로 가립니다. 결정 규칙은 `src/claim/rules.rs` 의 `decide` 하나입니다. 기계가 정하지 못한 신청만 직원에게 갑니다. 아직 명부에 없는 번호의 중개사무소는 받아 두고(`x-member.claims.roster_days`), 매일 받는 명부에 오르면 저절로 정해 알립니다(`src/claim/office.rs`).
- 대표가 이미 있는 사업자에 새 대표가 확인되면 앞 대표의 이름으로 국세청에 다시 묻습니다. 여전히 맞으면 둘 다 대표이고, 아니라고 할 때만 앞 대표를 끝냅니다. 답이 없으면 직원이 봅니다.
- 사업자는 회사(개인이면 그 사람의 사업) 하나이고, 사업자등록번호는 그 회사의 사업장(`member.workplace`)입니다. 한 번호는 한 회사의 것이고, 국세청이 맞다고 한 법인등록번호가 같으면 같은 회사입니다. 사업장이 늘거나 단위과세로 번호가 바뀌어도 `organization_id` 는 그대로라 매물과 대화가 남습니다. 열린 사업장이 하나라도 있으면 열린 회사입니다.
- 지점 번호(가운데 두 자리 85)로 이미 있는 회사에 들어오려면 본점 번호로도 국세청이 그 사람을 대표라고 해야 합니다. 아니면 직원이 봅니다. 본점이 나중에 들어오면 본점 대표는 바로 들어가고, 앞서 지점 번호로 든 사람을 직원이 다시 봅니다(`src/claim/decide.rs`).
- 초대 코드(8자, `x-member.invites.days` 동안): 대표가 만들고, 코드를 가진 사람이 바로 들어옵니다. 명부에 그 이름이 있으면 명부의 직위로, 없으면 중개보조원으로 시작합니다. 틀린 코드도 실패에 셉니다.
- 함께하는 사람: 대표가 직위를 정하고 내보냅니다. 명부와 달라도 막지 않고, 누가 언제 했는지 새 판(`member.membership_version`)과 감사 기록에 남습니다. 답에는 명부가 지금 적은 구분도 함께 나옵니다(`membership/roster.rs`). 명부에 없던 사람은 하루 한 번 본인인증한 이름으로 다시 묻고, 오르면 새 판에 그 줄을 적습니다.
- 서류(등록증·위임장·인감증명서·등기부): 올리면 주민번호 뒤 6자리를 칠한 그림만 남깁니다(`src/papers.rs`). 읽은 값은 읽을 때마다 한 줄(`member.document_reading`)에 회원의 열쇠로 잠가 두고, 서류를 지우면 함께 지워집니다. 위임장과 인감증명서는 낸 사람이 진짜라고 확인해야 받고, 그 확인(`member.paper_statement`)은 서류가 지워진 뒤에도 회원이 있는 동안 남습니다.
- 서류를 읽는 법: 읽는 엔진에서는 낱말의 글자·자리·확신도만 받고, 행은 저희가 낱말의 기울기로 만듭니다(`src/papers/rows.rs`). 값은 이름표의 오른쪽부터 다음 이름표까지이고, 서류마다 다른 것은 표 하나(`src/document/forms.rs`)입니다. 읽은 값이 아는 사실(검증 자리, 날짜, 주소 찾기, 업태 이름, 지분의 합)과 어긋나면 고치거나 막지 않고 "확인해 주세요"로 표시합니다. 규칙을 바꾸면 저장해 둔 답(`tests/reading/answers.json`)으로 `tests/reading.rs` 가 다시 잽니다. 주소는 데이터 API 에 묻습니다(`FOUNDATION_PLATFORM_MEMBER_API_DATA_API_URL`, 없으면 묻지 않음).
- **회원의 일은 본인인증을 마친 회원만 합니다.** 앞의 회원(옛 공짱에서 본인인증 없이 온 회원)에게는 `Member` 문이 `403` `not_verified` 로 답합니다. 먼저 물을 것 하나는 `GET /v1/me/standing` 의 `ask_first` 가 정하고 웹은 그 화면으로 보냅니다.
- **본인인증은 한 사람에 한 번입니다.** 받은 값은 모두 회원의 열쇠로 잠가 할 때마다 한 줄(`member.identity_record`)로 남기고, 이름과 휴대폰 번호는 회원의 연락처(`member.contact_version`)가 됩니다. 이름이 있는 곳은 거기 하나입니다. 사업자·중개사 신청은 적은 이름을 그 이름과 견주고(`identity::name_is`), 합류는 그 이름을 그대로 씁니다. 이름이나 번호를 바꿨거나(`name_differs`) 본인인증한 이름이 없는 회원(`not_verified`)만 `POST /v1/me/identity` 로 다시 합니다. 사장의 시험 회원(`synthetic_member.kind = temporary`)은 표시가 본인인증을 대신합니다(`load` 는 아닙니다). 국세청·명부·직원 확인은 똑같이 합니다.
- **로그인할 이메일과 비밀번호는 본인인증한 사람이 정합니다**(`src/account.rs`). 가입, 아이디 찾기, 비밀번호 다시 정하기, 이메일 바꾸기가 한 길입니다: 본인인증(`POST /v1/sign-in/identity`)을 끝내면(`…/finish`) 그 CI 의 회원을 찾거나 동의한 판으로 새로 만들고, 10분짜리 증거로 둘을 정합니다(`POST /v1/sign-in/password/new`). 증거는 시작한 브라우저에서만 쓰입니다. 이메일 하나는 한 회원의 것이고(`member.member.sign_in_email`), 비밀번호는 Zitadel 이 갖습니다. Zitadel 은 회원을 번호로만 압니다. 회원에게 메일은 보내지 않습니다.
- 틀린 비밀번호(`member.password_try`): 1분에 10번, 하루에 100번까지 셉니다. 한 번이라도 들어온 브라우저(`known_browser`)는 제 셈을 따로 갖고, 나머지는 이메일마다 함께 셉니다. 그래서 남이 일부러 틀려도 회원은 쓰던 브라우저에서 들어옵니다. 막힌 브라우저도 비밀번호를 다시 정하면 바로 들어오고, 그 앞에 들어왔던 브라우저들은 모르는 브라우저가 됩니다. 셈은 하루가 지나면 지웁니다. 로그인 서버의 화면에서 들어오는 직원도 같은 셈입니다(`src/hosted_sign_in.rs`. 그 화면은 한 번 친 것을 두 번 물어 1분에 20번까지): 로그인 서버가 비밀번호나 코드를 보기 앞에 여기에 묻고, 답이 없으면 보지 않습니다. 적은 값은 읽지 않습니다.
- 접속 기록(`member.access_record`): 로그인은 끝날 때 저절로, 로그아웃은 웹이 알려 줄 때(`POST /v1/sign-out`) 한 줄씩 쌓입니다. 때와 로그인 번호만 남기고, 탈퇴와 상관없이 2년 뒤에 지웁니다. 남기지 못해도 로그인은 됩니다.
- 거절은 회원마다 하루 상한(계약 `x-member.claims`)에 세고 감사 기록에 남습니다. 본인인증 어댑터가 없으면 가입과 본인인증 다시 하기만 503 입니다.
- 헬스: `/healthz`

## 약관과 동의

이용약관·개인정보 수집·이용(필수)과 제3자 제공·마케팅 수신(선택)은 모두 **판**입니다. 판의 정본은 이 서비스의 DB(`member` 스키마) 하나이고, 직원이 더니어 「약관」 화면에서 씁니다(사장 2026-12-20: 어드민에서 관리, 버전이 올라가는 대기업식).

| 단계 | 하는 곳 |
| :--- | :--- |
| 새 판 작성 | 더니어에서 직원이 초안을 씁니다(`POST /v1/staff/terms`). 고칠 때마다 개정이 하나씩 쌓이고 앞 개정은 남습니다(`…/revisions`) |
| 검토·승인 | 직원이 승인합니다(`…/decision`). 직원이 한 명이라 그 개정을 쓴 사람도 승인합니다(사장 12-21). `【확인 필요】`·법률 검토 전 표시가 남은 판은 승인되지 않습니다. 철회하면 초안이 끝납니다 |
| 시행일 예약 | 판의 `effective_from`(오늘 이후만). 승인 즉시 게시되어 시행일 전에는 `GET /v1/terms/versions` 에 예정 판으로 보입니다(변경 공지: 7일 전, 중대한 변경은 30일 전) |
| 게시 | 시행일이 되면 그 종류의 지금 판(`GET /v1/terms`). 게시된 판·개정·결정은 고치거나 지울 수 없습니다(DB 트리거가 거절), 바꾸려면 새 초안과 새 `terms_id` |
| 동의 | 회원의 동의·철회는 판 id 에 쌓이고(`member.consent`, 덧붙이기만), 지금의 답은 한 줄(`member.consent_answer`)입니다. 필수 종류는 탈퇴로만 끝납니다 |
| 다시 묻기 | `major: true` 판은 옛 판의 동의를 잇지 않아 `GET /v1/me/consents/actions/membership` 이 다음 로그인 때 묻습니다. 가벼운 변경은 바로 앞 판의 답을 잇습니다. 제3자 제공 판은 언제나 중대한 변경입니다 |
| 기록 | 초안·개정·승인·철회는 감사 기록(`terms.draft`·`terms.revise`·`terms.approve`·`terms.withdraw`)에 남습니다 |

- 권한: 직원 프로젝트의 토큰(`FOUNDATION_PLATFORM_MEMBER_API_STAFF_AUDIENCE`, 회원 토큰과 따로 검증)이 계약 `x-member.terms_staff` 역할을 가질 때만. 더니어가 직원 세션의 토큰을 API 엣지로 옮깁니다.
- 판의 모양 검사는 서비스와 DB(`member.consent_terms_draft` 의 CHECK) 둘 다 합니다. 게시는 승인된 개정과 같은 판만 들어갑니다(트리거).
- 첫 초안 넷(법률 검토 전, 옛 공짱 약관 2026-05-07 바탕, 보관 기간은 `config/privacy-retention.contract.json` 과 같음)은 마이그레이션 `20261223090000_…` 이 한 번 넣었습니다. 그 뒤로는 더니어에서만 고칩니다.

## 회원 정지

직원이 회원을 정지하는 길은 `POST /v1/staff/members/{member_id}/suspension` 하나, 푸는 길은 `…/suspension/end` 하나입니다. 정지에는 까닭(`rule`, 회원에게 보임)과 메모(회원에게 안 보임)를 적고, 끝나는 때(`until`)를 둘 수 있습니다.

- 끝나는 때가 지나면 저절로 풀립니다. 도는 일은 없고, 읽을 때마다 지금 시각과 견줍니다.
- 요청마다 "이 로그인의 회원이 누구인가"에 답하는 곳은 뷰 `member.signed_in` 하나입니다. 탈퇴, 정지, 본인인증 앞, 활동 가운데 지금의 하나(`standing`)를 말하고, 회원 서비스와 매물 서비스의 문이 요청마다 읽습니다. 정지하면 다음 요청부터 두 서비스가 `403` `suspended` 로 답합니다.
- 그 회원의 매물도 다음 읽기부터 아무에게도 안 보입니다. 매물 서비스의 보임(`src/visible.rs`)이 이 뷰와 `member.organization_open` 을 읽을 때마다 봅니다. 사무소와 사업자의 매물은 그 조직의 것이라 거기에 활동하는 사람이 남아 있으면 그대로 보입니다. 정지를 풀면 다시 보입니다.
- 정지된 회원도 로그인합니다. Zitadel 사용자는 건드리지 않습니다. 로그인해서 까닭과 끝나는 때(`GET /v1/me/standing`), 내 정보, 동의를 보고 탈퇴할 수 있습니다. 이런 경로는 `MemberEvenSuspended` 문이나, 본인인증 앞의 회원도 들이는 `Joined` 문으로 엽니다.
- 결정마다 판 하나(`member.member_suspension`: 누가, 언제, 까닭, 메모)가 쌓이고, 감사 기록에는 판 번호만 남습니다. 권한은 계약 `x-member.suspension_staff` 역할입니다.

## 사업자 신청이 끝나지 않을 때

주소의 자리를 기다리는 것은 중개사무소로 보이는 신청뿐입니다: 상호에 중개 낱말이 있거나, 같은 이름의 대표가 있는 중개사무소가 같은 시군구에 있을 때(`src/claim/rules.rs` 의 `needs_its_place`). 시군구는 데이터 API 의 주소 찾기에 묻고, 답이 없거나 주소에 오늘 이름의 시군구가 적혀 있지 않으면 기다립니다. 나머지는 몇 초 안에 끝납니다. 몇이 기다렸는지는 `a claim was decided` 줄의 `placed` 로 셉니다(`false` 가 바로 정한 것).

국세청이 확인한 신청이 30분 넘게 "확인 중"이면 신청마다 한 번 ERROR 한 줄을 남깁니다(`src/claim/decide.rs` 의 `late`). 서비스가 다시 뜨면 한 번 더 남깁니다. 명부에 오르기를 기다리는 중개사무소는 며칠이 걸릴 수 있어 세지 않습니다. Slack 에는 "회원 서비스에 ERROR 줄이 있다"로만 옵니다.

1. 로그에서 `a claim is still not decided` 줄을 찾습니다. `placed` 가 `false` 면 주소의 자리를 찾는 레인 `real_estate_broker_lookup_load` 가 안 돌았거나 실패한 것입니다. 그 레인의 실행을 봅니다.
2. `true` 면 자리는 찾았는데 결정을 못 한 것입니다. 같은 `claim_id` 의 `a claim was not decided` 줄에 까닭이 있습니다. 그런 줄이 없으면 사업자등록증을 아직 읽는 중입니다.

## 직원이 회원을 너무 많이 볼 때

직원이 무엇을 읽든 감사 기록이 하나 남습니다. 어느 길로, 어느 대상의 번호를, 누구의 값이 열렸는지만 적고 내용은 적지 않습니다. 남기는 것은 직원의 문이고(`service-shell`), 남기지 않는 길은 등록할 때 까닭을 적습니다(문서의 `x-unrecorded-because`). 회원의 값이 열렸으면 그 자리에서 셉니다(`src/staff.rs` 의 `tell_of_many`). 한 사람이 한 시간에 연 회원이 60명을 넘거나, 하루에 본 회원이 목록의 이름까지 300명을 넘으면 ERROR 한 줄을 남깁니다. 막지는 않습니다. Slack 에는 "회원 서비스에 ERROR 줄이 있다"로만 옵니다.

1. 로그에서 누구인지 봅니다: `a staff member saw more members than work shows anyone` 줄의 `staff`(직원 번호), `members`(몇 명), `within`(`hour`·`day`). 무엇을 보았는지는 그 직원의 감사 기록에 있습니다.
2. 그 직원에게 본인이 한 일인지 묻습니다.
3. 본인이 아니면 더니어의 직원 화면에서 그 계정을 내보냅니다. 다음 요청부터 더니어에 못 들어옵니다.

직원이 보는 새 화면은 감사 기록의 `member_id` 나 `member_ids` 에 누구를 보여 주었는지 적습니다. 안 적으면 세지 않습니다.

## 탈퇴

`DELETE /v1/me` 가 지우기 원장(감사 버킷)에 탈퇴를, `member.member_version` 에 탈퇴 판을 남기면 그 회원은 바로 없는 사람입니다. 정보는 `config/privacy-retention.contract.json` 의 `after_leave_days` 동안 두었다가 매일 도는 지우기 실행(`orchestration/foundation_dagster/privacy.py`)이 지웁니다.

- 두는 동안은 손님 화면과 직원 화면 어디에도 보이지 않아야 합니다. 새 조회는 `member.acting_member` 를 쓰거나 `left_at IS NULL` 을 겁니다. 소속은 `…_membership_current` 뷰가 이미 뺍니다.
- 그동안 같은 사람은 새 회원으로 가입하지 못합니다(`409` `leaving`). 본인인증과 로그인이 아직 그 회원의 것입니다. 로그인은 그대로 되고, 언제까지 돌아올 수 있는지(`GET /v1/me/standing`)를 듣습니다. 본인확인을 하고 돌아오는 길은 `POST /v1/me/return` 하나이고, 지우기가 시작된 뒤에는 `409` `erasing` 입니다. 매물은 떠날 때 그대로이고(그동안 조직에 남은 사람이 없으면 안 보일 뿐입니다) 지운 인감증명서는 돌아오지 않으며, 정지는 그대로 이어집니다.
- 원장은 회원마다 번호가 붙은 기록(탈퇴·복귀·지우는 중)이고, 번호가 가장 큰 것이 정본입니다. 회원을 바꾸는 쪽은 그 회원을 잠그고, 최근 기록을 읽고, 다음 번호를 쓴 뒤 DB 를 맞춥니다. "지우는 중" 뒤에는 아무것도 오지 않아 되살릴 수 없습니다.
- 지우기 실행은 날마다 DB 를 원장에 맞춥니다. 원장에만 적히고 DB 저장이 실패한 것도, 백업에서 되살린 DB 도 이렇게 맞습니다. 원장이 답하지 않은 회원은 건드리지 않고 실행을 실패로 끝냅니다.
- 날은 원장의 최근 탈퇴 시각부터 셉니다. 백업에서 되살려도 날이 바뀌지 않습니다.
- 계약의 `at_once` 서류(주민번호가 있는 인감증명서)는 기간을 기다리지 않고 탈퇴 다음 실행에서 지웁니다.
- 탈퇴한 회원이 바로 지워 달라고 하면 직원이 손 실행에 회원 번호를 줍니다. 번호가 원장에 없으면(아직 탈퇴하지 않았으면) 아무것도 지우지 않고 실패합니다. 누가 시켰는지는 감사 기록 `member.erase` 에 남습니다. 성공한 손 실행은 하루 한 번이라 같은 날 요청은 한 번에 모읍니다. `ordered_by` 는 워크플로가 실행한 사람의 번호로 채웁니다.

```bash
gh workflow run prod-check.yml -R perfectory-inc/perfectory-ops -f check=launch-run \
  -f args='{"lane":"privacy_erasure","reason":"본인 요청","erase_now":["<member_id>"]}'
```

## 문의함

고객이 문의 주소로 보낸 메일을 직원이 더니어 「문의함」 화면에서 읽습니다(`GET /v1/staff/inquiries`, `GET /v1/staff/inquiries/{inquiry_id}`).

- 원문은 비공개 버킷에 한 벌만 있습니다. Amazon SES 가 받아 스팸·바이러스를 검사하고 그대로 넣으며, 이 서비스는 직원이 볼 때 읽을 뿐 DB 에 옮기지 않습니다(`FOUNDATION_PLATFORM_MEMBER_API_INQUIRIES`, 없으면 503).
- 보관: 받은 날부터 3년(`config/privacy-retention.contract.json` 의 `dispute_record`). 버킷의 수명 규칙이 지웁니다.
- 권한: 계약 `x-member.inquiry_staff` 역할만. 목록과 읽기마다 감사 기록에 메일 id 만 남습니다.
- 끝냄: 직원이 메일마다 끝냈다고 적거나 되돌립니다(`PUT /v1/staff/inquiries/{inquiry_id}/done`). 적는 것은 메일 id 와 받은 때, 직원, 때뿐이고, 메일이 지워지는 날 함께 지워집니다.
- 본문은 글자로만, 첨부는 이름과 크기만 보입니다. 바이러스 검사를 통과하지 못했거나 계약의 `x-member.inquiry_mail.max_bytes` 를 넘는 메일은 내용을 열지 않습니다.
- 받을 주소는 `config/aws-platform.contract.json` 의 `member_api.inquiry.address` 하나입니다. 그 도메인의 메일은 모두 SES 로 오므로 다른 메일함을 쓰는 도메인은 고르면 안 됩니다. 답장은 직원이 회사 메일로 합니다.
