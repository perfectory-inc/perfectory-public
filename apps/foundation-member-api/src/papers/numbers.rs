//! Where a page writes a resident registration number (주민등록번호), and the covering of its last six digits.
//!
//! The reader gives words with the corners of each; a number may run over several of them, on a page held at any angle.
//! So a number is looked for in each of the page's [`rows`](super::rows), and what is covered is the part
//! of each word its last six digits take. A corporation's number has the same shape: it is told apart by how it starts
//! and the words beside it ([`whose`]). A covering cannot be undone and a number left is kept, so one that may be
//! either's is neither covered nor kept: staff look.

use image::{Rgb, RgbImage};
use regex::Regex;

use super::{
    personal,
    rows::{width, Row},
};
use crate::document::corporation::{is_corporate, starts_as_corporations, CORPORATE};

/// How much of a number is kept: the birth date and the digit after it.
const KEPT: usize = 7;
/// How many digits a number has.
const DIGITS: usize = 13;

/// A number found on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// Its first seven digits, all that is ever kept of it.
    pub front: String,
    /// Where on the page its birth date is, as ratios of the page's width and height.
    pub at: (f32, f32),
    /// The shapes its last six digits take, each four corners as ratios of the page's width and height.
    pub cover: Vec<[(f32, f32); 4]>,
}

/// What a page says of resident registration numbers.
#[derive(Debug, Default, PartialEq)]
pub struct Page {
    /// The numbers written whole.
    pub whole: Vec<Found>,
    /// Numbers that may be a person's or a corporation's: left as they are until staff look.
    pub doubtful: Vec<Found>,
    /// Numbers whose last digits were masked before the page came to us.
    pub masked: usize,
    /// It asks for a number (`주민등록번호`) and none was read beside or under it.
    pub unsure: bool,
    /// The rule every platform hides by ([`personal`]) sees a number in a row none was read in.
    pub missed: bool,
}

/// One character of a row and the word it is from.
#[derive(Clone, Copy)]
struct Glyph {
    as_read: char,
    /// What it is taken for ([`meant`]).
    as_meant: char,
    /// The word's place in the row; none for the space put between two words.
    word: Option<usize>,
    /// The character's start and end along its word, 0–1.
    span: (f32, f32),
}

/// What the reader takes a digit for, and a dash.
fn meant(read: char) -> char {
    match read {
        'O' | 'o' | 'D' | 'Q' | '○' => '0',
        'l' | 'I' | '|' | 'i' | '!' => '1',
        'Z' | 'z' => '2',
        'S' | 's' => '5',
        'B' => '8',
        '–' | '—' | '−' | '‐' | '‑' | '-' | '~' | '～' | '_' | 'ー' | 'ㅡ' | '·' | '.' => {
            '-'
        }
        '＊' | '●' | '•' | '×' | 'X' | 'x' | '■' => '*',
        other => personal::folded(other),
    }
}

/// `letter`, a digit written wide as the digit it is: whether one more stands beside a number is asked of this.
fn as_read(letter: char) -> char {
    let folded = personal::folded(letter);
    if folded.is_ascii_digit() {
        folded
    } else {
        letter
    }
}

/// Whether the rule every platform hides by sees a whole number of a person's in `text`.
fn says_one(text: &str) -> bool {
    personal::found(text).is_none_or(|pieces| {
        pieces.iter().any(|piece| {
            let digits: String = piece.says.chars().filter(char::is_ascii_digit).collect();
            piece.what == "resident" && digits.len() == DIGITS && is_birth_date(&digits[..6])
        })
    })
}

/// `row`'s characters in order, a space between two words.
fn glyphs(row: &Row) -> Vec<Glyph> {
    let mut glyphs: Vec<Glyph> = Vec::new();
    for letter in row.letters() {
        if glyphs
            .last()
            .is_some_and(|last| last.word != Some(letter.word))
        {
            glyphs.push(Glyph {
                as_read: ' ',
                as_meant: ' ',
                word: None,
                span: (0.0, 0.0),
            });
        }
        glyphs.push(Glyph {
            as_read: as_read(letter.says),
            as_meant: meant(letter.says),
            word: Some(letter.word),
            span: letter.span,
        });
    }
    glyphs
}

