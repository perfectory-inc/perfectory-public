# ADR 0664: 회원·중개사무소·연락처는 회원 계약 하나에 선언하고 그 서비스만 닿는 스키마에 두며, 중개사무소는 중개사 명부를 가리킨다 (데이터 API 3영역)

- Status: Accepted — 코디네이터 2026-12-18. 스레드 4의 3영역 설계 메모(`orca-coord/data-api-domain3-memo.md`)를 받아 정했다. ① 연락처는 `Contact` 자원 하나이고, 회원은 `member_id` 를 가진 Contact 다(CRM 표준). ② 첫 조각은 `GET /v1/members/me`, `GET /v1/brokerages/{id}`, 매물 쓰기가 묻는 사무소 소속 검사다. 중개사 명부는 이미 있는 명부(ADR-0550)를 다시 쓰고 복사본을 만들지 않는다. ③ 실데이터 fixture 에 개인정보를 쓰지 않는다. 사장 2026-12-18: ④ 옛 공짱 회원은 매물 이전과 같은 틀로 옮긴다. 출시 전에는 몇 번이든 지우고 다시 가져오고, 출시 때 마지막으로 옮긴 뒤 이전 코드를 지운다. 옛 계정(673325085549)의 배포와 설정은 건드리지 않는다. ⑤ 동의는 법인마다 따로 받지 않는다. 제3자 제공 동의 하나에 받는 자(법인명)·목적·항목·보유 기간을 나열하고, 받는 자가 늘면 다시 받는다.
- Date: 2026-12-18
- Builds on: [ADR-0655](./0655-one-api-platform-one-gateway-one-openapi-document-one-key-system-with-three-domains-and-scoped-keys.md)(API 플랫폼 하나, 도메인 셋: 3영역은 격리된 서비스·DB, 받는 법인의 동의, 모든 접근 감사), [ADR-0658](./0658-listing-fields-are-declared-once-in-a-listing-contract-and-the-store-the-filters-and-the-api-schema-follow-it.md)(매물은 사람을 `owner_member_id`·`brokerage_id` 로만 가리키고, 중개사의 소속은 3영역이 답한다), [ADR-0550](./0550-a-broker-sign-up-is-checked-against-a-postgres-roster-loaded-by-changed-office-and-a-miss-asks-vworld-live.md)(중개사 명부), [ADR-0569](./0569-every-change-to-the-platform-is-one-hash-chained-audit-event-keyed-by-the-staff-account-and-dawneer-shows-it-and-proposes-config-changes-as-pull-requests.md)(감사 사슬)

## 맥락

| 사실 | 근거 |
|---|---|
| 공짱의 회원은 `"user"` 표 하나다. 이메일은 평문이고, 휴대폰은 해시다. 사업자번호·중개사 자격번호·역할 배열·마케팅 동의 시각이 같은 행의 열이다. 중개사무소라는 개념은 없다 | `products/gongzzang/migrations/20260719000102_core_tables.sql` |
| 전국 중개사무소와 소속 중개사의 명부는 이미 플랫폼에 있다: `catalog.real_estate_broker_office`·`_member`. 덧붙이기만 하고, 현재 행은 `retired_by_load_id IS NULL` 이다. 사무소 키는 (시군구, 등록번호)다. 정본은 Silver 표이고, 이 명부는 Silver 에서 다시 만들 수 있다 | ADR-0550, `migrations/20261112090000_a_broker_sign_up_is_checked_against_the_roster.sql` |
| 매물 계약은 사람을 id 로만 가리킨다. 쓰기는 "이 회원이 이 사무소 소속인가"를 3영역에 묻기로 했지만, 답할 곳이 아직 없다 | ADR-0658 §3·§6 |
| 플랫폼의 Zitadel 토큰 검증기는 영역마다 하나다. 플랫폼 영역의 것은 foundation-api 안에 있고, 직원·서비스 토큰만 받는다(`principal_kind` claim 필수) | `tools/token-verification.contract.json`, `services/foundation-api/src/identity_token_verifier.rs` |
| 플랫폼 RDS 인스턴스는 하나이고, `foundation` 데이터베이스 안의 역할은 런 전체가 쓰는 런타임 역할(`foundation_api`)과 그 역할을 물려받는 역할들이다 | `config/aws-platform.contract.json` `database`, `infra/aws/foundation-bootstrap.sql` |
| 개인정보보호법 제17조: 제3자에게 줄 때는 받는 자, 받는 자의 이용 목적, 항목, 보유·이용 기간, 거부할 권리와 거부의 불이익을 알리고 동의를 받는다. 이 가운데 하나라도 바뀌면 다시 받는다 | 개인정보 보호법 제17조 제2항 |

