//! What a business registration certificate (사업자등록증) says.

use chrono::NaiveDate;
use regex::Regex;

use super::{
    title_deed::starts_as_corporations,
    values::{Value, Values},
    Field,
};
use crate::{identity::compact, papers::reader::Line};

/// What follows `label` at the start of `line`, its letters spaced or not (`상 호 : X`), or `None` when the line starts
/// with no such label.
pub(super) fn after<'a>(line: &'a str, label: &str) -> Option<&'a str> {
    let mut wanted = label.chars().peekable();
    let mut rest = line.char_indices();
    let mut end = 0;
    while wanted.peek().is_some() {
        let (at, found) = rest.next()?;
        if found.is_whitespace() {
            continue;
        }
        if Some(found) != wanted.next() {
            return None;
        }
        end = at + found.len_utf8();
    }
    Some(&line[end..])
}

/// The value after `label` at the start of `line` ([`after`]). An empty value is `Some("")`: it is on the next line.
pub(super) fn labelled(line: &str, label: &str) -> Option<String> {
    let value = after(line, label)?;
    Some(
        value
            .trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '：')
            .trim()
            .to_owned(),
    )
}

/// What a certificate's rows start with: a line led by none of these goes on with the row above it.
const LABELS: [&str; 24] = [
    "등록번호",
    "상호",
    "법인명",
    "단체명",
    "성명",
    "대표자",
    "공동사업자",
    "개업연월일",
    "개업년월일",
    "법인등록번호",
    "생년월일",
    "주민등록번호",
    "사업장소재지",
    "본점소재지",
    "사업자의주소",
    "사업의종류",
    "업태",
    "종목",
    "발급사유",
    "교부사유",
    "주류판매신고번호",
    "사업자단위",
    "전자세금계산서",
    "사업자등록증",
];

/// Whether `line` starts a row. A label of two letters is one only apart from what follows (`상호 : X`, not `상호빌딩`).
fn starts_a_row(line: &str) -> bool {
    LABELS.iter().any(|label| {
        after(line, label).is_some_and(|rest| {
            label.chars().count() > 2 || !rest.starts_with(char::is_alphanumeric)
        })
    })
}

/// The value of the first line led by one of `labels`, or of the line after it when it holds none, and the line it is
/// on; `None` past `longest` characters (no certificate's value is that long: a misread).
fn field(lines: &[Line], labels: &[&str], longest: usize) -> Option<(String, usize)> {
    let (value, at) = lines.iter().enumerate().find_map(|(at, line)| {
        let value = labels
            .iter()
            .find_map(|label| labelled(&line.text, label))?;
        if !value.is_empty() {
            return Some((value, at));
        }
        let next = lines.get(at + 1).filter(|next| !starts_a_row(&next.text))?;
        Some((next.text.trim().to_owned(), at + 1))
    })?;
    (!value.is_empty() && value.chars().count() <= longest).then_some((value, at))
}

/// The most lines a value goes on for after its first.
const GOES_ON: usize = 2;

/// [`field`] of a value that may be too long for its row: with the lines it goes on to, until the next row starts.
fn long_field(
    lines: &[Line],
    labels: &[&str],
    longest: usize,
    join: fn(&str, &str) -> String,
) -> Option<(String, Vec<usize>)> {
    let (mut value, at) = field(lines, labels, longest)?;
    let mut on = vec![at];
    for (next, line) in lines.iter().enumerate().skip(at + 1).take(GOES_ON) {
        if starts_a_row(&line.text) || line.page != lines.get(at)?.page {
            break;
        }
        value = join(&value, line.text.trim());
        on.push(next);
    }
    (value.chars().count() <= longest).then_some((value, on))
}

/// Whether `value` ends inside a bracket.
fn is_open(value: &str) -> bool {
    value.matches('(').count() > value.matches(')').count()
}

