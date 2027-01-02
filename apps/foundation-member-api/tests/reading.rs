//! What each kind of paper is read to say, on synthetic papers alone. Its words are laid out as they are printed, or as
//! Textract gave them for photos of drawn papers (`reading/answers.json`): flat, tilted, turned, at an angle, in shade,
//! out of focus, small, creased and curled. None may be read wrong without saying it is to be checked.

mod shared;

use std::collections::BTreeMap;

use foundation_disposable_database::TestResult;
use foundation_member_api::{
    document::{fields, values::Values, Field, Kind},
    papers::{
        numbers,
        reader::Word,
        rows::{rows, Row},
    },
};
use serde::Deserialize;
use shared::words;

/// The confidence below which a value is to be checked (`x-member.certificates.confidence_floor`).
const FLOOR: f32 = 90.0;

fn page(says: &[&str]) -> Vec<Row> {
    rows(words(says), (900.0, 1200.0))
}

fn read(kind: Kind, says: &[&str]) -> Values {
    fields::read(kind, &[page(says)], &[])
}

/// What `says`, a paper of `kind`, is read to say of `field`.
fn told(kind: Kind, says: &[&str], field: Field) -> Vec<String> {
    read(kind, says).of(field).map(str::to_owned).collect()
}

fn are(read: &Values, expected: &[(Field, &str)]) {
    let told: Vec<(Field, &str)> = read
        .values
        .iter()
        .map(|value| (value.field, value.text.as_str()))
        .collect();
    assert_eq!(told, expected);
}

const FULL: &str = "국세청 전자세금계산서 전용 전자우편주소 합성 합성 합성 합성 합성 합성 합성";

#[test]
fn an_individual_certificate_reads_its_fields_and_not_the_birth_date() {
    for representative in [
        "성 명 : 김 예 시",
        "대 표 자 : 김예시",
        "성명(대표자) : 김예시",
    ] {
        let read = read(
            Kind::BusinessCertificate,
            &[
                "사 업 자 등 록 증",
                "( 일반과세자 )",
                "등록번호 : 000-00-00000",
                "상 호 : 예시 금속",
                representative,
                "개 업 연 월 일 : 2015 년 03 월 02 일  생 년 월 일 : 1980 년 01 월 01 일",
                "사업장 소재지 : 예시도 예시시 예시로 1, 2동 3층 401호",
                "사 업 의 종 류 : 업태  제조업          종목  금속가공",
                "                         도매 및 소매업         기계(예시,",
                "                                                      부품)",
                "발 급 사 유 : 신규",
                "2015 년 03 월 05 일",
                FULL,
            ],
        );
        are(
            &read,
            &[
                (Field::RegistrationNumber, "0000000000"),
                (Field::TradeName, "예시 금속"),
                (Field::Address, "예시도 예시시 예시로 1, 2동 3층 401호"),
                (Field::OpenedOn, "2015-03-02"),
                (Field::Representative, "김예시"),
                (Field::Sector, "제조업"),
                (Field::Sector, "도매 및 소매업"),
                (Field::Item, "금속가공"),
                (Field::Item, "기계(예시, 부품)"),
            ],
        );
        assert!(read.unsure(FLOOR).is_empty(), "{read:?}");
    }
}

#[test]
fn a_corporations_number_is_read_on_its_own_label_and_a_persons_never() {
    for (text, number) in [
        ("법 인 등 록 번 호 : 110111-0123456", Some("1101110123456")),
        (
            "개업연월일 : 2020년 1월 9일 법인등록번호 : 110111-0123456",
            Some("1101110123456"),
        ),
        // A person's, masked or whole; a number with no label of its own.
        ("법인등록번호 : 990101-1******", None),
        ("법인등록번호 : 990101-1234567", None),
        ("110111-0123456", None),
    ] {
        let field = Field::CorporateRegistrationNumber;
        let told = told(Kind::BusinessCertificate, &[text], field);
        assert_eq!(told.first().map(String::as_str), number, "{text}");
    }
    // A sole proprietor's empty field takes no other row's.
    let empty = ["법인등록번호 :", "개업연월일 : 2020년 1월 9일"];
    let field = Field::CorporateRegistrationNumber;
    assert!(told(Kind::BusinessCertificate, &empty, field).is_empty());
}

