//! Where a page writes a resident registration number (주민등록번호), and the covering of its last six digits.
//!
//! The reader gives words with the corners of each; a number may run over several of them, on a page held at any angle.
//! So the page's rows are made again along the direction its text runs, a number is looked for in each row, and what is
//! covered is the part of each word its last six digits take. A corporation's number has the same shape: it is told
//! apart by its check digit and the words beside it, and in doubt it is covered.

use image::{Rgb, RgbImage};
use regex::Regex;

use crate::certificate::{Line, Word};
use crate::title_deed::{is_corporate, CORPORATE};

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
    /// Numbers whose last digits were masked before the page came to us.
    pub masked: usize,
    /// It asks for a number (`주민등록번호`) and none was read beside or under it.
    pub unsure: bool,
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
const fn meant(read: char) -> char {
    match read {
        'O' | 'o' | 'D' | 'Q' | '○' => '0',
        'l' | 'I' | '|' | 'i' | '!' => '1',
        'Z' | 'z' => '2',
        'S' | 's' => '5',
        'B' => '8',
        '–' | '—' | '−' | '‐' | '‑' | '-' | '~' | '_' | 'ー' | 'ㅡ' | '·' | '.' => '-',
        '＊' | '●' | '•' | '×' | 'X' | 'x' | '■' => '*',
        other => other,
    }
}

/// How wide a character is printed beside a digit.
const fn width(character: char) -> f32 {
    match character {
        '-' | '.' | ',' | ':' | '(' | ')' | '[' | ']' | '\'' | '|' | '/' | ' ' => 0.6,
        c if c.is_ascii() => 1.0,
        _ => 1.8,
    }
}

/// The words of `line`, or the line itself where the reader told none apart.
fn words_of(line: &Line) -> Vec<Word> {
    if !line.words.is_empty() {
        return line.words.clone();
    }
    let (left, top) = (line.frame.left, line.frame.top);
    let (right, bottom) = (left + line.frame.width, top + line.frame.height);
    vec![Word {
        text: line.text.clone(),
        corners: [(left, top), (right, top), (right, bottom), (left, bottom)],
    }]
}

/// The rows of a page `size` pixels wide and high: its words along the direction most of its text runs.
fn rows(lines: &[Line], size: (f32, f32)) -> Vec<Vec<Word>> {
    let words: Vec<Word> = lines.iter().flat_map(words_of).collect();
    let pixels = |(x, y): (f32, f32)| (x * size.0, y * size.1);
    let run = words.iter().fold((0.0_f32, 0.0_f32), |sum, word| {
        let (from, to) = (pixels(word.corners[0]), pixels(word.corners[1]));
        (sum.0 + to.0 - from.0, sum.1 + to.1 - from.1)
    });
    let length = run.0.hypot(run.1);
    let along = if length > 0.0 {
        (run.0 / length, run.1 / length)
    } else {
        (1.0, 0.0)
    };
    // Each word by where it is along the text and across it, and how high it is.
    let mut placed: Vec<(f32, f32, f32, Word)> = words
        .into_iter()
        .map(|word| {
            let corners = word.corners.map(pixels);
            let middle = corners.iter().fold((0.0, 0.0), |sum, corner| {
                (sum.0 + corner.0 / 4.0, sum.1 + corner.1 / 4.0)
            });
            let high = (corners[3].0 - corners[0].0).hypot(corners[3].1 - corners[0].1);
            (
                middle.0.mul_add(along.0, middle.1 * along.1),
                middle.1.mul_add(along.0, -(middle.0 * along.1)),
                high,
                word,
            )
        })
        .collect();
    placed.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut rows: Vec<Vec<(f32, f32, f32, Word)>> = Vec::new();
    for word in placed {
        match rows.last_mut() {
            // On the row while its middle is within half a word of the word before it.
            Some(row)
                if row
                    .last()
                    .is_some_and(|last| word.1 - last.1 < 0.5 * last.2.min(word.2)) =>
            {
                row.push(word);
            }
            _ => rows.push(vec![word]),
        }
    }
    rows.into_iter()
        .map(|mut row| {
            row.sort_by(|a, b| a.0.total_cmp(&b.0));
            row.into_iter().map(|(_, _, _, word)| word).collect()
        })
        .collect()
}

/// `row`'s characters in order, a space between two words.
fn glyphs(row: &[Word]) -> Vec<Glyph> {
    let mut glyphs = Vec::new();
    for (at, word) in row.iter().enumerate() {
        if at > 0 {
            glyphs.push(Glyph {
                as_read: ' ',
                as_meant: ' ',
                word: None,
                span: (0.0, 0.0),
            });
        }
        let whole: f32 = word.text.chars().map(width).sum();
        let mut from = 0.0;
        for character in word.text.chars() {
            let to = from + width(character);
            glyphs.push(Glyph {
                as_read: character,
                as_meant: meant(character),
                word: Some(at),
                span: (from / whole, to / whole),
            });
            from = to;
        }
    }
    glyphs
}