/// Whether `front` (six digits) is a birth date: a month and a day that are.
fn is_birth_date(front: &str) -> bool {
    let part = |at: std::ops::Range<usize>| front.get(at).and_then(|two| two.parse::<u32>().ok());
    matches!(part(2..4), Some(1..=12)) && matches!(part(4..6), Some(1..=31))
}

/// Whether `number` starts as a resident registration number: a birth date and a digit for a sex and century.
fn starts_as_residents(number: &str) -> bool {
    is_birth_date(number) && matches!(number.chars().nth(6), Some('1'..='8'))
}

/// Whether `number` starts as a resident registration number and ends in its check digit. One given since October 2020
/// has none, so a number that fails may still be a person's.
fn is_residents(number: &str) -> bool {
    if !starts_as_residents(number) {
        return false;
    }
    let digits: Vec<u32> = number.chars().filter_map(|c| c.to_digit(10)).collect();
    let [body @ .., check] = digits.as_slice() else {
        return false;
    };
    let sum: u32 = body
        .iter()
        .zip([2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 5])
        .map(|(digit, weight)| digit * weight)
        .sum();
    (11 - sum % 11) % 10 == *check
}

/// Whose a number is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whose {
    /// A person's: covered.
    Person,
    /// A corporation's (법인등록번호): kept.
    Corporation,
    /// Either's: staff look.
    Doubt,
}

/// What the words beside a number say of it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sign {
    /// `주민등록번호`, `생년월일`.
    Person,
    /// `법인등록번호`.
    Corporation,
    /// No label, a corporation's name.
    Company,
}

/// The patterns [`whose`] looks for in a row, its spaces taken out.
struct Signs {
    /// A number, masked or not.
    number: Regex,
    /// A label of one: a person's, both kinds' (`주민(법인)등록번호`, a deed's `(주민)등록번호`), or a corporation's.
    label: Regex,
}

impl Signs {
    fn new() -> Result<Self, regex::Error> {
        Ok(Self {
            number: Regex::new(r"\d{6}-?[\d*]{7}")?,
            label: Regex::new(concat!(
                r"(?P<both>(?:(?:주민|생년월일)\D{0,8}법인|법인\D{0,8}(?:주민|생년월일)|\(주민)\)?(?:등록)?(?:번호)?)",
                r"|(?P<person>주민(?:등록)?(?:번호)?|생년월일|외국인등록(?:번호)?)",
                r"|법인\)?(?:등록)?번호",
            ))?,
        })
    }

    /// The labels in `text` that name one kind, and where each ends.
    fn labels<'a>(&'a self, text: &'a str) -> impl Iterator<Item = (Sign, usize)> + 'a {
        self.label.captures_iter(text).filter_map(|found| {
            let sign = if found.name("person").is_some() {
                Sign::Person
            } else if found.name("both").is_none() {
                Sign::Corporation
            } else {
                return None;
            };
            Some((sign, found.get(0)?.end()))
        })
    }

    /// The label of the number right after `text`: the last, no other word between the two, or a blank label would speak
    /// for the next one's number.
    fn label(&self, text: &str) -> Option<Sign> {
        let (sign, end) = self.labels(text).last()?;
        (!has_letters(&text[end..])).then_some(sign)
    }

    /// The label the row `above` gives a number with `before` on its left: of one kind, for a number that heads its row.
    fn heading(&self, above: &str, before: &str) -> Option<Sign> {
        let mut signs = self.labels(above).map(|(sign, _)| sign);
        let first = signs.next()?;
        (signs.all(|sign| sign == first) && !has_letters(before)).then_some(first)
    }

