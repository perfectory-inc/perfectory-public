//! What a title deed (등기사항증명서) says of its land or building.
//!
//! Its location (the `[토지]`·`[건물]`·`[집합건물]`
//! line every page heads with), its owners (the 주요 등기사항 요약's `(소유자)`·`(공유자)` rows, or the 갑구's last 소유자
//! when a deed has no summary) and the registration number of an owner that is a corporation. A person's is masked on
//! the deed past the birth date, and never taken.

use regex::Regex;

use super::{
    values::{Value, Values},
    Field,
};
use crate::{identity::compact, papers::reader::Line};

/// What a corporation's name holds; a person's never does.
pub const CORPORATE: [&str; 9] = [
    "회사", "(주)", "㈜", "법인", "조합", "재단", "사단", "공사", "공단",
];

/// Whether `number` starts as a corporation's registration number: its registry's code (four digits, from 1101 to 2850)
/// and its kind's (two, from 11 to 86), by the rule on registration numbers (별표 2, 3).
#[must_use]
pub fn starts_as_corporations(number: &str) -> bool {
    let two = |at: usize| {
        number
            .get(at..at + 2)
            .and_then(|two| two.parse::<u32>().ok())
    };
    matches!(two(0), Some(11..=28)) && matches!(two(4), Some(11..=15 | 21 | 22 | 31..=86))
}

/// Whether `number` is 13 digits, the last a corporation's registration number's check digit (weights 1, 2, 1, 2, …).
#[must_use]
pub fn is_corporate(number: &str) -> bool {
    let digits: Vec<u32> = number.chars().filter_map(|c| c.to_digit(10)).collect();
    let [body @ .., check] = digits.as_slice() else {
        return false;
    };
    let sum: u32 = body
        .iter()
        .zip([1, 2].into_iter().cycle())
        .map(|(digit, weight)| digit * weight)
        .sum();
    digits.len() == 13 && (10 - sum % 10) % 10 == *check
}

/// A corporation's 13-digit registration number (법인등록번호): a corporation's name, and a number that starts as one's.
/// Anything else is none: a person's number is masked on a deed, and a whole one (a resident registration number) is
/// never kept.
fn whole(name: &str, front: &str, back: &str) -> Option<String> {
    let number = format!("{front}{back}");
    (!number.contains('*')
        && starts_as_corporations(&number)
        && CORPORATE.iter().any(|word| name.contains(word)))
    .then_some(number)
}