/// A name broken over two lines, which a certificate breaks between any two letters.
fn join_name(above: &str, below: &str) -> String {
    let apart = below.starts_with('(') || above.ends_with(',');
    format!("{above}{}{below}", if apart { " " } else { "" })
}

/// An address broken over two lines: between any two letters, as a name is, or where a space was, which its parts tell
/// (`예시시`, `예시로`, `3층`) outside the building's name in brackets.
fn join_address(above: &str, below: &str) -> String {
    let digit = |c: char| c.is_ascii_digit();
    let ends_a_part = above.ends_with([
        '시', '도', '군', '구', '읍', '면', '동', '리', '로', '길', '층', '호',
    ]);
    let starts_a_part = below.starts_with(digit) && !above.ends_with(digit);
    if !is_open(above) && (ends_a_part || starts_a_part) {
        format!("{above} {below}")
    } else {
        join_name(above, below)
    }
}

/// A 업태 or a 종목, and the lines it is on.
type KindRead = (Field, String, Vec<usize>);

/// The 업태 and the 종목 `lines` say, each with the lines it is on, in the order read.
///
/// The two are columns under one row, with a value a line: a line without a label is told to its column by where it
/// is, and goes on with the value above it only when that one ends inside a bracket or on a comma.
fn kinds(lines: &[Line], sector: &Regex, item: &Regex) -> Vec<KindRead> {
    let mut found: Vec<KindRead> = Vec::new();
    // Where the 종목 column starts, once a line of the row is read.
    let mut column = None;
    for (at, line) in lines.iter().enumerate() {
        let mut add = |field, value: &str| {
            let value = value.trim();
            if !value.is_empty() {
                found.push((field, value.to_owned(), vec![at]));
            }
        };
        if let Some(read) = sector.captures(&line.text) {
            add(
                Field::Sector,
                read.get(1).map_or("", |value| value.as_str()),
            );
            add(Field::Item, read.get(2).map_or("", |value| value.as_str()));
            let label = line.words.iter().find(|word| word.text.starts_with('종'));
            column = label.map(|word| word.corners[0].0).or(column);
        } else if let Some(read) = item.captures(&line.text) {
            add(Field::Item, &read[1]);
            column = Some(line.frame.left);
        } else if starts_a_row(&line.text) {
            column = None;
        } else if let Some(column) = column {
            for (field, value) in columns(line, column) {
                let above = found.iter_mut().rev().find(|above| above.0 == field);
                match above.filter(|above| is_open(&above.1) || above.1.ends_with(',')) {
                    Some(above) => {
                        above.1 = join_name(&above.1, &value);
                        above.2.push(at);
                    }
                    None => found.push((field, value, vec![at])),
                }
            }
        }
    }
    found
}

/// What `line` says left and right of `column`, where the 종목 start.
fn columns(line: &Line, column: f32) -> Vec<(Field, String)> {
    let named = |right| if right { Field::Item } else { Field::Sector };
    if line.words.is_empty() {
        let right = line.frame.left + line.frame.width / 2.0 > column;
        return vec![(named(right), line.text.trim().to_owned())];
    }
    [false, true]
        .into_iter()
        .filter_map(|right| {
            let words: Vec<&str> = line
                .words
                .iter()
                .filter(|word| (word.corners[0].0 >= column) == right)
                .map(|word| word.text.as_str())
                .collect();
            (!words.is_empty()).then(|| (named(right), words.join(" ")))
        })
        .collect()
}

