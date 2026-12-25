-- Terms versions are written and approved in the console, and the member service's store is their one source (the
-- owner, 2026-12-20: managed in the admin, versions going up as a large company's do). A staff member's draft is kept
-- as revisions only ever added to; another staff member approves one revision, never its own writer's, and the
-- approval publishes it as a version on its effective date (consent_terms_current takes it that day). A published
-- version, a revision and a decision are never changed or deleted: the triggers refuse it.
CREATE TABLE member.consent_terms_draft (
    draft_id uuid NOT NULL,
    revision integer NOT NULL CHECK (revision > 0),
    terms_id text NOT NULL CHECK (terms_id ~ '^[a-z0-9][a-z0-9-]{0,62}$'),
    kind text NOT NULL CHECK (kind IN ('terms_of_service', 'privacy_policy', 'third_party', 'marketing')),
    effective_from date NOT NULL,
    body jsonb NOT NULL,
    -- The staff member's subject, or 'import' for the first drafts below: someone must write a revision before approval.
    written_by text NOT NULL CHECK (btrim(written_by) <> ''),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (draft_id, revision),
    -- The version's shape (ConsentTerms of config/member.contract.json): the columns are the body's own values, a
    -- title and a text, recipients for a third-party version, which is always major, and none for any other kind.
    CHECK (
        body ->> 'terms_id' = terms_id
        AND body ->> 'kind' = kind
        AND body ->> 'effective_from' = to_char(effective_from, 'YYYY-MM-DD')
        AND jsonb_typeof(body -> 'major') = 'boolean'
        AND jsonb_typeof(body -> 'recipients') = 'array'
        AND btrim(coalesce(body ->> 'title', '')) <> ''
        AND btrim(coalesce(body ->> 'body', '')) <> ''
        AND jsonb_typeof(body -> 'refusal_right') = 'string'
        AND jsonb_typeof(body -> 'refusal_consequence') = 'string'
        AND CASE WHEN kind = 'third_party'
            THEN (body ->> 'major')::boolean AND jsonb_array_length(body -> 'recipients') > 0
            ELSE jsonb_array_length(body -> 'recipients') = 0 END
    )
);

CREATE VIEW member.consent_terms_draft_current AS
SELECT DISTINCT ON (draft_id) *
FROM member.consent_terms_draft
ORDER BY draft_id, revision DESC;

-- One decision ends a draft: approved (published as terms_id) or withdrawn.
CREATE TABLE member.consent_terms_decision (
    draft_id uuid PRIMARY KEY,
    revision integer NOT NULL,
    decision text NOT NULL CHECK (decision IN ('approved', 'withdrawn')),
    decided_by text NOT NULL CHECK (btrim(decided_by) <> ''),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (draft_id, revision) REFERENCES member.consent_terms_draft (draft_id, revision)
);

CREATE FUNCTION member.refuse_rewrite() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION '% is only ever added to: a change is a new row', TG_TABLE_NAME;
END
$$;

CREATE TRIGGER consent_terms_never_rewritten BEFORE UPDATE OR DELETE ON member.consent_terms
    FOR EACH ROW EXECUTE FUNCTION member.refuse_rewrite();
CREATE TRIGGER consent_terms_draft_never_rewritten BEFORE UPDATE OR DELETE ON member.consent_terms_draft
    FOR EACH ROW EXECUTE FUNCTION member.refuse_rewrite();
CREATE TRIGGER consent_terms_decision_never_rewritten BEFORE UPDATE OR DELETE ON member.consent_terms_decision
    FOR EACH ROW EXECUTE FUNCTION member.refuse_rewrite();

-- A revision is added only to an undecided draft, as the next number.
CREATE FUNCTION member.draft_takes_revision() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM member.consent_terms_decision WHERE draft_id = NEW.draft_id) THEN
        RAISE EXCEPTION 'draft % is decided', NEW.draft_id;
    END IF;
    IF NEW.revision <> coalesce((SELECT max(revision) FROM member.consent_terms_draft WHERE draft_id = NEW.draft_id), 0) + 1 THEN
        RAISE EXCEPTION 'draft % takes revision % next', NEW.draft_id,
            coalesce((SELECT max(revision) FROM member.consent_terms_draft WHERE draft_id = NEW.draft_id), 0) + 1;
    END IF;
    RETURN NEW;
