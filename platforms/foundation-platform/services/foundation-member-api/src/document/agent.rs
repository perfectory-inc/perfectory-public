//! What an agent's two papers say: a power of attorney (위임장), which has no set form, and a seal certificate
//! (인감증명서).
//!
//! Only what stands beside a word that names it is taken: a field not found is left empty, never guessed. What was
//! entrusted is staff's to read off the page.

use chrono::{Datelike as _, NaiveDate};
use regex::Regex;

use super::{
    certificate::{after, labelled},
    values::{Value, Values},
    Field,
};
use crate::papers::reader::Line;

/// What a power of attorney calls who entrusts, and who is entrusted.
const PARTIES: [(Field, &[&str]); 2] = [
    (
        Field::Principal,
        &["위임인", "위임자", "위임하는사람", "맡긴사람", "맡기는사람"],
    ),
    (
        Field::Agent,
        &[
            "수임인",
            "수임자",
            "대리인",
            "위임받는사람",
            "위임받은사람",
            "맡은사람",
            "맡는사람",
        ],
    ),
];
/// What stands beside a name.
const NAME: [&str; 3] = ["성명", "이름", "상호"];
/// What a power of attorney calls where its land or building is.
const PLACE: [&str; 6] = [
    "부동산의소재지",
    "부동산소재지",
    "물건소재지",
    "물건지",
    "소재지",
    "부동산의표시",
];
/// How many lines under a party's word its name may stand.
const UNDER: usize = 3;

/// The name `text` starts with: up to a bracket, a number or the next word of its form; none when nothing is left.
fn name(text: &str) -> Option<String> {
    let text =
        text.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '：' | ')'));
    let end = text
        .find(|c: char| c.is_ascii_digit() || matches!(c, '(' | '（' | ',' | ':' | '：' | '/'))
        .unwrap_or(text.len());
    let mut name = &text[..end];
    for word in [
        "주민등록",
        "생년월일",
        "주소",
        "연락처",
        "전화",
        "서명",
        "날인",
        "귀하",
    ] {
        name = name.split(word).next().unwrap_or_default();
    }
    let name = name.trim();
    let name = name.strip_suffix(" 인").unwrap_or(name).trim();
    ((2..=50).contains(&name.chars().count())).then(|| name.to_owned())
}

/// The name beside a word for one on `line`.
fn beside_its_word(line: &str) -> Option<String> {
    NAME.iter().find_map(|word| {
        let rest = after(line, word)?.trim_start();
        // `성명(한자)`, `성명(법인명)`: the bracket is the word's.
        let rest = rest
            .strip_prefix('(')
            .and_then(|rest| rest.split_once(')'))
            .map_or(rest, |(_, rest)| rest);
        name(rest)
    })
}

/// The day the last date of `lines` names: a paper's own is under what it says. A line of a birth date or a number has
/// none.
fn last_day(lines: &[Line]) -> Option<(NaiveDate, usize)> {
    // A literal pattern, which the tests below compile.
    let day = Regex::new(r"(\d{4})\s*[년.\-/]\s*(\d{1,2})\s*[월.\-/]\s*(\d{1,2})").ok()?;
    lines.iter().enumerate().rev().find_map(|(at, line)| {
        if line.text.contains("생년") || line.text.contains("번호") {
            return None;
        }
        let found = day.captures(&line.text)?;
        let day = NaiveDate::from_ymd_opt(
            found[1].parse().ok()?,
            found[2].parse().ok()?,
            found[3].parse().ok()?,
        )?;
        (2000..2100).contains(&day.year()).then_some((day, at))
    })
}

