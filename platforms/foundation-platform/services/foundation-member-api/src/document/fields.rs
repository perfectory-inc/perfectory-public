//! What a paper says, field by field: one reader for every kind ([`super::forms`] tells them apart).
//!
//! A value is what stands in its label's cell ([`super::cells`]). What is known of a value, without the page, tells only
//! whether it is to be checked against the picture (`doubtful`): a digit that does not add up, a row that ends short
//! with another under it, two places of the page that say otherwise. Nothing is corrected, and nothing doubted is left
//! out: it is shown to be looked at. A person's birth date or resident number is never taken.
#![allow(
    clippy::suboptimal_flops,
    reason = "a distance is written in letters' heights"
)]

use chrono::{Datelike as _, NaiveDate, Utc};
use regex::Regex;

use super::{
    cells::{spaced, Hit, Letter, Paper, Piece},
    corporation::{is_corporate, starts_as_corporations, CORPORATE},
    forms::{form_of, Form, Reads},
    values::{Value, Values},
    Field, Kind,
};
use crate::papers::rows::Row;

/// The most characters of a value kept: a longer one is a misread.
const LONGEST: usize = 300;
/// The day corporations' numbers stopped ending in a check digit (the rule on registration numbers of 2024-11-29).
const LAST_CHECK_DIGITS: Option<NaiveDate> = NaiveDate::from_ymd_opt(2024, 11, 29);
/// The 업태 a tax office writes, their spaces and marks out: the standard classification's sections, and the shorter
/// words of older papers.
const SECTORS: [&str; 53] = [
    "농업",
    "임업",
    "어업",
    "농업임업및어업",
    "광업",
    "제조업",
    "제조",
    "전기가스증기및공기조절공급업",
    "전기가스증기및수도사업",
    "수도하수및폐기물처리원료재생업",
    "건설업",
    "건설",
    "도매및소매업",
    "도매업",
    "소매업",
    "도소매",
    "도소매업",
    "도매",
    "소매",
    "운수및창고업",
    "운수업",
    "운수",
    "창고업",
    "숙박및음식점업",
    "숙박업",
    "음식점업",
    "음식",
    "음식업",
    "숙박",
    "정보통신업",
    "금융및보험업",
    "금융보험업",
    "부동산업",
    "부동산",
    "부동산업및임대업",
    "부동산임대업",
    "임대업",
    "전문과학및기술서비스업",
    "사업시설관리사업지원및임대서비스업",
    "사업시설관리및사업지원서비스업",
    "사업서비스업",
    "사업서비스",
    "교육서비스업",
    "교육",
    "보건업및사회복지서비스업",
    "예술스포츠및여가관련서비스업",
    "협회및단체수리및기타개인서비스업",
    "서비스업",
    "서비스",
    "통신판매업",
    "출판영상방송통신및정보서비스업",
    "전자상거래업",
    "전자상거래",
];

/// What a paper of `kind` with these rows on each of its `pages` says, and the first digits of the numbers painted on it
/// (`fronts`), which only a seal certificate's reading keeps.
#[must_use]
pub fn read(kind: Kind, pages: &[Vec<Row>], fronts: &[String]) -> Values {
    let (Some(form), Ok(patterns)) = (form_of(kind), Patterns::new()) else {
        return Values::default();
    };
    let mut reading = Reading {
        paper: Paper::of(form, pages),
        patterns,
        values: Values::default(),
    };
    reading.all(form);
    if kind == Kind::SealCertificate {
        reading
            .values
            .values
            .extend(fronts.iter().map(|front| Value {
                field: Field::ResidentNumberFront,
                text: front.clone(),
                confidence: None,
                doubtful: false,
                region: None,
            }));
    }
    reading.values
}

/// The patterns of what has a shape, looked for with the spaces out.
struct Patterns {
    business_number: Regex,
    corporate_number: Regex,
    day: Regex,
    any_day: Regex,
    share: Regex,
    /// A land's kind and area after its address on a deed.
    area: Regex,
    /// An owner in a deed's ledger.
    owner: Regex,
}