    /// A corporation's name in `text`, its labels apart.
    fn company(&self, text: &str) -> Option<Sign> {
        let text = self.label.replace_all(text, "");
        CORPORATE
            .iter()
            .any(|word| text.contains(word))
            .then_some(Sign::Company)
    }
}

fn has_letters(text: &str) -> bool {
    text.chars().any(char::is_alphabetic)
}

/// Whose `number` is, by how it starts and what its row says `before` and `after` it and the row `above`.
///
/// A corporation's starts with its registry's code, 11 to 28, and its kind's ([`starts_as_corporations`]): no one born
/// from 1929 to 2010 has such a number, whatever stands beside it. Its last digit says little: since the rule of
/// 2024-11-29 it is a serial's, no check digit.
fn whose(number: &str, [before, after, above]: [&str; 3], signs: &Signs) -> Whose {
    // Up to the next number on each side; a row above that has a number of its own speaks of that one.
    let before = signs.number.split(before).last().unwrap_or_default();
    let after = signs.number.split(after).next().unwrap_or_default();
    let above = if signs.number.is_match(above) {
        ""
    } else {
        above
    };
    let sign = signs
        .label(before)
        .or_else(|| signs.company(before))
        .or_else(|| signs.company(after))
        .or_else(|| signs.heading(above, before))
        .or_else(|| signs.company(above));
    match (starts_as_corporations(number), sign) {
        (false, Some(Sign::Corporation)) => Whose::Doubt,
        (false, _) => Whose::Person,
        // A child's or a centenarian's may start so too: beside a mere name only a corporation's check digit tells.
        (true, Some(Sign::Corporation)) if is_corporate(number) || !is_residents(number) => {
            Whose::Corporation
        }
        (true, Some(Sign::Company)) if is_corporate(number) || !starts_as_residents(number) => {
            Whose::Corporation
        }
        (true, _) => Whose::Doubt,
    }
}