#[test]
fn the_representatives_are_read_spaced_and_each_alone() {
    for (text, names, missing) in [
        ("대 표 자 : 김 예 시", vec!["김예시"], false),
        ("대표자 : 김예시 외 1명", vec!["김예시"], true),
        ("대 표 자 : 김예시, 이예시", vec!["김예시", "이예시"], false),
        ("상 호 : 예시 금속", vec![], false),
    ] {
        let read = read(Kind::BusinessCertificate, &[text]);
        let told: Vec<&str> = read.of(Field::Representative).collect();
        assert_eq!(
            (told, read.representatives_missing),
            (names, missing),
            "{text}"
        );
    }
}

#[test]
fn a_value_too_long_for_its_row_goes_on_under_it() {
    for (first, second, whole) in [
        // Broken inside the building's name, after a part, inside a number, and at a bracket.
        (
            "예시도 예시시 예시로 1, 2층 (예시동, 가나다라에이",
            "비씨디타워)",
            "예시도 예시시 예시로 1, 2층 (예시동, 가나다라에이비씨디타워)",
        ),
        (
            "예시도 예시시",
            "예시로 1, 2층",
            "예시도 예시시 예시로 1, 2층",
        ),
        (
            "예시도 예시시 예시로",
            "1, 2층",
            "예시도 예시시 예시로 1, 2층",
        ),
        (
            "예시도 예시시 예시로 1",
            "23, 2층",
            "예시도 예시시 예시로 123, 2층",
        ),
        (
            "예시도 예시시 예시로 1",
            "(예시동)",
            "예시도 예시시 예시로 1 (예시동)",
        ),
    ] {
        for next in ["본 점 소 재 지 : 예시시 예시길 9", "사 업 의 종 류 :"] {
            let first = format!("사업장 소재지 : {first}");
            let second = format!("                      {second}");
            let says = [first.as_str(), second.as_str(), next];
            let address = told(Kind::BusinessCertificate, &says, Field::Address);
            assert_eq!(address, [whole], "{says:?}");
        }
    }
}

#[test]
fn the_colon_after_a_label_says_nothing_of_how_surely_its_value_was_read() {
    let mut said = words(&[
        "등록번호 : 000-00-00000",
        "상 호 : 예시 금속",
        "대표자 : 김예시",
        "개업연월일 : 2015년 03월 02일",
        "사업장 소재지 : 예시도 예시시 예시로 1",
        FULL,
    ]);
    for word in said.iter_mut().filter(|word| word.text == ":") {
        word.confidence = 40.0;
    }
    let read = |said| {
        let page = rows(said, (900.0, 1200.0));
        fields::read(Kind::BusinessCertificate, &[page], &[])
    };
    let sure = read(said.clone());
    assert_eq!(sure.values.len(), 5);
    assert!(sure.unsure(FLOOR).is_empty(), "{sure:?}");
    // The value's own words still do.
    for word in said.iter_mut().filter(|word| word.text == "금속") {
        word.confidence = 40.0;
    }
    assert_eq!(read(said).unsure(FLOOR), [Field::TradeName]);
}