/// Whether `front` (six digits) is a birth date: a month and a day that are.
fn is_birth_date(front: &str) -> bool {
    let part = |at: std::ops::Range<usize>| front.get(at).and_then(|two| two.parse::<u32>().ok());
    matches!(part(2..4), Some(1..=12)) && matches!(part(4..6), Some(1..=31))
}

/// Whether `number`'s last digit is the check digit of a resident registration number. One given since October 2020 has
/// none, so a number that fails may still be a person's.
fn is_residents(number: &str) -> bool {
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

/// Whether `number`, on the row `here` under the row `above`, is a corporation's (법인등록번호) and is left as it is.
fn is_a_corporations(number: &str, here: &str, above: &str) -> bool {
    let named = |row: &str| CORPORATE.iter().any(|word| row.contains(word));
    is_corporate(number) && (named(here) || (named(above) && !is_residents(number)))
}

/// What the page `size` pixels wide and high says of resident registration numbers, by the `lines` read on it.
#[must_use]
pub fn look(lines: &[Line], size: (f32, f32)) -> Page {
    // Literal patterns, which the tests below compile. The first of a pair takes a dash between the two parts, its
    // digits apart or not; the second none, its digits all together or the two parts apart.
    let (Ok(dashed), Ok(plain), Ok(masked)) = (
        Regex::new(r"(\d(?: ?\d){5}) ?-[ -]?(\d(?: ?\d){6})"),
        Regex::new(r"(\d{6}) ?([1-8]\d{6})|((?:\d ){6})((?:\d ){6}\d)"),
        Regex::new(r"\d(?: ?\d){5} ?-? ?[\d*] ?\*(?: ?\*){3}"),
    ) else {
        return Page {
            unsure: true,
            ..Page::default()
        };
    };
    let rows = rows(lines, size);
    let texts: Vec<String> = rows
        .iter()
        .map(|row| {
            row.iter()
                .flat_map(|word| word.text.chars())
                .filter(|c| !c.is_whitespace())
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
                if is_a_corporations(&number, &texts[at], above) {
                    continue;
                }
                page.whole.push(Found {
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
        }
    }
    // A number stands beside its label or under it.
    page.unsure = asked
        .iter()
        .any(|at| !answered.iter().any(|row| (*at..=at + 1).contains(row)));
    page
}

/// `text` with the last six digits of each number `found` on its page masked: what a reading keeps says no number either.
#[must_use]
pub fn masked(text: &str, found: &[Found]) -> String {
    let meant: Vec<char> = text.chars().map(meant).collect();
    let digits: Vec<usize> = (0..meant.len())
        .filter(|at| meant[*at].is_ascii_digit())
        .collect();
    let mut kept: Vec<char> = text.chars().collect();
    for number in digits.windows(DIGITS) {
        let front: String = number[..KEPT].iter().map(|at| meant[*at]).collect();
        if found.iter().any(|found| found.front == front) {
            number[KEPT..].iter().for_each(|at| kept[*at] = '*');
        }
    }
    kept.into_iter().collect()
}

/// Where `glyph` of `row` is.
fn middle(row: &[Word], glyph: Glyph) -> (f32, f32) {
    let Some(word) = glyph.word.map(|word| &row[word]) else {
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

/// Whether the birth date of `found` still reads where it was on the page, by the `lines` read after the covering.
///
/// A covering in the wrong place (a page upside down whose corners the reader names otherwise) hides it.
#[must_use]
pub fn still_dated(lines: &[Line], size: (f32, f32), found: &Found) -> bool {
    rows(lines, size).iter().any(|row| {
        let there = row.iter().any(|word| {
            let within = |values: [f32; 4], at: f32| {
                values.iter().any(|value| *value <= at) && values.iter().any(|value| *value >= at)
            };
            within(word.corners.map(|corner| corner.0), found.at.0)
                && within(word.corners.map(|corner| corner.1), found.at.1)
        });
        let digits: String = row
            .iter()
            .flat_map(|word| word.text.chars())
            .map(meant)
            .filter(char::is_ascii_digit)
            .collect();
        there && digits.contains(&found.front[..KEPT - 1])
    })
}

/// The part of each word of `row` that its glyphs `first` to `last` take, a little wider and higher than they are read.
fn cover(row: &[Word], glyphs: &[Glyph], first: usize, last: usize) -> Vec<[(f32, f32); 4]> {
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
            let word = &row[word];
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