/// What `glyphs` say, no space between them.
fn compact(glyphs: &[Glyph]) -> String {
    glyphs
        .iter()
        .map(|glyph| glyph.as_meant)
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// What a page says of resident registration numbers, by its `rows`.
#[must_use]
pub fn look(rows: &[Row]) -> Page {
    // Literal patterns, which the tests below compile. The first of a pair takes a dash between the two parts, its
    // digits apart or not; the second none, its digits all together or the two parts apart.
    let (Ok(dashed), Ok(plain), Ok(masked), Ok(signs)) = (
        Regex::new(r"(\d(?: ?\d){5}) ?-[ -]?(\d(?: ?\d){6})"),
        Regex::new(r"(\d{6}) ?([1-8]\d{6})|((?:\d ){6})((?:\d ){6}\d)"),
        Regex::new(r"\d(?: ?\d){5} ?-? ?[\d*] ?\*(?: ?\*){3}"),
        Signs::new(),
    ) else {
        return Page {
            unsure: true,
            ..Page::default()
        };
    };
    let texts: Vec<String> = rows
        .iter()
        .map(|row| {
            row.letters()
                .filter(|letter| !letter.says.is_whitespace())
                .map(|letter| meant(letter.says))
                .collect()
        })
        .collect();
    let mut page = Page::default();
    let mut asked = Vec::new();
    let mut answered = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        let glyphs = glyphs(row);
        let text: String = glyphs.iter().map(|glyph| glyph.as_meant).collect();
        let above = at.checked_sub(1).map_or("", |above| texts[above].as_str());
        let mut read = masked.find_iter(&text).count();
        page.masked += read;
        for (pattern, dash) in [(&dashed, true), (&plain, false)] {
            let mut from = 0;
            while let Some(found) = pattern.find_at(&text, from) {
                // One refused may start a digit too early: the next look starts at its second.
                from = found.start() + 1;
                // By characters: a pattern takes ASCII alone, the row's other characters are longer.
                let first = text[..found.start()].chars().count();
                let span = first..first + found.as_str().chars().count();
                let beside = |at: Option<usize>| {
                    at.and_then(|at| glyphs.get(at))
                        .is_some_and(|glyph| glyph.as_read.is_ascii_digit())
                };
                let places: Vec<usize> = span
                    .clone()
                    .filter(|at| glyphs[*at].as_meant.is_ascii_digit())
                    .collect();
                let number: String = places.iter().map(|at| glyphs[*at].as_meant).collect();
                let apart = found.as_str().contains(' ');
                // `930606-2 940707-1`: the first digits of a number that is painted, and the birth date of the next one.
                let of_the_next = text[found.end()..].trim_start().starts_with('-')
                    && found
                        .as_str()
                        .rsplit_once(' ')
                        .is_some_and(|(_, last)| last.len() == 6 && is_birth_date(last));
                if beside(span.start.checked_sub(1))
                    || beside(Some(span.end))
                    || of_the_next
                    || places.len() != DIGITS
                    || ((!dash || apart) && !is_birth_date(&number[..6]))
                {
                    continue;
                }
                from = found.end();
                read += 1;
                let beside = [compact(&glyphs[..span.start]), compact(&glyphs[span.end..])];
                let to = match whose(&number, [&beside[0], &beside[1], above], &signs) {
                    Whose::Corporation => continue,
                    Whose::Person => &mut page.whole,
                    Whose::Doubt => &mut page.doubtful,
                };
                to.push(Found {
                    front: number[..KEPT].to_owned(),
                    at: middle(row, glyphs[places[2]]),
                    cover: cover(row, &glyphs, places[KEPT], places[DIGITS - 1]),
                });
            }
        }
        if texts[at].contains("주민등록번호") || texts[at].contains("주민번호") {
            asked.push(at);
        }
        if read > 0 {
            answered.push(at);
        } else {
            page.missed |= says_one(&text);
        }
    }
    // A number stands beside its label or under it.
    page.unsure = asked
        .iter()
        .any(|at| !answered.iter().any(|row| (*at..=at + 1).contains(row)));
    page
}

/// Masks in `rows` the last six digits of each number of their `page`, a doubtful one's too: what is read of a paper says
/// no number either.
pub fn mask(rows: &mut [Row], page: &Page) {
    for row in rows {
        let digits: Vec<(usize, usize, char)> = row
            .words
            .iter()
            .enumerate()
            .flat_map(|(word, placed)| {
                let letters = placed.word.text.chars().enumerate();
                letters.map(move |(at, letter)| (word, at, meant(letter)))
            })
            .filter(|(_, _, letter)| letter.is_ascii_digit())
            .collect();
        for number in digits.windows(DIGITS) {
            let front: String = number[..KEPT].iter().map(|digit| digit.2).collect();
            let mut found = page.whole.iter().chain(&page.doubtful);
            if !found.any(|found| found.front == front) {
                continue;
            }
            for (word, hidden, _) in &number[KEPT..] {
                let text = &mut row.words[*word].word.text;
                let letters = text.chars().enumerate();
                *text = letters
                    .map(|(at, letter)| if at == *hidden { '*' } else { letter })
                    .collect();
            }
        }
    }
}

/// Where `glyph` of `row` is.
fn middle(row: &Row, glyph: Glyph) -> (f32, f32) {
    let Some(word) = glyph.word.map(|word| &row.words[word].word) else {
        return (0.0, 0.0);
    };
    let [top_left, top_right, bottom_right, bottom_left] = word.corners;
    let along = f32::midpoint(glyph.span.0, glyph.span.1);
    between(
        between(top_left, top_right, along),
        between(bottom_left, bottom_right, along),
        0.5,
    )
}

/// The point `at` of the way from `a` to `b`.
fn between(a: (f32, f32), b: (f32, f32), at: f32) -> (f32, f32) {
    ((b.0 - a.0).mul_add(at, a.0), (b.1 - a.1).mul_add(at, a.1))
}