impl Patterns {
    fn new() -> Result<Self, regex::Error> {
        Ok(Self {
            business_number: Regex::new(r"(?:^|\D)(\d{3})-(\d{2})-(\d{5})(?:\D|$)")?,
            corporate_number: Regex::new(r"^(\d{6})-(\d{7})$")?,
            day: Regex::new(r"^(\d{4})(년?)\.?(\d{1,2})(월?)\.?(\d{1,2})(일?)(.*)$")?,
            any_day: Regex::new(r"(\d{4})[년.\-/](\d{1,2})[월.\-/](\d{1,2})")?,
            share: Regex::new(r"(\d+)분의(\d+)")?,
            area: Regex::new(concat!(
                r"\s*(?:전|답|대\s*지|대|임\s*야|잡\s*종\s*지|공\s*장\s*용\s*지|창\s*고\s*용\s*지|도\s*로|과\s*수\s*원)",
                r"\s*[\d,.\s]+(?:㎡|m2|m²).*$",
            ))?,
            owner: Regex::new(r"(소유자|공유자)(\D+?)(\d{6})-([0-9*]{7})")?,
        })
    }
}

/// A paper being read.
struct Reading<'a> {
    paper: Paper<'a>,
    patterns: Patterns,
    values: Values,
}

impl Reading<'_> {
    fn all(&mut self, form: &Form) {
        for label in form.labels {
            let Some(field) = label.field else { continue };
            match label.reads {
                Reads::BusinessNumber => self.business_number(field),
                Reads::CorporateNumber => self.corporate_number(field),
                Reads::Day => self.day(field),
                Reads::Name => self.long(field, 200, joined),
                Reads::Place => self.long(field, LONGEST, joined_place),
                Reads::People => self.people(field),
                Reads::Person => self.person(field),
                Reads::Column => self.column(field),
                Reads::Party => self.party(field),
                Reads::Owners => self.owners(field),
                Reads::Nothing | Reads::PartysName | Reads::OwnersNumbers | Reads::OwnersShares => {
                }
            }
        }
        if let Some(field) = form.last_day {
            self.last_day(field);
        }
    }

    /// Keeps `text`, read as `field` from `pieces`.
    fn add(&mut self, field: Field, text: String, pieces: &[Piece], doubtful: bool) {
        if text.is_empty() || text.chars().count() > LONGEST {
            return;
        }
        let Some(first) = pieces.first() else { return };
        let page = self.paper.rows[first.row].page;
        let letters: Vec<(usize, &Letter)> = pieces
            .iter()
            .flat_map(|piece| piece.letters.iter().map(|letter| (piece.row, letter)))
            .collect();
        // Only the words the value is made of tell how surely it was read: not the area after an address, nor a role.
        let all: String = letters.iter().map(|(_, letter)| letter.says).collect();
        let bare = text.replace(' ', "");
        let (from, count) = all.find(&bare).map_or((0, letters.len()), |at| {
            (all[..at].chars().count(), bare.chars().count())
        });
        let mut last = None;
        let words = letters
            .iter()
            .skip(from)
            .take(count)
            .filter(|(row, letter)| {
                let at = Some((*row, letter.word));
                std::mem::replace(&mut last, at) != at
            })
            .map(|(row, letter)| &self.paper.rows[*row].row.words[letter.word].word);
        let value = Value::on(field, text, page, words, doubtful);
        self.values.values.extend(value);
    }

    /// The first cell of `field` with anything in it.
    fn first(&self, field: Field) -> Option<(Hit, Vec<Piece>)> {
        self.paper
            .hits()
            .filter(|hit| hit.label.field == Some(field))
            .map(|hit| (*hit, self.paper.cell(hit)))
            .find(|(_, cell)| !cell.is_empty())
    }

    /// The first word's height of `piece`.
    fn high(&self, piece: &Piece) -> f64 {
        let word = piece.letters.first().map_or(0, |letter| letter.word);
        self.paper.rows[piece.row].row.words[word].high
    }

    /// `piece` cut where a word stands more than `gap` letters' heights from the one before it.
    fn cut(&self, piece: &Piece, gap: f64) -> usize {
        let words = &self.paper.rows[piece.row].row.words;
        let wide = |two: &[Letter]| {
            two[1].starts && two[1].left - two[0].right > gap * words[two[1].word].high
        };
        let at = piece.letters.windows(2).position(wide);
        at.map_or(piece.letters.len(), |at| at + 1)
    }

    /// Whether the edge of its cell goes through a word of `piece`.
    fn is_split(&self, piece: &Piece) -> bool {
        let row = &self.paper.rows[piece.row];
        let after = |last: &Letter| row.letters.iter().find(|letter| letter.left > last.left);
        row.hits.is_empty()
            && (piece.letters.first().is_some_and(|letter| !letter.starts)
                || (piece.letters.last().and_then(after)).is_some_and(|letter| !letter.starts))
    }

    /// Whether the rows of a cell may lack a part or hold another's: a word's room is empty, a row starts further in than
    /// the others, ends short of the page with another under it, or ends at its edge with none.
    fn is_loose(&self, pieces: &[Piece]) -> bool {
        let Some(first) = pieces.first() else {
            return false;
        };
        let high = self.high(first);
        let margin = self.paper.rows[first.row].margin;
        let left = pieces.iter().map(Piece::left).fold(f64::INFINITY, f64::min);
        pieces
            .iter()
            .any(|piece| self.cut(piece, 1.6) < piece.letters.len())
            || pieces
                .iter()
                .skip(1)
                .any(|piece| piece.left() - left > high)
            || pieces
                .windows(2)
                .any(|two| two[0].right() + two[1].first_word() < margin - 2.5 * high)
            || (pieces.len() == 1 && first.right() > margin - 1.2 * high)
            || pieces.iter().any(|piece| self.is_split(piece))
            || is_open(&all(pieces, joined))
    }

    fn business_number(&mut self, field: Field) {
        let found = self.paper.rows.iter().enumerate().find_map(|(at, row)| {
            let text: String = row.letters.iter().map(|letter| letter.says).collect();
            let written = dashed(&text);
            let number = self.patterns.business_number.captures(&written)?;
            let digits = |letter: &&Letter| letter.says.is_ascii_digit();
            let piece = Piece {
                row: at,
                letters: row.letters.iter().filter(digits).copied().collect(),
                text: format!("{}{}{}", &number[1], &number[2], &number[3]),
            };
            Some(piece)
        });
        if let Some(piece) = found {
            let doubtful = !is_business(&piece.text);
            self.add(field, piece.text.clone(), &[piece], doubtful);
        }
    }

    /// A corporation's number: one that starts as one's. Its last digit was a check digit until 2024-11-29, so it is
    /// asked only of one that did business before.
    fn corporate_number(&mut self, field: Field) {
        let Some((_, cell)) = self.first(field) else {
            return;
        };
        let text = dashed(&cell[0].text.replace(' ', ""));
        let Some(found) = self.patterns.corporate_number.captures(&text) else {
            return;
        };
        let number = format!("{}{}", &found[1], &found[2]);
        if !starts_as_corporations(&number) {
            return;
        }
        let opened = self.first(Field::OpenedOn);
        let opened = opened.and_then(|(_, cell)| Some(self.day_of(cell.first()?)?.0));
        let checked = opened.is_none_or(|day| Some(day) < LAST_CHECK_DIGITS);
        let doubtful = checked && !is_corporate(&number);
        self.add(field, number, &cell[..1], doubtful);
    }

    /// The day `piece` says, and whether it is to be doubted: no year a business opened in, or a part of it not read.
    fn day_of(&self, piece: &Piece) -> Option<(NaiveDate, bool)> {
        let text = piece.text.replace(' ', "");
        let found = self.patterns.day.captures(&text)?;
        let day = date(&found[1], &found[3], &found[5])?;
        let whole = found[3].len() + found[5].len() == 4;
        let named = !found[2].is_empty() && !found[4].is_empty() && !found[6].is_empty();
        let years = 1945..=Utc::now().year() + 1;
        let doubtful = !(whole || named) || !found[7].is_empty() || !years.contains(&day.year());
        Some((day, doubtful))
    }

    fn day(&mut self, field: Field) {
        let Some((_, cell)) = self.first(field) else {
            return;
        };
        if let Some((day, doubtful)) = self.day_of(&cell[0]) {
            self.add(field, day.to_string(), &cell[..1], doubtful);
        }
    }

    /// The day the paper's last date names. A row of a birth date or a number has none.
    fn last_day(&mut self, field: Field) {
        let found = self
            .paper
            .rows
            .iter()
            .enumerate()
            .rev()
            .find_map(|(at, row)| {
                let says = row.hits.iter().flat_map(|hit| hit.label.says);
                if says
                    .into_iter()
                    .any(|says| says.contains("생년") || says.contains("번호"))
                {
                    return None;
                }
                let text: String = row.letters.iter().map(|letter| letter.says).collect();
                let found = self.patterns.any_day.captures(&text)?;
                let day = date(&found[1], &found[2], &found[3])?;
                let piece = Piece {
                    row: at,
                    letters: row.letters.clone(),
                    text: day.to_string(),
                };
                (2000..2100).contains(&day.year()).then_some(piece)
            });
        if let Some(piece) = found {
            self.add(field, piece.text.clone(), &[piece], false);
        }
    }

    /// A value that may be too long for its row, its rows put together by `join`.
    fn long(&mut self, field: Field, longest: usize, join: fn(&str, &str) -> String) {
        let Some((hit, mut cell)) = self.first(field) else {
            return;
        };
        let heads_a_page = hit.label.says.iter().any(|says| says.ends_with(']'));
        if heads_a_page {
            // Under a deed's address, on a full row alone, it goes on; never into the ledger, its head unread.
            let runs_on = |two: &[Piece]| {
                two[0].right() > self.paper.rows[two[0].row].margin - 3.0 * self.high(&two[1])
                    && !two[1].compact().contains("소유")
            };
            let ends = cell.windows(2).position(|two| !runs_on(two));
            cell.truncate(ends.map_or(cell.len(), |at| at + 1));
        }
        let mut text = all(&cell, join);
        if heads_a_page {
            text = self.patterns.area.replace(&text, "").into_owned();
        } else if let Some((_, rest)) = text
            .strip_prefix('(')
            .and_then(|label| label.split_once(')'))
            .filter(|(_, rest)| rest.trim_start().starts_with(':'))
        {
            // `법인명(단체명) :`, its first word misread: the rest of the label.
            text = String::from(rest.trim_start_matches([' ', ':']));
        }
        if text.chars().count() <= longest {
            let doubtful = self.is_loose(&cell);
            self.add(field, text, &cell, doubtful);
        }
    }

    /// The names of a certificate's 대표, each without spaces, and whether it says there are more (`외 1명`).
    fn people(&mut self, field: Field) {
        let Some((_, cell)) = self.first(field) else {
            return;
        };
        let text = cell[0].text.clone();
        let (named, more) = text
            .split_once(" 외")
            .map_or((text.as_str(), false), |(named, _)| (named, true));
        self.values.representatives_missing |= more;
        for name in named.split([',', '·', '/', '(']) {
            let name = name.replace([' ', ')'], "");
            let doubtful = !is_name(&name);
            self.add(field, name, &cell[..1], doubtful);
        }
    }

    /// One person's name: beside a stamp or another cell, up to the first wide gap.
    fn person(&mut self, field: Field) {
        let Some((_, cell)) = self.first(field) else {
            return;
        };
        for mut piece in cell {
            piece.letters.truncate(self.cut(&piece, 1.8));
            if let Some(name) = name(&spaced(&piece.letters)) {
                self.add(field, name, &[piece], false);
                return;
            }
        }
    }

    /// A column's values: one a row, a row going on with the one above it when that one ends inside a bracket, on a comma,
    /// or full while the other column has nothing beside it.
    fn column(&mut self, field: Field) {
        let Some((hit, cell)) = self.first(field) else {
            return;
        };
        let columns = [Field::Sector, Field::Item];
        let other = columns.into_iter().find(|other| *other != field);
        let other = other.and_then(|other| self.first(other));
        let edge = match &other {
            Some((other, _)) if other.left > hit.left => other.left,
            _ => self.paper.rows[hit.row].margin,
        };
        let left = cell.iter().map(Piece::left).fold(f64::INFINITY, f64::min);
        let mut values: Vec<(String, Vec<Piece>)> = Vec::new();
        for piece in cell {
            let alone = other
                .as_ref()
                .is_none_or(|(_, cell)| cell.iter().all(|other| other.row != piece.row));
            let high = self.high(&piece);
            match values.last_mut() {
                Some((text, on))
                    if is_open(text)
                        || text.ends_with(',')
                        || (alone
                            && !text.ends_with(')')
                            && on.last().is_some_and(|above| {
                                above.right() + piece.first_word() > edge - 1.5 * high
                            })) =>
                {
                    *text = joined(text, &piece.text);
                    on.push(piece);
                }
                _ => values.push((piece.text.clone(), vec![piece])),
            }
        }
        for (text, on) in values {
            let closes = text.matches(')').count() > text.matches('(').count();
            let bare: String = text
                .chars()
                .filter(|c| !matches!(c, ' ' | ',' | '·' | '(' | ')'))
                .collect();
            let doubtful = is_open(&text)
                || closes
                || text.starts_with([')', ','])
                || on[0].left() - left > self.high(&on[0])
                || on.iter().any(|piece| self.is_split(piece))
                || (field == Field::Sector && !SECTORS.contains(&bare.as_str()));
            self.add(field, text, &on, doubtful);
        }
    }

    /// Who entrusts or is entrusted. A form names both and writes each one's name in its block, or beside the word, or
    /// both: where the two say otherwise it is to be checked.
    fn party(&mut self, field: Field) {
        let mut blocks: Vec<&Hit> = Vec::new();
        let mut beside: Option<Piece> = None;
        for hit in self
            .paper
            .hits()
            .filter(|hit| hit.label.reads == Reads::Party)
        {
            match self.paper.beside(hit) {
                None => blocks.push(hit),
                Some(piece) if beside.is_none() && hit.label.field == Some(field) => {
                    beside = name(&piece.text).map(|text| Piece { text, ..piece });
                }
                Some(_) => {}
            }
        }
        let names: Vec<(&Hit, Piece)> = self
            .paper
            .hits()
            .filter(|hit| hit.label.reads == Reads::PartysName)
            .filter_map(|hit| {
                let piece = self.paper.cell(hit).into_iter().next()?;
                let text = name(&piece.text)?;
                Some((hit, Piece { text, ..piece }))
            })
            .collect();
        let at = blocks.iter().position(|hit| hit.label.field == Some(field));
        // As many blocks as names: each has its own, in order. Otherwise the nearest under it, to be checked.
        let paired = blocks.len() == names.len();
        let block = at.and_then(|at| {
            if paired {
                return names.get(at).map(|(_, piece)| piece.clone());
            }
            let rows = &self.paper.rows;
            let (block, high) = (&rows[blocks[at].row], self.paper.high(blocks[at].row));
            let under = |hit: &Hit| {
                let row = &rows[hit.row];
                row.page == block.page && row.row.down >= block.row.down - 3.5 * high
            };
            let mut names = names.iter().filter(|(hit, _)| under(hit));
            names.next().map(|(_, piece)| piece.clone())
        });
        let differ = match (&block, &beside) {
            (Some(a), Some(b)) => a.text.replace(' ', "") != b.text.replace(' ', ""),
            _ => false,
        };
        let doubtful = differ || (block.is_some() && !paired);
        if let Some(piece) = block.or(beside) {
            self.add(field, piece.text.clone(), &[piece], doubtful);
        }
    }

    /// A deed's owners now: its summary's, or without one the last its ledger names. A corporation's number follows it.
    fn owners(&mut self, field: Field) {
        let head = self
            .paper
            .hits()
            .find(|hit| hit.label.reads == Reads::Owners)
            .copied();
        let (owners, doubtful) = head.map_or_else(
            || (self.ledger().into_iter().collect(), false),
            |head| self.summary(&head),
        );
        for owner in owners {
            let odd = !owner
                .name
                .chars()
                .all(|c| is_hangul(c) || c.is_ascii_alphabetic() || matches!(c, '(' | ')'));
            self.add(
                field,
                owner.name.clone(),
                &owner.on,
                doubtful || owner.doubtful || odd,
            );
            let Some((front, back, on)) = owner.number else {
                continue;
            };
            let number = format!("{front}{back}");
            // A person's is masked on a deed, and a whole one is never kept.
            if !number.contains('*')
                && starts_as_corporations(&number)
                && CORPORATE.iter().any(|word| owner.name.contains(word))
            {
                let unchecked = !is_corporate(&number);
                self.add(Field::CorporateRegistrationNumber, number, &on, unchecked);
            }
        }
    }

    /// The owners in the summary under `head`, and whether the table does not add up: the shares are not one whole, or a
    /// name, a number or a share is missing.
    fn summary(&self, head: &Hit) -> (Vec<Owner>, bool) {
        let columns = &self.paper.rows[head.row].hits;
        let mut cells: [Vec<Piece>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        let mut ended = false;
        for (at, row) in self.paper.rows.iter().enumerate().skip(head.row + 1) {
            let text: String = row.letters.iter().map(|letter| letter.says).collect();
            let next_part = text.starts_with(|c: char| c.is_ascii_digit())
                && text[1..].starts_with(['.', ','])
                && ["소유", "(근", "저당"]
                    .iter()
                    .any(|word| text[2..].starts_with(word));
            if row.page != self.paper.rows[head.row].page {
                break;
            }
            let heads_again = row.hits.iter().all(|hit| {
                columns.iter().any(|column| {
                    std::ptr::eq(column.label, hit.label)
                        && (column.left - hit.left).abs() < 2.0 * row.row.high
                })
            });
            if next_part || text.contains("소유지분을제외한") || !heads_again {
                ended = true;
                break;
            }
            for piece in self.segments(at) {
                let over =
                    |column: &Hit| piece.right().min(column.right) - piece.left().max(column.left);
                let column = columns.iter().max_by(|a, b| over(a).total_cmp(&over(b)));
                match column.map(|column| column.label.reads) {
                    Some(Reads::Owners) => cells[0].push(piece),
                    Some(Reads::OwnersNumbers) => cells[1].push(piece),
                    Some(Reads::OwnersShares) => cells[2].push(piece),
                    _ => {}
                }
            }
        }
        let [names, numbers, shares] = cells;
        let last_page =
            self.paper.rows.last().map(|row| row.page) == Some(self.paper.rows[head.row].page);
        let names = gathered(names, |text| {
            let text = text.trim_end_matches(')');
            text.ends_with("소유자") || text.ends_with("공유자")
        });
        let numbers = gathered(numbers, |text| {
            text.chars()
                .filter(|c| c.is_ascii_digit() || *c == '*')
                .count()
                >= 13
        });
        let whole: f64 = shares
            .iter()
            .map(|share| self.share(&share.compact()))
            .sum();
        let counted = shares
            .iter()
            .filter(|share| self.share(&share.compact()) > 0.0)
            .count();
        let mut owners: Vec<Owner> = names
            .into_iter()
            .map(|(text, on, ends)| Owner {
                name: without_role(&text),
                number: numbers
                    .iter()
                    .min_by(|a, b| {
                        let far = |number: &[Piece]| (self.middle(number) - self.middle(&on)).abs();
                        far(&a.1).total_cmp(&far(&b.1))
                    })
                    .and_then(|(text, pieces, _)| {
                        let found = self.patterns.corporate_number.captures(text)?;
                        Some((found[1].to_owned(), found[2].to_owned(), pieces.clone()))
                    }),
                on,
                doubtful: !ends,
            })
            .collect();
        let doubtful = !(ended || last_page)
            || owners.iter().any(|owner| owner.name.is_empty())
            || counted != owners.len()
            || numbers.len() != owners.len()
            || (whole - 1.0).abs() > 0.001;
        owners.retain(|owner| !owner.name.is_empty());
        (owners, doubtful)
    }

    /// The part of the whole `text` says an owner holds; none said, 0.
    fn share(&self, text: &str) -> f64 {
        if text.contains("단독") {
            return 1.0;
        }
        let part = |found: &str| found.parse::<f64>().unwrap_or_default();
        let share = self.patterns.share.captures(text);
        share.map_or(0.0, |found| part(&found[2]) / part(&found[1]).max(1.0))
    }

    /// How far down its page the middle of `pieces` is.
    #[allow(clippy::cast_precision_loss, reason = "a cell has a few rows")]
    fn middle(&self, pieces: &[Piece]) -> f64 {
        let down = pieces
            .iter()
            .map(|piece| self.paper.rows[piece.row].row.down);
        down.sum::<f64>() / pieces.len() as f64
    }

    /// The row `at` cut where its letters stand apart: a table's cells.
    fn segments(&self, at: usize) -> Vec<Piece> {
        let row = &self.paper.rows[at];
        let mut from = 0;
        let mut cut = Vec::new();
        for place in 1..=row.letters.len() {
            let apart = row
                .letters
                .get(place)
                .is_none_or(|next| next.left - row.letters[place - 1].right > 0.9 * row.row.high);
            if apart {
                cut.extend(Piece::of(at, &row.letters[from..place]));
                from = place;
            }
        }
        cut
    }

    /// The last owner a deed's ledger names, to be checked when it is one of several or an entry after it was not read
    /// whole.
    ///
    /// shortcut: only one is taken; staff read the page for a co-owned deed's others.
    fn ledger(&self) -> Option<Owner> {
        let mut unread = false;
        let mut entry: Option<usize> = None;
        for (at, row) in self.paper.rows.iter().enumerate().rev() {
            let text: String = row.letters.iter().map(|letter| letter.says).collect();
            let text = dashed(&text);
            if let Some(found) = self.patterns.owner.captures(&text) {
                let later = entry.is_some_and(|entry| {
                    let entry = &self.paper.rows[entry];
                    entry.page != row.page || entry.row.down - row.row.down > 3.0 * row.row.high
                });
                let on = vec![Piece {
                    row: at,
                    letters: row.letters.clone(),
                    text: text.clone(),
                }];
                return Some(Owner {
                    name: found[2].to_owned(),
                    number: Some((found[3].to_owned(), found[4].to_owned(), on.clone())),
                    on,
                    doubtful: unread || later || &found[1] == "공유자",
                });
            }
            let of_a_share = text.contains("지분") && text.contains("이전");
            if of_a_share || text.contains("소유자") || text.contains("공유자") {
                unread = true;
            } else if text.contains("소유권이전") || text.contains("소유권보존") {
                entry = entry.or(Some(at));
            }
        }
        None
    }
}