/// What `lines` say, top to bottom: an owner's number follows the owner.
#[must_use]
pub fn read(lines: &[Line]) -> Values {
    // Literal patterns, which the tests below compile.
    let (Ok(location), Ok(summary_owner), Ok(ledger_owner), Ok(number)) = (
        Regex::new(r"^\s*\[\s*(토\s*지|건\s*물|집\s*합\s*건\s*물)\s*\]\s*(.+?)\s*(고유번호.*)?$"),
        Regex::new(r"^\s*(.+?)\s*\(\s*(소유자|공유자)\s*\)"),
        Regex::new(r"(소유자|공유자)\s+(\D+?)\s+(\d{6})\s*-\s*([0-9*]{7})"),
        Regex::new(r"(\d{6})\s*-\s*([0-9*]{7})"),
    ) else {
        return Values::default();
    };
    let address = lines.iter().enumerate().find_map(|(at, line)| {
        let found = location.captures(&line.text)?;
        let place = found.get(2)?.as_str().trim();
        // As long as an address is kept: a longer one is none.
        (place.chars().count() <= 300).then(|| (place.to_owned(), at))
    });
    // The summary names only the current owners, a corporation's number on its own row.
    let mut owners: Vec<(String, Option<String>, usize)> = lines
        .iter()
        .enumerate()
        .filter_map(|(at, line)| {
            let found = summary_owner.captures(&line.text)?;
            let name = compact(&found[1]);
            let corporate = number
                .captures(&line.text)
                .and_then(|number| whole(&name, &number[1], &number[2]));
            Some((name, corporate, at))
        })
        .collect();
    if owners.is_empty() {
        // shortcut: without the summary only the 갑구's last 소유자 is taken, a co-owned deed's others missed; staff
        // read the page.
        owners.extend(lines.iter().enumerate().rev().find_map(|(at, line)| {
            let found = ledger_owner.captures(&line.text)?;
            let name = compact(&found[2]);
            let corporate = whole(&name, &found[3], &found[4]);
            Some((name, corporate, at))
        }));
    }
    let address = address.map(|(address, at)| (Field::Address, address, at));
    let values = address
        .into_iter()
        .chain(owners.into_iter().flat_map(|(name, corporate, at)| {
            let number = corporate.map(|number| (Field::CorporateRegistrationNumber, number, at));
            std::iter::once((Field::Owner, name, at)).chain(number)
        }))
        .filter_map(|(field, text, at)| Value::on(field, text, lines, &[at]))
        .collect();
    Values {
        values,
        ..Values::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{read, Field, Line};

    fn told(lines: &[&str]) -> Vec<(Field, String)> {
        let lines: Vec<Line> = lines
            .iter()
            .map(|text| Line {
                text: (*text).to_owned(),
                ..Line::default()
            })
            .collect();
        read(&lines)
            .values
            .into_iter()
            .map(|value| (value.field, value.text))
            .collect()
    }

    fn are(told: &[(Field, String)], expected: &[(Field, &str)]) {
        let told: Vec<(Field, &str)> = told
            .iter()
            .map(|(field, text)| (*field, text.as_str()))
            .collect();
        assert_eq!(told, expected);
    }

    #[test]
    fn a_deed_gives_its_location_and_its_current_owners_from_the_summary() {
        let told = told(&[
            "등기사항전부증명서(말소사항 포함) - 토지",
            "[토지] 예시도 예시시 예시읍 예시리 123-4 고유번호 1234-2010-001234",
            "【 갑 구 】 ( 소유권에 관한 사항 )",
            "1 소유권이전 2010년3월2일 제1234호 2010년2월1일 매매 소유자 합성 옛주인 600101-******* 예시도",
            "주요 등기사항 요약 (참고용)",
            "1. 소유지분현황 ( 갑구 )",
            "합성 주인 (공유자)",
            "700101-*******",
            "주식회사합성 (공유자) 110111-1234569 2분의 1",
        ]);
        are(
            &told,
            &[
                (Field::Address, "예시도 예시시 예시읍 예시리 123-4"),
                (Field::Owner, "합성주인"),
                (Field::Owner, "주식회사합성"),
                (Field::CorporateRegistrationNumber, "1101111234569"),
            ],
        );
    }

    #[test]
    fn without_a_summary_the_last_owner_of_the_ledger_is_taken() {
        let told = told(&[
            "[집합건물] 예시도 예시시 예시로 9 제1동 제3층 제301호",
            "1 소유권보존 소유자 합성 옛주인 600101-******* 예시도",
            "2 소유권이전 소유자 주식회사 합성 110111-7654323 예시도",
        ]);
        are(
            &told,
            &[
                (Field::Address, "예시도 예시시 예시로 9 제1동 제3층 제301호"),
                (Field::Owner, "주식회사합성"),
                (Field::CorporateRegistrationNumber, "1101117654323"),
            ],
        );
    }

    #[test]
    fn a_corporations_number_is_kept_without_a_check_digit_and_a_persons_never() {
        let told = told(&[
            "합성 주인 (소유자) 700101-1234567",
            "주식회사합성 대표 합성 주인 (공유자) 700101-1234567",
            "주식회사합성 (공유자) 110111-1******",
            // Since the rule of 2024-11-29 its last seven digits are a serial.
            "주식회사합성 (공유자) 110111-0123456",
        ]);
        let numbers: Vec<&(Field, String)> = told
            .iter()
            .filter(|(field, _)| *field == Field::CorporateRegistrationNumber)
            .collect();
        assert_eq!(
            numbers,
            [&(
                Field::CorporateRegistrationNumber,
                "1101110123456".to_owned()
            )]
        );
    }

    #[test]
    fn an_address_longer_than_is_kept_is_none() {
        let line = |long: usize| format!("[건물] {}", "가".repeat(long));
        assert_eq!(told(&[&line(300)]).len(), 1);
        assert!(told(&[&line(301)]).is_empty());
    }

    #[test]
    fn a_page_without_the_location_or_an_owner_reads_none() {
        assert!(told(&["을 구", "근저당권설정"]).is_empty());
    }
}