/// What `lines`, a power of attorney's, say.
#[must_use]
pub fn power_of_attorney(lines: &[Line]) -> Values {
    let party = |line: &str| {
        PARTIES.iter().find_map(|(field, words)| {
            let rest = words.iter().find_map(|word| after(line, word))?;
            // `위임인은 …에게 위임합니다` is a sentence, not a place to write a name.
            let (apart, trimmed) = (!rest.starts_with(char::is_alphabetic), rest.trim_start());
            apart.then(|| (*field, trimmed.to_owned()))
        })
    };
    let mut values: Vec<Value> = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let Some((field, rest)) = party(&line.text) else {
            continue;
        };
        if values.iter().any(|value| value.field == field) {
            continue;
        }
        let rest = rest.trim_start_matches([':', '：']).trim_start();
        let found = beside_its_word(rest)
            .or_else(|| name(rest))
            .map(|name| (name, at));
        let found = found.or_else(|| {
            lines
                .iter()
                .enumerate()
                .skip(at + 1)
                .take(UNDER)
                .take_while(|(_, under)| party(&under.text).is_none())
                .find_map(|(at, under)| Some((beside_its_word(&under.text)?, at)))
        });
        values.extend(found.and_then(|(name, at)| Value::on(field, name, lines, &[at])));
    }
    let place = lines.iter().enumerate().find_map(|(at, line)| {
        let value = PLACE.iter().find_map(|word| labelled(&line.text, word))?;
        let (value, at) = if value.is_empty() {
            (lines.get(at + 1)?.text.trim().to_owned(), at + 1)
        } else {
            (value, at)
        };
        (1..=300)
            .contains(&value.chars().count())
            .then_some((value, at))
    });
    values.extend(place.and_then(|(place, at)| Value::on(Field::Address, place, lines, &[at])));
    values.extend(
        last_day(lines)
            .and_then(|(day, at)| Value::on(Field::WrittenOn, day.to_string(), lines, &[at])),
    );
    Values {
        values,
        ..Values::default()
    }
}

/// What `lines`, a seal certificate's, say, and `fronts`, the first digits of the numbers painted on it.
#[must_use]
pub fn seal_certificate(lines: &[Line], fronts: &[String]) -> Values {
    let named = lines.iter().enumerate().find_map(|(at, line)| {
        after(&line.text, "성명")?;
        beside_its_word(&line.text)
            .map(|name| (name, at))
            .or_else(|| {
                let under = lines.get(at + 1)?;
                // `(한자)`, on a line of its own under the word.
                let text = under.text.trim().trim_start_matches("(한자)");
                Some((name(text)?, at + 1))
            })
    });
    let named = named.and_then(|(name, at)| Value::on(Field::Name, name, lines, &[at]));
    let issued = last_day(lines)
        .and_then(|(day, at)| Value::on(Field::IssuedOn, day.to_string(), lines, &[at]));
    let fronts = fronts.iter().map(|front| Value {
        field: Field::ResidentNumberFront,
        text: front.clone(),
        confidence: None,
        region: None,
    });
    Values {
        values: named.into_iter().chain(issued).chain(fronts).collect(),
        ..Values::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{power_of_attorney, seal_certificate, Field, Line, Values};

    fn lines(text: &str) -> Vec<Line> {
        text.lines()
            .map(|text| Line {
                text: text.to_owned(),
                ..Line::default()
            })
            .collect()
    }

    fn are(read: &Values, expected: &[(Field, &str)]) {
        let told: Vec<(Field, &str)> = read
            .values
            .iter()
            .map(|value| (value.field, value.text.as_str()))
            .collect();
        assert_eq!(told, expected);
    }

    #[test]
    fn a_power_of_attorney_is_read_beside_its_words_on_a_line_or_under_them() {
        let read = power_of_attorney(&lines(
            "위 임 장\n부동산의 표시 : 예시도 예시시 예시읍 예시리 123-4\n위임인 성명 : 합성 주인 (인)\n\
             주소 : 예시도 예시시\n수 임 인\n성 명 : 김 예 시 주민등록번호 : 800101-1******\n\
             위임인은 위 사람에게 매물 등록을 위임합니다.\n2026년 12월 1일",
        ));
        are(
            &read,
            &[
                (Field::Principal, "합성 주인"),
                (Field::Agent, "김 예 시"),
                (Field::Address, "예시도 예시시 예시읍 예시리 123-4"),
                (Field::WrittenOn, "2026-12-01"),
            ],
        );
    }

    #[test]
    fn what_a_power_of_attorney_does_not_say_is_left_empty() {
        let read = power_of_attorney(&lines(
            "위임장\n위임인은 대리인에게 모든 일을 맡깁니다.\n생년월일 : 1980. 1. 1.",
        ));
        are(&read, &[]);
    }

    #[test]
    fn a_seal_certificate_gives_its_name_its_day_and_the_first_digits() {
        let fronts = ["8001011".to_owned()];
        for text in [
            "인감증명서\n주민등록번호 800101-1******\n성명(한자) 김예시 (金例示)\n발급번호 2020-11-11\n2026년 11월 30일",
            "인감증명서\n성 명\n(한자) 김예시\n생년월일 1980.01.01\n2026. 11. 30.",
        ] {
            are(
                &seal_certificate(&lines(text), &fronts),
                &[
                    (Field::Name, "김예시"),
                    (Field::IssuedOn, "2026-11-30"),
                    (Field::ResidentNumberFront, "8001011"),
                ],
            );
        }
    }
}