/// An owner a deed names.
struct Owner {
    name: String,
    /// The two parts of the number and where it is.
    number: Option<(String, String, Vec<Piece>)>,
    on: Vec<Piece>,
    doubtful: bool,
}

/// `pieces` of one column put together until `is_whole`: each value's text, pieces, and whether it was whole.
fn gathered(
    pieces: Vec<Piece>,
    is_whole: impl Fn(&str) -> bool,
) -> Vec<(String, Vec<Piece>, bool)> {
    let mut values = Vec::new();
    let (mut text, mut on) = (String::new(), Vec::new());
    for piece in pieces {
        text.push_str(&dashed(&piece.compact()));
        on.push(piece);
        if is_whole(&text) {
            values.push((std::mem::take(&mut text), std::mem::take(&mut on), true));
        }
    }
    if !on.is_empty() {
        values.push((text, on, false));
    }
    values
}

/// `text` without the `(소유자)` or `(공유자)` it ends with, as it may have been read.
fn without_role(text: &str) -> String {
    let bare = text.trim_end_matches(')');
    for role in ["소유자", "공유자"] {
        if let Some(name) = bare.strip_suffix(role) {
            return name.trim_end_matches('(').to_owned();
        }
    }
    match bare.rsplit_once('(') {
        Some((name, role)) if text.ends_with(')') && (2..=4).contains(&role.chars().count()) => {
            name.to_owned()
        }
        _ => text.to_owned(),
    }
}