/// What `lines`, a certificate's text top to bottom, say.
///
/// A person's birth date or resident number is never taken.
#[must_use]
pub fn read(lines: &[Line]) -> Values {
    // Literal patterns, which the tests below compile.
    let (Ok(number), Ok(label), Ok(corporate), Ok(date), Ok(sector), Ok(item)) = (
        Regex::new(r"(\d{3})\s*-\s*(\d{2})\s*-\s*(\d{5})"),
        Regex::new(r"법\s*인\s*등\s*록\s*번\s*호\s*[:：]?\s*"),
        Regex::new(r"^(\d{6})\s*-\s*(\d{7})$"),
        Regex::new(r"(\d{4})\s*년\s*(\d{1,2})\s*월\s*(\d{1,2})\s*일"),
        Regex::new(r"업\s*태\s*:?\s*(.*?)\s*(?:종\s*목\s*:?\s*(.*))?$"),
        Regex::new(r"^\s*종\s*목\s*:?\s*(.+)$"),
    ) else {
        return Values::default();
    };
    let registration_number = lines.iter().enumerate().find_map(|(at, line)| {
        let found = number.captures(&line.text)?;
        let number = format!("{}{}{}", &found[1], &found[2], &found[3]);
        Some((number, vec![at]))
    });
    let trade_name = long_field(lines, &["상호", "법인명(단체명)", "법인명"], 200, join_name);
    // A person's number never passes: `papers` has masked one, and it does not start as a corporation's.
    // It stands right of the 개업연월일, which the reader may give as one line.
    let beside = || {
        lines.iter().enumerate().find_map(|(at, line)| {
            let label = label.find(&line.text)?;
            Some((line.text[label.end()..].trim().to_owned(), at))
        })
    };
    let corporate_number = field(lines, &["법인등록번호"], 40)
        .or_else(beside)
        .and_then(|(value, at)| {
            let found = corporate.captures(&value)?;
            let number = format!("{}{}", &found[1], &found[2]);
            starts_as_corporations(&number).then_some((number, vec![at]))
        });
    let opened_on = field(lines, &["개업연월일"], 40).and_then(|(value, at)| {
        let date = date.captures(&value)?;
        let date = NaiveDate::from_ymd_opt(
            date[1].parse().ok()?,
            date[2].parse().ok()?,
            date[3].parse().ok()?,
        )?;
        Some((date.to_string(), vec![at]))
    });
    let address = long_field(lines, &["사업장소재지"], 300, join_address);
    let (representatives, representatives_missing) = representatives(lines);
    let named =
        |field, found: Option<(String, Vec<usize>)>| found.map(|(text, on)| (field, text, on));
    let values = [
        named(Field::RegistrationNumber, registration_number),
        named(Field::TradeName, trade_name),
        named(Field::CorporateRegistrationNumber, corporate_number),
        named(Field::Address, address),
        named(Field::OpenedOn, opened_on),
    ]
    .into_iter()
    .flatten()
    .chain(
        representatives
            .into_iter()
            .map(|(name, at)| (Field::Representative, name, vec![at])),
    )
    .chain(kinds(lines, &sector, &item))
    .filter_map(|(field, text, on)| Value::on(field, text, lines, &on))
    .collect();
    Values {
        values,
        representatives_missing,
    }
}

/// The 대표 names the certificate writes, each without spaces (the reader may space a name's letters) and with its line,
/// and whether it says there are more (`외 1명`).
fn representatives(lines: &[Line]) -> (Vec<(String, usize)>, bool) {
    let Some((value, at)) = field(lines, &["대표자"], 40) else {
        return (Vec::new(), false);
    };
    let (named, more) = value
        .split_once(" 외")
        .map_or((value.as_str(), false), |(named, _)| (named, true));
    let each = named
        .split([',', '·', '/', '('])
        .map(|name| compact(name).replace(')', ""))
        .filter(|name| !name.is_empty())
        .map(|name| (name, at))
        .collect();
    (each, more)
}

#[cfg(test)]
mod tests {
    use super::{labelled, read, Field, Line};
    use crate::papers::reader::Frame;

    fn lines(text: &str) -> Vec<Line> {
        let line = |text: &str| Line {
            text: text.to_owned(),
            ..Line::default()
        };
        text.lines().map(line).collect()
    }