## 결정 — 끝 모습

### 1. 정본의 경계

| 질문 | 정본 |
|---|---|
| 이 요청은 누구인가, 로그인 수단 | Zitadel. 서비스는 표준 claim(`sub`, `aud`, `iss`, `exp`, 역할)만 읽는다 |
| 회원·연락처·사무소·소속·동의·문의 | 3영역 스키마 `member`(플랫폼 RDS `foundation` 데이터베이스 안) |
| 사무소의 공식 사실(상호, 등록번호, 영업 상태, 소속 중개사의 자격) | 중개사 명부(ADR-0550). 3영역은 사무소를 (시군구, 등록번호)로 가리키기만 하고, 그 사실을 복사하지 않는다 |
| 직원 권한 | Zitadel 역할 claim. 공짱 `"user"`.roles 는 옮기지 않는다 |

- 회원과 Zitadel 은 `zitadel_sub` 하나로만 잇는다. 이메일은 키가 아니다.
- 다른 영역은 3영역을 id 로만 가리킨다: `member_id`, `contact_id`, `brokerage_id`. 장소는 `place_id` 로 가리킨다. 주소는 복사하지 않는다.

### 2. 회원 계약 하나

- 정본은 `platforms/foundation-platform/config/member.contract.json` 이다. JSON Schema 2020-12 문서이고, 자원마다 `$defs` 하나다: `Member`, `Contact`, `Brokerage`, `BrokerageMembership`.
- 속성마다 `x-member.pii` 가 있다: `none`(개인이 아님), `contact`(연락처), `identity`(사람이나 사업자를 가리키는 번호), `sensitive`(법이 따로 지키는 것). 등급이 없는 속성은 계약 시험이 거절한다.
- 생성물은 매물 계약과 같다. OpenAPI 문서 `docs/openapi/member.v1.json` 의 스키마는 계약 자체다(`x-` 키와 메모를 뺀다). 서비스의 `export-member-openapi` 가 쓰고, 시험이 커밋된 문서와 견준다. API 앞단(api-edge)은 그 문서에 적힌 경로만 낸다.
- 계약의 `pii` 가 `none` 이 아닌 속성 목록은 로그 가림과 레이크하우스 금지의 입력이다(§5).

### 3. 자원

| 자원 | 무엇 | 열리는 조건 |
|---|---|---|
| `Member` | 로그인하는 사람 하나. `member_id`, 회원 종류(`person`·`company`), 대표 연락처 `contact_id`, 가입·탈퇴 시각 | 본인만(`GET /v1/members/me`, 로그인 토큰) |
| `Contact` | 연락할 수 있는 사람 하나. 이름·이메일·전화(`pii: contact`). 회원이면 `member_id` 를 갖고, 회사 담당자처럼 회원이 아닌 사람은 갖지 않는다 | 본인, 그리고 동의한 받는 자의 키(`customers:read`, 뒤 조각) |
| `Brokerage` | 플랫폼에 들어온 중개사무소 하나. `brokerage_id` 와 명부 키(시군구, 등록번호). 응답은 명부의 현재 행에서 상호·영업 상태를 읽어 붙인다 | 공개(`brokerages:read`). 법정 게시 정보뿐이다 |
| `BrokerageMembership` | 회원 하나가 사무소 하나에 속함: 역할(대표·소속 공인중개사·중개보조원), 명부의 어느 중개사 행으로 확인했는지 | 공개는 `member_id` 와 역할만. 이름은 명부에 있고 응답에 싣지 않는다 |

- `brokerage_id` 는 UUID v7 이다. 명부의 행 id 는 적재마다 바뀌므로 쓰지 않는다. (시군구, 등록번호) 하나에 `brokerage_id` 하나다(유일 색인).
- 명부에서 사무소가 사라지거나 휴업·폐업이 되면, 응답은 명부의 그 상태를 그대로 싣는다. 3영역 행은 지우지 않는다.

### 4. 저장소: 서비스 역할만 닿는 스키마