#[test]
fn labels_read_as_one_word_down_the_page_go_back_to_their_rows_and_a_number_stays_whole() {
    let read = |down_the_page: &str| -> Vec<String> {
        // Its letters run down the page: its own top left is on the right.
        let mut page = vec![Word {
            text: down_the_page.to_owned(),
            confidence: 30.0,
            corners: [(0.12, 0.1), (0.12, 0.4), (0.1, 0.4), (0.1, 0.1)],
        }];
        for (text, top) in [
            ("첫째", 0.14),
            ("둘째", 0.24),
            ("셋째", 0.34),
            ("넷째", 0.5),
            ("다섯째", 0.6),
            ("여섯째", 0.7),
            ("일곱째", 0.8),
        ] {
            let bottom = top + 0.02;
            page.push(Word {
                text: text.to_owned(),
                confidence: 99.0,
                corners: [(0.2, top), (0.9, top), (0.9, bottom), (0.2, bottom)],
            });
        }
        let text = |row: Row| {
            let words: Vec<String> = row.words.into_iter().map(|word| word.word.text).collect();
            words.join(" ")
        };
        rows(page, (900.0, 1200.0)).into_iter().map(text).collect()
    };
    assert_eq!(
        read("가나다")[..4],
        ["가 첫째", "나 둘째", "다 셋째", "넷째"]
    );
    let number = "990101-1234567";
    let whole = read(number);
    assert!(whole.iter().any(|row| row.contains(number)), "{whole:?}");
}

#[test]
fn what_does_not_add_up_is_to_be_checked() {
    for (says, field, text) in [
        // A digit of a number read otherwise.
        (
            "등록번호 : 000-00-00010",
            Field::RegistrationNumber,
            "0000000010",
        ),
        // Before the check digit went.
        (
            "개업연월일 : 2020년 1월 9일 법인등록번호 : 110111-0123456",
            Field::CorporateRegistrationNumber,
            "1101110123456",
        ),
        ("개업연월일 : 1015년 1월 9일", Field::OpenedOn, "1015-01-09"),
        ("대표자 : 김", Field::Representative, "김"),
        ("업태 체조업 종목 합성", Field::Sector, "체조업"),
        ("상호 : 합성(주", Field::TradeName, "합성(주"),
    ] {
        let read = read(Kind::BusinessCertificate, &[says, FULL]);
        assert_eq!(read.of(field).collect::<Vec<_>>(), [text]);
        assert!(read.unsure(FLOOR).contains(&field), "{says}");
    }
    // A corporation that opened after it has a serial's last digit there.
    let read = read(
        Kind::BusinessCertificate,
        &["개업연월일 : 2025년 1월 9일 법인등록번호 : 110111-0123456"],
    );
    assert!(read.unsure(FLOOR).is_empty(), "{read:?}");
}

#[test]
fn a_deed_gives_its_location_and_its_current_owners_from_the_summary() {
    let says = [
        "[토지] 예시도 예시시 예시읍 예시리 123-4 고유번호 1234-2010-001234",
        "【 갑 구 】 ( 소유권에 관한 사항 )",
        "1 소유권이전 2010년3월2일 제1234호 매매 소유자 합성옛주인 600101-*******",
        "주요 등기사항 요약 (참고용)",
        "1. 소유지분현황 ( 갑구 )",
        "등기명의인              (주민)등록번호   최종지분   주소",
        "합성주인 (공유자)       700101-*******   2분의 1   예시도 예시시",
        "주식회사합성 (공유자)   110111-1234569   2분의 1   예시도 예시시",
        "2. 소유지분을 제외한 소유권에 관한 사항 ( 갑구 )",
    ];
    let read_whole = read(Kind::TitleDeed, &says);
    are(
        &read_whole,
        &[
            (Field::Address, "예시도 예시시 예시읍 예시리 123-4"),
            (Field::Owner, "합성주인"),
            (Field::Owner, "주식회사합성"),
            (Field::CorporateRegistrationNumber, "1101111234569"),
        ],
    );
    assert!(read_whole.unsure(FLOOR).is_empty(), "{read_whole:?}");
    // An owner whose row was not read: the shares are not one whole.
    let mut lacks = says.to_vec();
    lacks.remove(6);
    let read = read(Kind::TitleDeed, &lacks);
    assert_eq!(read.of(Field::Owner).count(), 1);
    assert!(read.unsure(FLOOR).contains(&Field::Owner));
}