    fn all(text: &str, field: Field) -> Vec<String> {
        read(&lines(text)).of(field).map(str::to_owned).collect()
    }

    fn one(text: &str, field: Field) -> Option<String> {
        all(text, field).into_iter().next()
    }

    #[test]
    fn a_label_is_read_spaced_or_not() {
        assert_eq!(
            labelled("상 호 : 가나 상회", "상호").as_deref(),
            Some("가나 상회")
        );
        assert_eq!(labelled("상호:가나", "상호").as_deref(), Some("가나"));
        assert_eq!(labelled("상 호", "상호").as_deref(), Some(""));
        assert_eq!(labelled("대 표 자 : 홍길동", "상호"), None);
    }

    #[test]
    fn the_representatives_are_read_spaced_and_each_alone() {
        for (text, names, missing) in [
            ("대 표 자 : 김 예 시", vec!["김예시"], false),
            ("대표자 : 김예시 외 1명", vec!["김예시"], true),
            ("대 표 자 : 김예시, 이예시", vec!["김예시", "이예시"], false),
            ("대 표 자 :\n김예시", vec!["김예시"], false),
            ("상 호 : 예시 금속", vec![], false),
        ] {
            assert_eq!(all(text, Field::Representative), names, "{text}");
            assert_eq!(
                read(&lines(text)).representatives_missing,
                missing,
                "{text}"
            );
        }
    }

    // A synthetic certificate as Textract's lines (no real business).
    #[test]
    fn an_individual_certificate_reads_its_fields_and_not_the_birth_date() {
        let text = lines(
            "사 업 자 등 록 증\n( 일반과세자 )\n등록번호 : 000-00-00000\n상 호 : 예시 금속\n대 표 자 : 김예시\n\
             개 업 연 월 일 : 2015 년 03 월 02 일\n생 년 월 일 : 1980 년 01 월 01 일\n\
             사업장 소재지 : 예시도 예시시 예시로 1, 2동 3층 401호\n사 업 의 종 류 : 업태 제조업 종목 금속가공\n\
             발 급 사 유 : 신규\n2015 년 03 월 05 일\n예시세무서장",
        );
        let read = read(&text);
        let told: Vec<(Field, &str)> = read
            .values
            .iter()
            .map(|value| (value.field, value.text.as_str()))
            .collect();
        assert_eq!(
            told,
            [
                (Field::RegistrationNumber, "0000000000"),
                (Field::TradeName, "예시 금속"),
                (Field::Address, "예시도 예시시 예시로 1, 2동 3층 401호"),
                (Field::OpenedOn, "2015-03-02"),
                (Field::Representative, "김예시"),
                (Field::Sector, "제조업"),
                (Field::Item, "금속가공"),
            ]
        );
    }

    #[test]
    fn a_corporations_certificate_reads_its_name_and_split_kinds() {
        let text = lines(
            "사업자등록증\n(법인사업자)\n등록번호: 000 - 00 - 00001\n법인명(단체명) :\n주식회사 예시\n\
             법인등록번호 : 110111 - 0123456\n개업연월일: 2020년 1월 9일\n사업장소재지: 예시시 예시구 예시길 2\n\
             업태 도매 및 소매업\n종목 기계부품",
        );
        let read = read(&text);
        for (field, text) in [
            (Field::RegistrationNumber, "0000000001"),
            (Field::TradeName, "주식회사 예시"),
            (Field::CorporateRegistrationNumber, "1101110123456"),
            (Field::OpenedOn, "2020-01-09"),
            (Field::Sector, "도매 및 소매업"),
            (Field::Item, "기계부품"),
        ] {
            assert_eq!(read.of(field).collect::<Vec<_>>(), [text]);
        }
    }