- 플랫폼 RDS `foundation` 데이터베이스 안의 스키마 `member` 다. 매물(ADR-0658 §9)과 같다: 새 인스턴스도 새 데이터베이스도 없고, 같은 마이그레이션(`platforms/foundation-platform/migrations/`)이 만든다.
- 이 스키마에 권한이 있는 역할은 서비스 역할 `foundation_member` 하나다. 플랫폼의 다른 역할(런타임·발행·직원·매물)에는 아무 권한도 주지 않는다. 그래서 레인 런은 버그로도 회원 데이터를 읽지 못한다. 권한 파일을 읽는 시험이 이것을 지킨다(조각 2).
- 서비스 역할이 `member` 에서 가진 권한은 SELECT·INSERT 다. 덮어쓰지 않고 판을 덧붙인다(ADR-0658 §4 와 같다). 예외는 §5 의 지우기 하나다. 스키마 밖에서는 두 가지만 한다: 명부 두 표의 SELECT, 그리고 감사 출처 `member` 의 `audit.append`.
- 데이터베이스를 따로 두지 않는 이유: 같은 인스턴스이므로 마스터와 마이그레이션 역할은 어느 쪽이든 읽는다. 격리를 정하는 것은 역할의 권한이다. 같은 데이터베이스여야 개인정보 읽기와 그 감사 사건이 한 트랜잭션에 들어간다(§5: 감사를 못 쓰면 응답도 없다). 명부도 복사 없이 같은 문장에서 조인한다.
- 연락처·식별 번호 열은 열 단위로 암호화한다(KMS 데이터 키). 찾는 데 쓰는 전화번호는 키를 건 해시를 옆에 둔다. 실제 개인정보가 들어오기 전(§7 의 옛 회원 가져오기 전)에 들어간다.

### 5. 개인정보 경계와 감사

| 어디 | 가도 되는 것 | 가면 안 되는 것 |
|---|---|---|
| 공개 저장소(fixture·시험·예시) | 합성 id, `example.com` 이메일, `010-0000-0000` 꼴 번호 | 실제 이름·전화·이메일·사업자번호·주소, 실제 회원 내보내기 |
| 로그·추적 | `member_id`, 요청 id, 범위, 결과 코드 | 계약의 `pii` 가 `none` 이 아닌 값, 요청·응답 본문 |
| 레이크하우스·outbox 사건 | id 와 개인이 아닌 상태 변화(가입·탈퇴 시각, 회원 종류, 소속) | 연락처, 식별 번호, 문의 내용 |
| 매물(2영역) | `owner_member_id`, `brokerage_id` | 사람의 이름·연락처(매물 계약 시험이 이미 막는다) |

- **읽기도 감사한다.** `pii` 가 `none` 이 아닌 값을 돌려준 응답마다 감사 사슬에 사건 하나를 쓴다: 출처 `member`, 행위자(회원 id 또는 키), 대상 id, 돌려준 속성 묶음. 감사 행을 쓰지 못하면 그 응답은 `503` 이다(개인정보를 감사 없이 내보내지 않는다).
- **탈퇴와 덧붙이기.** 탈퇴하면 그 사람의 연락처·식별 번호 열을 모든 판에서 빈 값으로 지운다. 이것이 덧붙이기의 유일한 예외다. 법이 지우라는 값이기 때문이다. 탈퇴 사건과 id 는 남는다. 레이크하우스에는 처음부터 개인정보가 없으므로 지울 것이 없다.

### 6. 동의: 제3자 제공 동의 하나

- 동의 원장(`member.consent`)의 한 행은 회원 하나가 동의서 판 하나에 준 동의 또는 철회다. 덧붙이기만 한다.
- 동의서 판(`member.consent_terms`)이 받는 자(법인명), 받는 자마다 목적·항목·보유 기간, 거부할 권리와 그 불이익을 나열한다. 판은 계약 파일 하나(`config/member-consent-terms.contract.json`)에 쓰고, 마이그레이션 없이 판을 더한다.
- 받는 자·목적·항목·기간 가운데 하나라도 바뀌면 새 판이다. 옛 판의 동의는 새 판의 동의가 아니다. 그래서 받는 자가 늘면 다시 받는다.
- 열리는 조건: 받는 자의 키(`customers:read`)는 법인 하나에 묶인다. 고객의 연락처는 그 고객이 그 법인을 나열한 현재 판에 동의했고 철회하지 않았을 때만 응답에 들어간다. 아니면 그 고객은 없는 것처럼 보인다. 새날(모회사)도 받는 자 가운데 하나이고, 같은 검사를 받는다.
- 마케팅 수신 동의는 제3자 제공과 다른 동의다. 같은 원장에 종류를 달리해 쓴다.

### 7. 옛 공짱 회원 가져오기(일회성, 다시 돌릴 수 있음)