#[test]
fn without_a_summary_the_last_owner_of_the_ledger_is_taken() {
    // The ledger's head read, and not.
    let rows = [
        "[집합건물] 예시도 예시시 예시로 9 제1동 제3층 제301호",
        "순위번호 등기목적 권리자 및 기타사항",
        "1 소유권보존 소유자 합성옛주인 600101-******* 예시도",
        "2 소유권이전 소유자 주식회사 합성 110111-7654323 예시도",
    ];
    for says in [&rows[..], &[rows[0], rows[2], rows[3]]] {
        let read = read(Kind::TitleDeed, says);
        are(
            &read,
            &[
                (Field::Address, "예시도 예시시 예시로 9 제1동 제3층 제301호"),
                (Field::Owner, "주식회사합성"),
                (Field::CorporateRegistrationNumber, "1101117654323"),
            ],
        );
    }
}

#[test]
fn a_ledger_that_names_one_of_several_owners_is_to_be_checked() {
    for later in [
        "2 소유권이전 공유자 합성일 700101-******* 예시도",
        "2 소유권이전 소유자 합성일 7001",
        "2 1번합성주인지분전부이전 합성일 700101-*******",
        "2 소유권이전 2020년3월2일 매매",
    ] {
        let first = "1 소유권보존 소유자 합성주인 600101-******* 예시도";
        // A row apart, as entries are.
        let says = ["[토지] 예시도 예시시 예시리 1", first, "", "", later];
        let read = read(Kind::TitleDeed, &says);
        assert_eq!(read.of(Field::Owner).count(), 1, "{later}");
        assert!(read.unsure(FLOOR).contains(&Field::Owner), "{later}");
    }
}

#[test]
fn a_persons_whole_number_on_a_deed_is_never_taken() {
    for (owner, number) in [
        ("합성주인 700101-1234567", None),
        ("주식회사합성 700101-1234567", None),
        ("주식회사합성 110111-1******", None),
        ("주식회사합성 110111-0123456", Some("1101110123456")),
    ] {
        let says = format!("2 소유권이전 소유자 {owner} 예시도");
        let told = told(
            Kind::TitleDeed,
            &[&says],
            Field::CorporateRegistrationNumber,
        );
        assert_eq!(told.first().map(String::as_str), number, "{says}");
    }
}

#[test]
fn a_power_of_attorney_is_read_beside_its_words_or_in_their_blocks() {
    for says in [
        &[
            "위 임 장",
            "부동산의 표시 : 예시도 예시시 예시읍 예시리 123-4",
            "위임인 성명 : 합성 주인 (인)",
            "주소 : 예시도 예시시",
            "수 임 인",
            "성 명 : 김예시 주민등록번호 : 800101-1******",
            "위임인은 위 사람에게 매물 등록을 위임합니다.",
            "2026년 12월 1일",
        ][..],
        &[
            "위 임 장",
            "부동산의 표시 : 예시도 예시시 예시읍 예시리 123-4",
            "위임하는 사람 : 합성 주인",
            "위임받는 사람 : 김예시",
            "2026. 12. 1.",
        ],
    ] {
        are(
            &read(Kind::PowerOfAttorney, says),
            &[
                (Field::Principal, "합성 주인"),
                (Field::Agent, "김예시"),
                (Field::Address, "예시도 예시시 예시읍 예시리 123-4"),
                (Field::WrittenOn, "2026-12-01"),
            ],
        );
    }
}

#[test]
fn what_a_power_of_attorney_does_not_say_is_left_empty() {
    let says = [
        "위임장",
        "위임인은 대리인에게 모든 일을 맡깁니다.",
        "생년월일 : 1980. 1. 1.",
    ];
    are(&read(Kind::PowerOfAttorney, &says), &[]);
}