/// `text` with every mark that is read for a dash made one.
fn dashed(text: &str) -> String {
    text.replace(['~', '–', '—', '−', '‐', '‑'], "-")
}

fn date(year: &str, month: &str, day: &str) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)
}

/// Whether `number`, ten digits, ends in a business registration number's check digit.
fn is_business(number: &str) -> bool {
    let digits: Vec<u32> = number.chars().filter_map(|c| c.to_digit(10)).collect();
    let [body @ .., ninth, check] = digits.as_slice() else {
        return false;
    };
    let sum: u32 = body
        .iter()
        .zip([1, 3, 7, 1, 3, 7, 1, 3])
        .map(|(digit, weight)| digit * weight)
        .sum();
    digits.len() == 10 && (10 - (sum + ninth * 5 + ninth * 5 / 10) % 10) % 10 == *check
}

const fn is_hangul(c: char) -> bool {
    matches!(c, '가'..='힣')
}

/// Whether `text` is a person's name: two to five letters of 한글, or a foreigner's.
fn is_name(text: &str) -> bool {
    (text.chars().all(is_hangul) && (2..=5).contains(&text.chars().count()))
        || text.chars().all(|c| c.is_ascii_alphabetic())
}

/// The name `text` starts with: up to a bracket, a number or the next word of its form; none when nothing is left.
fn name(text: &str) -> Option<String> {
    let text = text.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '.' | ')'));
    // `(한자)`: the label's.
    let text = text
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(')'))
        .map_or(text, |(_, rest)| rest);
    let end = text.find(|c: char| c.is_ascii_digit() || matches!(c, '(' | ',' | ':' | '/'));
    let mut name = &text[..end.unwrap_or(text.len())];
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