- 매물 가져오기(ADR-0658)와 같은 틀이다. 무엇을 버리고 무엇의 이름을 바꾸는지는 `config/gongzzang-member-import.contract.json` 하나에 있다. 계약이 모르는 필드가 하나라도 있으면 실행이 실패한다. 쓴 뒤에는 다시 읽어 행마다·필드마다 견준다.
- 출시 전에는 몇 번이든 돌린다. 한 번 돌릴 때마다 지난번에 가져온 행을 모두 지우고 처음부터 다시 가져온다(가져온 행은 출처 표시로 가려낸다). 출시 때 마지막으로 한 번 돌리고, 그 뒤 이전 코드와 계약을 지운다(`one-off: 옛 공짱 회원 이전 완료`).
- 옛 계정(673325085549)의 배포와 설정은 건드리지 않는다. 회원 데이터는 공개 API 가 없으므로 읽는 길은 사장이 넘겨주는 사본 하나다. 어떤 사본인지(스냅숏 공유 또는 내보낸 파일)는 사장의 답으로 정하고, 이 ADR 의 덧붙임으로 적는다.
- 옛 회원의 동의는 옛 행이 증명하는 것만 옮긴다(마케팅 동의 시각). 제3자 제공 동의는 옮기지 않는다. 옛 공짱 약관은 이 법인들을 나열하지 않았기 때문이다. 가져온 회원은 새 동의서에 동의하기 전까지 아무 받는 자에게도 열리지 않는다.
- 옛 비밀번호와 소셜 연결은 가져오지 않는다. 로그인은 Zitadel 의 일이다.

### 8. 권한과 토큰

- `GET /v1/members/me`: 로그인 토큰 하나로 연다. 토큰의 `sub` 가 `zitadel_sub` 인 회원이다. 회원 행이 없으면 `404` 다.
- `GET /v1/brokerages/{brokerage_id}` 와 소속 검사: 공개 읽기다(`brokerages:read`).
- 토큰 검증은 플랫폼 영역의 검증기 하나가 한다. foundation-api 안의 검증기를 라이브러리 크레이트 `crates/identity/foundation-identity-token` 으로 옮기고, foundation-api 와 이 서비스가 함께 쓴다. 회원 토큰에는 `principal_kind` 가 없으므로, 검증기는 직원·서비스 토큰과 회원 토큰을 따로 묻는 두 길을 낸다. `tools/token-verification.contract.json` 의 경로를 옮긴 자리로 고친다.

### 9. 서비스

- `platforms/foundation-platform/services/foundation-member-api` 하나다. 매물 API 와 같은 모양으로 배포한다: 항상 켜진 작업 하나(서비스와 cloudflared), 터널만이 들어오는 길, api-edge 가 OpenAPI 문서의 경로만 앞에서 낸다.

## 결정 — 짓는 순서

각 조각은 위 끝 모습의 일부를 그대로 짓는다. 뒤 조각이 앞 조각의 구조를 바꾸지 않는다.

| 조각 | 짓는 것 | 끝 모습에서 |
|---|---|---|
| 1 (이 ADR 과 함께) | 계약(`Member`·`Contact`·`Brokerage`·`BrokerageMembership`), `member` 스키마 마이그레이션, 서비스: `GET /v1/members/me`, `GET /v1/brokerages/{id}`, `GET /v1/brokerages/{id}/members/{member_id}`(소속 검사), OpenAPI 문서, 검증기 라이브러리 | §1·§2·§3·§4(저장 모양)·§8 |
| 2 | 배포: 서비스 역할과 그 권한, 권한 시험, 서비스 작업과 터널, api-edge 경로, 감사 출처 `member` 와 읽기 감사 | §4·§5 감사·§9 |
| 3 | 가입과 사무소 들기: 회원 만들기, 명부로 확인한 뒤 사무소와 소속 만들기(foundation-api 의 명부 확인과 같은 규칙) | §3 |
| 4 | 열 단위 암호화, 옛 공짱 회원 가져오기(사장이 정한 사본으로), 그림자 대조 | §4 암호화·§7 |
| 5 | 동의서 판과 동의 원장, `customers:read`(받는 자 키, 동의 검사) | §6 |
| 6 | 문의·관심·알림, 공짱 `"user"` 경로를 이 서비스로 옮기고 공짱은 BFF | §1 |

## 결과

- 매물 쓰기(ADR-0658 조각 4)는 소속을 묻는 곳을 얻는다. 매물 서비스는 쓰기 때 `GET /v1/brokerages/{brokerage_id}/members/{member_id}` 를 부르고, `404` 면 쓰기를 거절한다.
- 회원 데이터는 플랫폼의 다른 역할이 닿지 못하는 스키마에 있다. 비용은 같은 데이터베이스이므로 저장소 몫으로는 0이고, 서비스 작업이 매물 API 와 같은 크기면 한 달 약 8.3달러, 비밀 하나가 0.40달러다.
- 탈퇴 지우기는 덧붙이기 원칙의 예외로 이 ADR 에 적는다. 다른 곳에 예외를 더하지 않는다.
- 열린 것: 옛 회원 사본의 종류(사장), 동의서 문구(법무), 기업 고객의 회사 자원(`Company`)은 조각 5 와 함께 정한다.