#[test]
fn a_seal_certificate_gives_its_name_its_day_and_the_first_digits() {
    for says in [
        &[
            "인감증명서",
            "주민등록번호 800101-1******",
            "성명(한자) 김예시 (金例示)",
            "발급번호 2020-11-11",
            "2026년 11월 30일",
        ][..],
        &[
            "인감증명서",
            "성 명 : 김예시",
            "생년월일 1980.01.01",
            "2026. 11. 30.",
        ],
    ] {
        let read = fields::read(
            Kind::SealCertificate,
            &[page(says)],
            &["8001011".to_owned()],
        );
        are(
            &read,
            &[
                (Field::Name, "김예시"),
                (Field::IssuedOn, "2026-11-30"),
                (Field::ResidentNumberFront, "8001011"),
            ],
        );
    }
}

#[test]
fn a_value_longer_than_is_kept_is_none() {
    let says = |long: usize| format!("[건물] {}", "가".repeat(long));
    assert_eq!(
        told(Kind::TitleDeed, &[&says(300)], Field::Address).len(),
        1
    );
    assert!(told(Kind::TitleDeed, &[&says(301)], Field::Address).is_empty());
}

/// A photo of a drawn paper as Textract read it, and what the paper says.
#[derive(Deserialize)]
struct Answer {
    /// `<paper>-<how it was taken>`.
    name: String,
    kind: Kind,
    /// The photo's width and height in pixels.
    size: (f32, f32),
    /// What it says, each field's values in order.
    says: BTreeMap<String, Vec<String>>,
    /// Each word: its text, its confidence and its corners' x and y, in ten thousandths of the page.
    words: Vec<ReadWord>,
}

type ReadWord = (String, f32, [(f32, f32); 4]);

/// How one field of one photo came out.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Came {
    Right,
    /// Right, and to be checked all the same.
    RightAsked,
    WrongAsked,
    NotRead,
    /// The one that may never be.
    WrongUnasked,
}

#[test]
#[allow(
    clippy::print_stdout,
    reason = "the table is what a change of the rules is judged by"
)]
fn no_photo_is_read_wrong_without_saying_it_is_to_be_checked() -> TestResult {
    let answers: Vec<Answer> = serde_json::from_str(include_str!("reading/answers.json"))?;
    let bare = |text: &str| text.replace([' ', '-'], "");
    let mut table: BTreeMap<(String, Came), u32> = BTreeMap::new();
    let mut wrong = Vec::new();
    for answer in answers {
        let words = answer
            .words
            .iter()
            .map(|(text, confidence, corners)| Word {
                text: text.clone(),
                confidence: *confidence,
                corners: corners.map(|(x, y)| (x / 10_000.0, y / 10_000.0)),
            })
            .collect();
        let page = rows(words, answer.size);
        // No photo waits for staff because the rule every platform hides by sees what this service does not.
        assert!(!numbers::look(&page).missed, "{}", answer.name);
        let values = fields::read(answer.kind, &[page], &[]);
        let taken = answer.name.split_once('-').map_or("", |(_, taken)| taken);
        for (field, says) in &answer.says {
            let field: Field = serde_json::from_value(field.as_str().into())?;
            let read: Vec<_> = values
                .values
                .iter()
                .filter(|value| value.field == field)
                .collect();
            let asked = read.iter().any(|value| value.is_unsure(FLOOR));
            let is_right = read.len() == says.len()
                && read
                    .iter()
                    .zip(says)
                    .all(|(value, says)| bare(&value.text) == bare(says));
            let came = match (read.is_empty(), is_right, asked) {
                (true, ..) => Came::NotRead,
                (_, true, false) => Came::Right,
                (_, true, true) => Came::RightAsked,
                (_, false, true) => Came::WrongAsked,
                (_, false, false) => Came::WrongUnasked,
            };
            *table.entry((taken.to_owned(), came)).or_default() += 1;
            if came != Came::Right {
                let read: Vec<&str> = read.iter().map(|value| value.text.as_str()).collect();
                println!("{} {field:?} {came:?}: {read:?} for {says:?}", answer.name);
            }
            if came == Came::WrongUnasked {
                wrong.push((answer.name.clone(), field));
            }
        }
    }
    println!("{table:#?}");
    assert!(wrong.is_empty(), "{wrong:?}");
    Ok(())
}