/// Whether `text` ends inside a bracket.
fn is_open(text: &str) -> bool {
    text.matches('(').count() > text.matches(')').count()
}

/// The rows of a cell put together by `join`.
fn all(pieces: &[Piece], join: fn(&str, &str) -> String) -> String {
    let mut texts = pieces.iter().map(|piece| piece.text.as_str());
    let first = texts.next().unwrap_or_default().to_owned();
    texts.fold(first, |above, below| join(&above, below))
}

/// A name broken over two rows, which a paper breaks between any two letters.
fn joined(above: &str, below: &str) -> String {
    let apart = below.starts_with('(') || above.ends_with(',');
    format!("{above}{}{below}", if apart { " " } else { "" })
}

/// An address broken over two rows: between any two letters, as a name is, or where a space was, which its parts tell
/// (`예시시`, `예시로`, `3층`) outside the building's name in brackets.
fn joined_place(above: &str, below: &str) -> String {
    let digit = |c: char| c.is_ascii_digit();
    let ends_a_part = above.ends_with([
        '시', '도', '군', '구', '읍', '면', '동', '리', '로', '길', '층', '호',
    ]);
    let starts_a_part = below.starts_with(digit) && !above.ends_with(digit);
    if !is_open(above) && (ends_a_part || starts_a_part) {
        format!("{above} {below}")
    } else {
        joined(above, below)
    }
}