/// Whether the birth date of `found` still reads where it was on the page, by the `rows` read after the covering.
///
/// A covering in the wrong place (a page upside down whose corners the reader names otherwise) hides it.
#[must_use]
pub fn still_dated(rows: &[Row], found: &Found) -> bool {
    rows.iter().any(|row| {
        let there = row.words.iter().any(|placed| {
            let within = |values: [f32; 4], at: f32| {
                values.iter().any(|value| *value <= at) && values.iter().any(|value| *value >= at)
            };
            let corners = placed.word.corners;
            within(corners.map(|corner| corner.0), found.at.0)
                && within(corners.map(|corner| corner.1), found.at.1)
        });
        let digits: String = row
            .letters()
            .map(|letter| meant(letter.says))
            .filter(char::is_ascii_digit)
            .collect();
        there && digits.contains(&found.front[..KEPT - 1])
    })
}

/// The part of each word of `row` that its glyphs `first` to `last` take, a little wider and higher than they are read.
fn cover(row: &Row, glyphs: &[Glyph], first: usize, last: usize) -> Vec<[(f32, f32); 4]> {
    let mut taken: Vec<(usize, f32, f32)> = Vec::new();
    for glyph in &glyphs[first..=last] {
        let Some(word) = glyph.word else { continue };
        match taken.last_mut() {
            Some(last) if last.0 == word => last.2 = glyph.span.1,
            _ => taken.push((word, glyph.span.0, glyph.span.1)),
        }
    }
    taken
        .into_iter()
        .map(|(word, from, to)| {
            let word = &row.words[word].word;
            let digit = 1.0 / word.text.chars().map(width).sum::<f32>();
            // The first digit is a third covered too: a printed digit is not exactly where its share of the word is.
            let (from, to) = (0.35_f32.mul_add(-digit, from), 0.5_f32.mul_add(digit, to));
            let [top_left, top_right, bottom_right, bottom_left] = word.corners;
            let side = |at: f32| {
                let (top, bottom) = (
                    between(top_left, top_right, at),
                    between(bottom_left, bottom_right, at),
                );
                (between(top, bottom, -0.2), between(top, bottom, 1.2))
            };
            let (left, right) = (side(from), side(to));
            [left.0, right.0, right.1, left.1]
        })
        .collect()
}

/// Paints `shapes`, each four corners as ratios of the page, black on `page`.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "a page's pixels are few and each coordinate is clamped to them"
)]
pub fn paint(page: &mut RgbImage, shapes: &[[(f32, f32); 4]]) {
    let (width, height) = page.dimensions();
    for shape in shapes {
        let corners = shape.map(|(x, y)| (x * width as f32, y * height as f32));
        let bounds = |values: [f32; 4], most: u32| {
            let low = values.into_iter().fold(f32::INFINITY, f32::min);
            let high = values.into_iter().fold(f32::NEG_INFINITY, f32::max);
            (
                low.floor().clamp(0.0, most as f32) as u32,
                high.ceil().clamp(0.0, most as f32) as u32,
            )
        };
        let (left, right) = bounds(corners.map(|corner| corner.0), width);
        let (top, bottom) = bounds(corners.map(|corner| corner.1), height);
        for y in top..bottom {
            for x in left..right {
                let at = (x as f32 + 0.5, y as f32 + 0.5);
                let sides = [0, 1, 2, 3].map(|side| {
                    let (a, b) = (corners[side], corners[(side + 1) % 4]);
                    (b.0 - a.0).mul_add(at.1 - a.1, -((b.1 - a.1) * (at.0 - a.0)))
                });
                // Inside when it is on one side of all four edges.
                if sides.iter().all(|side| *side >= 0.0) || sides.iter().all(|side| *side <= 0.0) {
                    page.put_pixel(x, y, Rgb([0, 0, 0]));
                }
            }
        }
    }
}