END
$$;

CREATE TRIGGER consent_terms_draft_takes_the_next_revision BEFORE INSERT ON member.consent_terms_draft
    FOR EACH ROW EXECUTE FUNCTION member.draft_takes_revision();

-- Approval is two people's: the latest revision, written by someone (not the import) other than the approver, with
-- nothing left to confirm in it. (The service also refuses a version taking effect before the day it is approved.)
CREATE FUNCTION member.decision_is_two_peoples() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    latest member.consent_terms_draft;
BEGIN
    SELECT * INTO latest FROM member.consent_terms_draft_current WHERE draft_id = NEW.draft_id;
    IF latest.revision IS DISTINCT FROM NEW.revision THEN
        RAISE EXCEPTION 'draft % is decided on its latest revision', NEW.draft_id;
    END IF;
    IF NEW.decision = 'approved' THEN
        IF latest.written_by = NEW.decided_by OR latest.written_by = 'import' THEN
            RAISE EXCEPTION 'draft % is approved by someone other than its writer', NEW.draft_id;
        END IF;
        IF latest.body::text LIKE '%확인 필요%' OR latest.body::text LIKE '%법률 검토 전 초안%' THEN
            RAISE EXCEPTION 'draft % still has a value to confirm', NEW.draft_id;
        END IF;
    END IF;
    RETURN NEW;
END
$$;

CREATE TRIGGER consent_terms_decision_is_two_peoples BEFORE INSERT ON member.consent_terms_decision
    FOR EACH ROW EXECUTE FUNCTION member.decision_is_two_peoples();

-- A version is published only by an approval of a revision saying exactly it.
CREATE FUNCTION member.terms_are_published_by_approval() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM member.consent_terms_decision d
        JOIN member.consent_terms_draft r ON r.draft_id = d.draft_id AND r.revision = d.revision
        WHERE d.decision = 'approved' AND r.terms_id = NEW.terms_id AND r.body = NEW.body
            AND r.kind = NEW.kind AND r.effective_from = NEW.effective_from
    ) THEN
        RAISE EXCEPTION 'terms % is published only by an approved draft', NEW.terms_id;
    END IF;
    RETURN NEW;
END
$$;

CREATE TRIGGER consent_terms_are_published_by_approval BEFORE INSERT ON member.consent_terms
    FOR EACH ROW EXECUTE FUNCTION member.terms_are_published_by_approval();