    #[test]
    fn a_corporations_number_is_read_on_its_own_label_and_a_persons_never() {
        for (text, read_as) in [
            ("법 인 등 록 번 호 :\n110111-0123456", Some("1101110123456")),
            (
                "개업연월일 : 2020년 1월 9일 법인등록번호 : 110111-0123456",
                Some("1101110123456"),
            ),
            // A person's, masked or whole; a sole proprietor's empty field; a number with no label of its own.
            ("법인등록번호 : 990101-1******", None),
            ("법인등록번호 : 990101-1234567", None),
            ("법인등록번호 :\n개업연월일 : 2020년 1월 9일", None),
            ("110111-0123456", None),
        ] {
            let number = one(text, Field::CorporateRegistrationNumber);
            assert_eq!(number.as_deref(), read_as, "{text}");
        }
    }

    #[test]
    fn a_value_too_long_for_its_row_goes_on_until_the_next_row() {
        for (address, read_as) in [
            // Broken inside the building's name, after a part, inside a number, and at a bracket.
            (
                "예시도 예시시 예시로 1, 2층 (예시동, 가나다라에이\n비씨디타워)",
                "예시도 예시시 예시로 1, 2층 (예시동, 가나다라에이비씨디타워)",
            ),
            (
                "예시도 예시시\n예시로 1, 2층",
                "예시도 예시시 예시로 1, 2층",
            ),
            (
                "예시도 예시시 예시로\n1, 2층",
                "예시도 예시시 예시로 1, 2층",
            ),
            (
                "예시도 예시시 예시로 1\n23, 2층",
                "예시도 예시시 예시로 123, 2층",
            ),
            (
                "예시도 예시시 예시로 1\n(예시동)",
                "예시도 예시시 예시로 1 (예시동)",
            ),
        ] {
            for next in ["본 점 소 재 지 : 예시시 예시길 9", "사 업 의 종 류 :"] {
                let text = format!("사업장 소재지 : {address}\n{next}\n발급사유 : 신규");
                let address = one(&text, Field::Address);
                assert_eq!(address.as_deref(), Some(read_as), "{text}");
            }
        }
        let text = "법인명(단체명) : 주식회사 예시인터내\n셔널\n대 표 자 : 김예시";
        let name = one(text, Field::TradeName);
        assert_eq!(name.as_deref(), Some("주식회사 예시인터내셔널"));
        // A row with no value takes no other row's.
        let empty = one("상 호 :\n대 표 자 : 김예시", Field::TradeName);
        assert_eq!(empty, None);
    }

    #[test]
    fn a_kind_of_its_own_line_is_told_to_its_column() {
        let at = |text: &str, left: f32, top: f32| Line {
            text: text.to_owned(),
            confidence: 99.0,
            frame: Frame {
                left,
                top,
                width: 0.2,
                height: 0.02,
            },
            page: 1,
            words: Vec::new(),
        };
        let mut lines = vec![
            at("사 업 의 종 류 :", 0.1, 0.50),
            at("업태 제조업", 0.3, 0.50),
            at("종목 금속가공(예시", 0.6, 0.50),
            at("도매 및 소매업", 0.35, 0.53),
            at("부품)", 0.65, 0.53),
            at("기계", 0.65, 0.56),
            at("발 급 사 유 : 신규", 0.1, 0.60),
            at("예시세무서장", 0.6, 0.90),
        ];
        lines[4].confidence = 60.0;
        let read = read(&lines);
        assert_eq!(
            read.of(Field::Sector).collect::<Vec<_>>(),
            ["제조업", "도매 및 소매업"]
        );
        assert_eq!(
            read.of(Field::Item).collect::<Vec<_>>(),
            ["금속가공(예시부품)", "기계"]
        );
        // The box is around both lines and the confidence the lesser one's.
        let broken = read.values.iter().find(|value| value.field == Field::Item);
        let broken = broken.map(|value| (value.confidence, value.region.map(|region| region.top)));
        assert_eq!(broken, Some((Some(60.0), Some(0.50))));
        assert_eq!(read.unsure(90.0), [Field::Item]);
    }
}