-- The first drafts: the four documents before legal review, the old Gongzzang terms of 2026-05-07 their base, the periods
-- those of config/privacy-retention.contract.json. 【확인 필요】 marks what the owner and legal review fill in; a staff
-- member writes a revision before anyone can approve one.
INSERT INTO member.consent_terms_draft (draft_id, terms_id, kind, effective_from, body, revision, written_by)
SELECT draft_id::uuid, terms_id, kind, effective_from, body, 1, 'import' FROM (VALUES
    ('01937c00-0000-7000-8000-000000000001', 'terms-of-service-2027-01', 'terms_of_service', DATE '2027-01-18', jsonb_build_object(
        'terms_id', 'terms-of-service-2027-01', 'kind', 'terms_of_service', 'title', '공짱 서비스 이용약관', 'effective_from', '2027-01-18', 'major', true,
        'recipients', '[]'::jsonb,
        'refusal_right', '필수 동의입니다.', 'refusal_consequence', '동의하지 않으면 가입할 수 없습니다.',
        'body', $terms$> **법률 검토 전 초안** — 아직 시행하지 않습니다.

# 공짱 서비스 이용약관

## 제1장 총칙

### 제1조 (목적)

이 약관은 【확인 필요: 회사 법인명】(이하 "회사")이 제공하는 산업용 부동산 정보 제공 및 매물 등록 서비스 "공짱"(이하 "서비스")의 이용과 관련하여 회사와 이용자의 권리, 의무 및 책임사항을 정합니다.

### 제2조 (정의)

1. "이용자"란 서비스에 접속하여 이 약관에 따라 서비스를 이용하는 회원과 비회원을 말합니다.
2. "회원"이란 서비스에 가입한 자를 말하며, 다음과 같이 나뉩니다.
   - 일반회원: 부동산 정보를 열람하거나 매물을 등록·문의하는 개인
   - 중개사회원: 국토교통부 중개사무소 등록 명부로 확인된 중개사무소의 대표 공인중개사, 그리고 그 대표가 소속을 승인한 소속공인중개사·중개보조원
3. "비회원"이란 가입하지 않고 서비스의 일부를 이용하는 자를 말합니다.
4. "매물"이란 회원이 등록한 부동산 거래 대상 정보를 말합니다.
5. "소셜 로그인"이란 회원이 구글·네이버·카카오 등 외부 계정으로 서비스에 로그인하는 방식을 말합니다.

### 제3조 (약관의 게시와 개정)

1. 회사는 이 약관을 서비스 화면에 게시합니다. 지난 판과 시행 예정인 판도 함께 볼 수 있게 합니다.
2. 회사는 「약관의 규제에 관한 법률」, 「정보통신망 이용촉진 및 정보보호 등에 관한 법률」 등 관련 법령을 어기지 않는 범위에서 이 약관을 개정할 수 있습니다.
3. 개정할 때에는 시행일 7일 전부터 개정 내용과 시행일을 공지합니다. 회원에게 불리하거나 중대한 변경은 시행일 30일 전부터 공지하고, 이메일 또는 서비스 안 알림으로 회원마다 따로 알립니다.
4. 중대한 변경은 시행일 이후 첫 로그인 때 회원에게 동의를 다시 받습니다. 동의하지 않는 회원은 이용계약을 해지(탈퇴)할 수 있습니다.

### 제4조 (약관 외 준칙)

이 약관에 정하지 않은 사항은 회사가 공지한 운영정책, 관계 법령 또는 상관례에 따릅니다.

## 제2장 이용계약

### 제5조 (회원가입)

1. 가입은 이용자가 이 약관과 개인정보 수집·이용에 동의하고 소셜 로그인으로 신청하면, 회사가 승낙하여 성립합니다.
2. 만 14세 미만은 가입할 수 없습니다.
3. 회사는 다음 각 호의 신청을 승낙하지 않거나 나중에 이용계약을 해지할 수 있습니다.
   - 타인의 명의나 정보를 도용한 경우
   - 이 약관에 따라 이용 제한된 회원이 다시 가입하려는 경우(탈퇴 후 1년 안)
   - 그 밖에 신청 내용이 사실과 다른 경우

### 제6조 (중개사 인증)

1. 중개사회원이 되려는 회원은 본인인증을 하고 중개사무소 등록번호를 입력합니다. 회사는 본인인증 결과의 실명이 국토교통부 명부의 그 사무소 대표자와 같으면 대표 공인중개사로 인증합니다. 실명은 이 비교에만 쓰고 보관하지 않습니다.
2. 대표가 아닌 소속공인중개사·중개보조원은 그 사무소 대표가 승인해야 중개사회원이 됩니다.
3. 회사는 부정한 시도를 막기 위해 인증 실패 횟수를 하루 단위로 제한할 수 있습니다.
4. 명부에서 사무소가 폐업·휴업 등으로 바뀌면 중개사회원 자격이 바뀔 수 있습니다.

### 제7조 (회원에 대한 통지)

1. 회사는 회원에게 이메일 또는 서비스 안 알림으로 통지합니다.
2. 불특정 다수에 대한 통지는 서비스 공지로 갈음할 수 있습니다. 다만 회원의 권리·의무에 중대한 영향을 주는 사항은 회원마다 따로 통지합니다.

### 제8조 (이용계약의 종료)

1. 회원은 언제든지 서비스 안에서 탈퇴할 수 있습니다. 회사는 법령에 따른 기간(요청일부터 10일) 안에 처리합니다.
2. 탈퇴하면 개인정보는 개인정보처리방침이 정한 경우를 빼고 지체 없이 파기합니다. 회원이 등록한 매물은 바로 내리고, 법령에 따른 기간이 지난 뒤 지웁니다.
3. 회사는 회원이 제11조의 의무를 어긴 경우 이용계약을 해지할 수 있습니다.

## 제3장 서비스의 이용

### 제9조 (서비스의 내용)

1. 산업용 부동산(공장·창고·토지·지식산업센터 등)의 공공 정보, 지도, 실거래가, 경매·공매 정보 제공
2. 매물 등록·검토·게시와 관심 매물 알림
3. 중개사 인증과 중개사무소 소속 관리
4. 그 밖에 회사가 정하는 서비스

### 제10조 (정보의 성격)

1. 서비스가 보여 주는 공공 정보는 국가·공공기관 등이 제공한 자료이며 참고용입니다. 회사는 정확하게 전달하려고 노력하지만, 원자료의 오류나 갱신 지연에 대해서는 책임지지 않습니다.
2. 매물 정보의 정확성과 적법성은 등록한 회원이 책임집니다. 회사는 사실과 다르거나 법령·운영정책에 어긋나는 매물을 검토하여 게시하지 않거나 내릴 수 있습니다.

### 제11조 (회원의 의무)

회원은 다음 행위를 해서는 안 됩니다.

1. 허위·과장 매물 등록, 타인의 매물 무단 복제
2. 타인의 명의 도용, 중개사 인증 부정 시도
3. 크롤러 등 자동화된 수단으로 서비스의 정보를 대량으로 수집하는 행위
4. 서비스 운영을 방해하는 행위
5. 다른 이용자의 개인정보를 수집·저장·공개하는 행위

### 제12조 (이용 제한)

회사는 회원이 제11조를 어기면 경고, 일시 정지, 영구 정지 순으로 이용을 제한할 수 있습니다. 위반이 중대하면 단계를 건너뛸 수 있습니다. 회원은 제한에 이의를 신청할 수 있습니다.

### 제13조 (서비스의 중단)

회사는 설비 점검·교체·고장, 통신 장애 등이 있으면 서비스를 잠시 중단할 수 있습니다. 미리 공지하며, 부득이한 경우 나중에 공지합니다.

## 제4장 책임과 분쟁

### 제14조 (책임의 한계)

1. 회사는 정보 제공과 매물 게시의 장을 제공하며, 이용자 사이의 거래에 당사자로 참여하지 않습니다. 거래로 생긴 분쟁은 당사자들이 해결합니다.
2. 천재지변 등 불가항력으로 서비스를 제공하지 못한 경우 회사의 책임은 면제됩니다.
3. 회사는 고의 또는 과실로 이용자에게 손해를 입힌 경우 관련 법령에 따라 배상합니다.

### 제15조 (준거법과 관할)

이 약관은 대한민국 법에 따르며, 분쟁은 민사소송법상 관할 법원에서 다룹니다.

## 부칙

- 공고일: 【확인 필요】
- 시행일: 【확인 필요】 (공고일부터 7일 이후)
$terms$)),
    ('01937c00-0000-7000-8000-000000000002', 'privacy-policy-2027-01', 'privacy_policy', DATE '2027-01-18', jsonb_build_object(
        'terms_id', 'privacy-policy-2027-01', 'kind', 'privacy_policy', 'title', '공짱 개인정보처리방침', 'effective_from', '2027-01-18', 'major', true,
        'recipients', '[]'::jsonb,
        'refusal_right', '필수 동의입니다.', 'refusal_consequence', '동의하지 않으면 가입할 수 없습니다.',
        'body', $terms$> **법률 검토 전 초안** — 아직 시행하지 않습니다. 보관 기간도 법무 확인 전입니다.

# 공짱 개인정보처리방침

【확인 필요: 회사 법인명】(이하 "회사")은 「개인정보 보호법」 등 관련 법령을 지키며, 서비스 "공짱"에서 처리하는 개인정보를 이 방침에 따라 다룹니다.

## 제1조 (처리하는 개인정보와 목적)

| 구분 | 항목 | 목적 |
| :--- | :--- | :--- |
| 회원가입(소셜 로그인) | 소셜 계정 식별자, 이름, 이메일 주소, 휴대전화번호(제공된 경우) | 회원 식별, 가입 의사 확인, 연락 |
| 본인인증 | 연계정보(CI)의 해시값(HMAC). CI 자체와 실명·생년월일·성별·통신사는 보관하지 않음 | 중복 가입·부정 이용 방지, 중개사 인증의 본인 확인 |
| 중개사 인증 | 중개사무소 등록번호, 사무소에서의 역할(대표·소속공인중개사·중개보조원). 본인인증 결과의 실명은 명부 대표자명과 비교하는 데에만 쓰고 보관하지 않음 | 중개사회원 자격 확인 |
| 서비스 이용 | 관심 매물·지역, 알림과 읽음 기록, 등록한 매물과 사진, 신고 기록 | 서비스 제공, 분쟁 처리 |
| 자동 수집 | 접속 기록(IP, 시각, 요청), 로그인 세션 쿠키 | 보안, 부정 이용 방지, 장애 대응 |

회사는 비밀번호, 결제 정보, 위치정보, 광고 식별자를 받지 않습니다. 만 14세 미만의 개인정보는 처리하지 않습니다.

## 제2조 (보유 기간과 파기)

개인정보는 목적을 이루면 지체 없이 파기합니다. 회원이 탈퇴를 요청하면 요청일부터 10일 안에 처리합니다(「개인정보 보호법」 제36조). 다만 아래 정보는 표의 기간 동안 따로 보관한 뒤 파기합니다.

| 정보 | 보관 기간 | 근거 |
| :--- | :--- | :--- |
| 연락처(이름·이메일·휴대전화번호) | 탈퇴 시 지체 없이 파기 | 「개인정보 보호법」 제21조 <!-- member_contact --> |
| 관심 매물, 알림, 중개사무소 소속, 인증 실패 기록, 로그인 세션 | 탈퇴 시 지체 없이 파기 | 「개인정보 보호법」 제21조 <!-- member_activity --> |
| 본인인증 기록(CI 해시값) | 탈퇴 시 지체 없이 파기 | 「개인정보 보호법」 제21조 <!-- identity_verification --> |
| 동의·철회 기록(회원 id, 약관 판, 시각) | 탈퇴 후 3년 | 동의 사실의 입증(「개인정보 보호법」 제22조) <!-- consent_record --> |
| 재가입 확인 정보(CI 해시값, 가입 혜택·이용 제한 여부) | 탈퇴 후 1년 | 재가입 제한·부정 이용 방지. 이름·연락처는 남기지 않음 <!-- rejoin_check --> |
| 매물 게시·광고 기록(매물 내용과 사진) | 탈퇴 후 6개월 | 「전자상거래 등에서의 소비자보호에 관한 법률」 시행령 제6조 <!-- listing_advertisement --> |
| 신고·분쟁 처리 기록 | 3년 | 「전자상거래 등에서의 소비자보호에 관한 법률」 시행령 제6조 <!-- dispute_record --> |
| 접속 기록 | 1년 | 「개인정보의 안전성 확보조치 기준」 제8조 <!-- access_record --> |
| 서비스 운영 로그(개인 값 없이 id 만) | 30일 | 장애 대응 <!-- application_log --> |

회원 id 와 탈퇴 시각처럼 개인을 알아볼 수 없는 값만 담은 기록은 파기한 사실을 지키기 위해 남깁니다. <!-- member_anchor --> <!-- staff_access_record -->

**백업**: 회원 탈퇴 등으로 파기한 개인정보는 장애 복구용 데이터베이스 백업에 남을 수 있습니다. 매일 백업은 최대 35일, 매월 1일 백업은 최대 1년 보관한 뒤 자동으로 삭제합니다. 이름·이메일·전화번호는 회원마다 다른 키로 암호화하고 탈퇴하면 그 키를 지우므로, 백업에 남은 연락처도 최대 7일 뒤에는 누구도 읽을 수 없습니다. 백업은 암호화되어 있고 복구 외에는 쓰지 않으며, 백업으로 복구하는 경우 서비스를 다시 열기 전에 파기 기록을 다시 적용해 파기한 정보를 되살리지 않습니다. (법무 확인 전)

파기는 전자 파일은 복구할 수 없는 방법으로 지우고, 종이 문서는 분쇄하거나 소각합니다.

## 제3조 (제3자 제공)

회사는 회원이 따로 동의한 경우와 법령에 근거가 있는 경우에만 개인정보를 제3자에게 제공합니다. 받는 자, 목적, 항목, 보유 기간은 "개인정보 제3자 제공 동의"에 적고, 그 동의가 바뀌면 다시 동의를 받습니다.

## 제4조 (처리 위탁과 국외 이전)

| 수탁자 | 업무 | 보유·이용 기간 |
| :--- | :--- | :--- |
| 나이스평가정보(주) | 본인인증 | 인증을 마칠 때까지 |
| Amazon Web Services, Inc. | 서버 운영과 데이터 저장(서울 리전) | 위탁 계약이 끝날 때까지 |
| Cloudflare, Inc. | 웹 전송(CDN), 매물 사진 저장 | 위탁 계약이 끝날 때까지 |
| Amazon Web Services, Inc.(Amazon SES, 서울 리전) | 알림 이메일 발송 | 발송을 마칠 때까지 |

Cloudflare 로 옮겨지는 정보(접속 기록, 매물 사진)는 국외로 이전됩니다: 받는 자 Cloudflare, Inc., 이전되는 나라 미국, 서비스를 이용할 때 네트워크로 전송되며 그 가운데 일부는 그곳에 저장됩니다. 【확인 필요: 이전 시기·방법과 거부 방법(「개인정보 보호법」 제28조의8)】

소셜 로그인 제공자(구글·네이버·카카오)에게서는 회원이 동의한 범위의 정보만 받습니다.

## 제5조 (정보주체의 권리)

회원은 언제든지 개인정보의 열람, 정정, 삭제, 처리정지와 동의 철회를 요구할 수 있습니다. 서비스 안 "내 정보"·"동의 관리"에서 하거나 아래 개인정보 보호책임자에게 요청할 수 있으며, 회사는 10일 안에 처리합니다.

## 제6조 (안전성 확보 조치)

- 이름·이메일·휴대전화번호는 회원마다 다른 키로 암호화해 저장하고, 탈퇴하면 그 키를 지웁니다.
- 본인인증의 CI 는 해시값(HMAC)으로만 보관합니다.
- 개인정보에 접근하는 직원의 권한을 최소로 두고, 접근할 때마다 바꿀 수 없는 감사 기록에 남깁니다.
- 전송 구간은 암호화(TLS)하고, 백업은 암호화합니다.

## 제7조 (쿠키)

회사는 로그인 상태를 지키는 세션 쿠키만 씁니다. 브라우저 설정에서 쿠키를 거부할 수 있으나, 그러면 로그인이 필요한 기능을 쓸 수 없습니다.

## 제8조 (개인정보 보호책임자)

- 개인정보 보호책임자: 【확인 필요: 성명·직책】
- 연락처: contact@perfectory.io, 1899-2296

개인정보 침해에 대한 신고·상담은 개인정보침해신고센터(privacy.kisa.or.kr, 국번 없이 118), 개인정보분쟁조정위원회(www.kopico.go.kr, 1833-6972)에 할 수 있습니다.

## 제9조 (변경)

이 방침을 바꾸면 시행일 7일 전부터(중대한 변경은 30일 전부터) 서비스에 공지합니다. 지난 판은 서비스에서 계속 볼 수 있습니다.

## 부칙

- 공고일: 【확인 필요】
- 시행일: 【확인 필요】
$terms$)),
    ('01937c00-0000-7000-8000-000000000003', 'third-party-2027-01', 'third_party', DATE '2027-01-18', jsonb_build_object(
        'terms_id', 'third-party-2027-01', 'kind', 'third_party', 'title', '개인정보 제3자 제공 동의 (선택)', 'effective_from', '2027-01-18', 'major', true,
        'recipients', '[{"recipient_id": "unconfirmed", "name": "【확인 필요: 받는 자 법인명】", "purpose": "【확인 필요: 이용 목적】", "items": ["이름", "휴대전화번호", "이메일 주소", "관심 매물·지역"], "retention": "【확인 필요: 보유·이용 기간】"}]'::jsonb,
        'refusal_right', '동의를 거부할 권리가 있습니다.', 'refusal_consequence', '동의하지 않아도 공짱을 그대로 쓸 수 있고, 받는 자에게 연락처가 가지 않습니다.',
        'body', $terms$> **법률 검토 전 초안** — 아직 시행하지 않습니다. 받는 자는 사장 확인 뒤 채웁니다.

# 개인정보 제3자 제공 동의 (선택)

【확인 필요: 회사 법인명】(이하 "회사")은 아래 받는 자에게, 아래 목적으로만 회원의 개인정보를 제공합니다. 받는 자·목적·항목·보유 기간 가운데 하나라도 바뀌면 동의를 다시 받습니다.

| 받는 자 | 이용 목적 | 제공 항목 | 보유·이용 기간 |
| :--- | :--- | :--- | :--- |
| 【확인 필요: 받는 자 법인명】 | 【확인 필요: 예) 산업용 부동산 매물 상담·중개 안내】 | 이름, 휴대전화번호, 이메일 주소, 관심 매물·지역 | 제공받은 날부터 【확인 필요】까지, 또는 회원이 동의를 철회할 때까지 |

## 동의를 거부할 권리와 불이익

회원은 이 동의를 거부할 수 있습니다. 거부해도 공짱의 서비스 이용에는 제한이 없으며, 위 받는 자의 상담·안내만 받지 못합니다.

## 철회

회원은 언제든지 서비스 안 "동의 관리"에서 철회할 수 있습니다. 철회하면 그때부터 받는 자에게 더 제공하지 않으며, 받는 자에게 이미 제공한 정보의 파기를 요청합니다.
$terms$)),
    ('01937c00-0000-7000-8000-000000000004', 'marketing-2027-01', 'marketing', DATE '2027-01-18', jsonb_build_object(
        'terms_id', 'marketing-2027-01', 'kind', 'marketing', 'title', '마케팅 정보 수신 동의 (선택)', 'effective_from', '2027-01-18', 'major', false,
        'recipients', '[]'::jsonb,
        'refusal_right', '동의를 거부할 권리가 있습니다.', 'refusal_consequence', '동의하지 않아도 공짱을 그대로 쓸 수 있고, 소식만 받지 않습니다.',
        'body', $terms$> **법률 검토 전 초안** — 아직 시행하지 않습니다.

# 마케팅 정보 수신 동의 (선택)

【확인 필요: 회사 법인명】(이하 "회사")은 회원이 동의한 경우에만 서비스 소식, 새 기능, 혜택·이벤트 정보를 보냅니다.

## 이용하는 정보

이름, 이메일 주소, 휴대전화번호, 관심 매물·지역

## 받는 방법

서비스 안 알림, 이메일, 문자메시지(SMS·LMS)·카카오 알림톡 가운데 회원이 고른 방법

## 동의를 거부할 권리와 불이익

이 동의는 선택입니다. 거부해도 서비스 이용에는 제한이 없으며, 마케팅 정보만 받지 않습니다.

## 철회

회원은 언제든지 서비스 안 "동의 관리", 이메일의 수신 거부 링크, 고객센터로 철회할 수 있으며, 철회하면 바로 보내지 않습니다. 회사는 수신 동의를 받은 날부터 2년마다 회원에게 수신 동의 여부를 다시 확인합니다(「정보통신망 이용촉진 및 정보보호 등에 관한 법률」 시행령 제62조의3).

## 보유 기간

동의를 철회하거나 탈퇴할 때까지 이용하며, 동의·철회 기록은 개인정보처리방침이 정한 기간 동안 보관합니다.
$terms$))
) AS seed (draft_id, terms_id, kind, effective_from, body);
