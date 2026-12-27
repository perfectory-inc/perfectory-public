//! Where a paper's labels are, and what stands in the cell each names.
//!
//! A cell is told by where its words are: right of its label up to the row's next label, and on the rows above and
//! below that hold no label and are nearer to it than to the next. Nothing here knows which paper it reads.
#![allow(
    clippy::suboptimal_flops,
    reason = "a distance is written in letters' heights"
)]

use super::forms::{Form, Label, Reads};
use crate::papers::rows::Row;

/// A character of a row and where it is along it.
#[derive(Clone, Copy, Debug)]
pub struct Letter {
    /// What it is, its brackets and colons of one kind.
    pub says: char,
    /// Its word's place in the row.
    pub word: usize,
    /// Its word starts with it.
    pub starts: bool,
    /// Its left edge.
    pub left: f64,
    /// Its right edge.
    pub right: f64,
}

/// A label found on a row.
#[derive(Clone, Copy)]
pub struct Hit {
    /// Which it is.
    pub label: &'static Label,
    /// Its row's place in the paper.
    pub row: usize,
    /// Its first letter, and the one after its last.
    pub from: usize,
    /// The letter after its last.
    pub to: usize,
    /// Its left edge.
    pub left: f64,
    /// Its right edge.
    pub right: f64,
}

/// A row of a paper.
pub struct Written<'a> {
    /// Its page, from 1.
    pub page: u16,
    /// Its words.
    pub row: &'a Row,
    /// Its letters.
    pub letters: Vec<Letter>,
    /// The labels on it, left to right.
    pub hits: Vec<Hit>,
    /// Where the text of its page ends on the right.
    pub margin: f64,
}

/// Letters of one row that stand together.
#[derive(Clone, Debug)]
pub struct Piece {
    /// Its row's place in the paper.
    pub row: usize,
    /// Its letters, without the punctuation of the label before them; at least one.
    pub letters: Vec<Letter>,
    /// What they say, a space between words.
    pub text: String,
}

impl Piece {
    /// `letters` of the row `row`; none when they say nothing but punctuation.
    pub fn of(row: usize, letters: &[Letter]) -> Option<Self> {
        let says = |letter: &Letter| !matches!(letter.says, ':' | '.' | ']' | ')');
        // A colon is often a word of its own, read with less confidence than the value after it.
        let letters = &letters[letters.iter().position(says)?..];
        Some(Self {
            row,
            letters: letters.to_vec(),
            text: spaced(letters),
        })
    }

    /// Its left edge.
    pub fn left(&self) -> f64 {
        self.letters.first().map_or(0.0, |letter| letter.left)
    }

    /// Its right edge.
    pub fn right(&self) -> f64 {
        self.letters.last().map_or(0.0, |letter| letter.right)
    }

    /// How wide its first word is: what the row above had no room for.
    pub fn first_word(&self) -> f64 {
        let next = self.letters.iter().skip(1).find(|letter| letter.starts);
        next.map_or_else(|| self.right(), |next| next.left) - self.left()
    }

    /// Its letters without spaces.
    pub fn compact(&self) -> String {
        self.letters.iter().map(|letter| letter.says).collect()
    }
}

/// What `letters` say, a space between words.
pub fn spaced(letters: &[Letter]) -> String {
    let mut text = String::new();
    for letter in letters {
        if letter.starts && !text.is_empty() {
            text.push(' ');
        }
        text.push(letter.says);
    }
    text
}

const fn plain(read: char) -> char {
    match read {
        '：' | ';' => ':',
        '［' | '【' | '〔' | '「' => '[',
        '］' | '】' | '〕' | '」' => ']',
        '（' => '(',
        '）' => ')',
        '，' => ',',
        other => other,
    }
}

const fn is_letter(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '가'..='힣')
}

/// Whether `label` as `says` stands at `at` of `letters`: where it ends and how many of its letters were read otherwise.
fn stands(
    letters: &[Letter],
    at: usize,
    label: &Label,
    says: &'static str,
) -> Option<(usize, usize)> {
    let count = says.chars().count();
    let there = letters.get(at..at + count)?;
    let wrong = there
        .iter()
        .zip(says.chars())
        .filter(|(letter, wanted)| letter.says != *wanted)
        .count();
    // One letter of a long label may be read wrong; of a short one that is another word.
    if wrong > usize::from(count > 4) {
        return None;
    }
    let next = letters.get(at + count);
    let apart = says.ends_with(']')
        || next.is_none_or(|next| next.starts || !is_letter(next.says))
        // `등록번호123`: a label its value was read onto. A party's is a word of a sentence too (`위임인은`).
        || (label.reads != Reads::Party
            && (count > 3 || (count > 2 && next.is_some_and(|next| next.says.is_ascii_digit()))));
    apart.then_some((at + count, wrong))
}

/// The labels of `form` on the row `row` with `letters`: the longest that fits at each place.
fn labels(form: &'static Form, row: usize, letters: &[Letter]) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut at = 0;
    while at < letters.len() {
        let begins = letters[at].starts || !is_letter(letters[at - 1].says);
        let best = form
            .labels
            .iter()
            .filter(|_| begins)
            .flat_map(|label| label.says.iter().map(move |says| (label, *says)))
            .filter_map(|(label, says)| {
                let (to, wrong) = stands(letters, at, label, says)?;
                Some((label, to, wrong))
            })
            .min_by_key(|(_, to, wrong)| (std::cmp::Reverse(*to), *wrong));
        let Some((label, to, _)) = best else {
            at += 1;
            continue;
        };
        hits.push(Hit {
            label,
            row,
            from: at,
            to,
            left: letters[at].left,
            right: letters[to - 1].right,
        });
        at = to;
    }
    hits
}

/// A paper's rows, its labels found.
pub struct Paper<'a> {
    /// Its rows, page after page, top to bottom.
    pub rows: Vec<Written<'a>>,
}

impl<'a> Paper<'a> {
    /// The paper of `form` with the rows of each of its `pages`.
    pub fn of(form: &'static Form, pages: &'a [Vec<Row>]) -> Self {
        let mut rows = Vec::new();
        for (page, on_it) in (1..).zip(pages) {
            let margin = on_it
                .iter()
                .filter_map(|row| Some(row.words.last()?.right))
                .fold(0.0, f64::max);
            for row in on_it {
                let mut last = None;
                let letters: Vec<Letter> = row
                    .letters()
                    .filter(|letter| !letter.says.is_whitespace())
                    .map(|letter| {
                        let word = &row.words[letter.word];
                        let along = |at: f32| word.left + (word.right - word.left) * f64::from(at);
                        let starts = last.replace(letter.word) != Some(letter.word);
                        Letter {
                            says: plain(letter.says),
                            word: letter.word,
                            starts,
                            left: along(letter.span.0),
                            right: along(letter.span.1),
                        }
                    })
                    .collect();
                let hits = labels(form, rows.len(), &letters);
                rows.push(Written {
                    page,
                    row,
                    letters,
                    hits,
                    margin,
                });
            }
        }
        Self { rows }
    }

    /// Every label found, in the order of its rows.
    pub fn hits(&self) -> impl Iterator<Item = &Hit> {
        self.rows.iter().flat_map(|row| &row.hits)
    }

    /// What stands beside `hit`, up to the next label.
    pub fn beside(&self, hit: &Hit) -> Option<Piece> {
        let row = &self.rows[hit.row];
        let end = self.next(hit).map_or(row.letters.len(), |next| next.from);
        Piece::of(hit.row, &row.letters[hit.to..end])
    }

    fn next(&self, hit: &Hit) -> Option<&Hit> {
        let hits = &self.rows[hit.row].hits;
        hits.iter().find(|next| next.from >= hit.to)
    }

    /// How high the letters of the row `at` are.
    pub fn high(&self, at: usize) -> f64 {
        self.rows[at].row.high
    }

    /// The rows of the cell `hit` names, top to bottom.
    pub fn cell(&self, hit: &Hit) -> Vec<Piece> {
        let high = self.high(hit.row);
        let own = self.beside(hit);
        let starts = own.as_ref().map_or(f64::INFINITY, Piece::left);
        let next = self.next(hit);
        let bounds = (
            starts.min(hit.right + high) - high,
            next.map_or(f64::INFINITY, |next| next.left - 0.3 * high),
        );
        let below = self.near(hit, own.as_ref(), bounds, true);
        let mut above = self.near(hit, own.as_ref(), bounds, false);
        // A label in the middle of its cell has as much above it as below.
        let fits = if own.is_some() {
            above.len() == below.len()
        } else {
            above.len() <= below.len() + 1
        };
        if !fits {
            above.clear();
        }
        above.reverse();
        above.into_iter().chain(own).chain(below).collect()
    }

    /// The pieces within `bounds` on the rows after `hit`'s (`down`) or before it that are its cell's, the nearest first.
    fn near(&self, hit: &Hit, own: Option<&Piece>, bounds: (f64, f64), down: bool) -> Vec<Piece> {
        let (at, high) = (&self.rows[hit.row], self.high(hit.row));
        let rows: Box<dyn Iterator<Item = usize>> = if down {
            Box::new(hit.row + 1..self.rows.len())
        } else {
            Box::new((0..hit.row).rev())
        };
        let mut heights = vec![at.row.down];
        // Each with its row's place in `heights`.
        let mut found: Vec<(usize, Piece)> = Vec::new();
        let mut last = at.row.down;
        let mut stopped = false;
        for place in rows {
            let row = &self.rows[place];
            let far = if own.is_some() || !found.is_empty() {
                2.3
            } else {
                1.8
            };
            if row.page != at.page || (row.row.down - last).abs() > far * high {
                break;
            }
            last = row.row.down;
            if !row.hits.is_empty() {
                stopped = true;
                break;
            }
            let within: Vec<Letter> = row
                .letters
                .iter()
                .copied()
                .filter(|letter| {
                    let middle = f64::midpoint(letter.left, letter.right);
                    bounds.0 < middle && middle < bounds.1
                })
                .collect();
            let above = found.last().map(|(_, piece)| piece).or(own);
            let above = above.map_or(0.0, Piece::right);
            let piece = Piece::of(place, &within).or_else(|| {
                // Written on without a column of its own: the next row starts at the page's left.
                let runs_on = down && self.next(hit).is_none() && above > row.margin - 2.0 * high;
                runs_on.then(|| Piece::of(place, &row.letters)).flatten()
            });
            // A row of another column is between the two labels as well: a bent page's rows part more and more.
            heights.push(last);
            if let Some(piece) = piece {
                found.push((heights.len() - 1, piece));
            }
        }
        // Rows between two labels go with the one they are nearer to: they part at the widest gap. As near to both, they are
        // the upper one's: a value goes on under its label.
        if stopped && !found.is_empty() {
            heights.push(last);
            let gaps = heights.windows(2).map(|two| (two[1] - two[0]).abs());
            let mut widest = (0, 0.0);
            for (place, gap) in gaps.enumerate() {
                let wider = if down {
                    gap > widest.1 * 0.98
                } else {
                    gap >= widest.1
                };
                if wider {
                    widest = (place, gap);
                }
            }
            found.retain(|(place, _)| *place <= widest.0);
        }
        found.into_iter().map(|(_, piece)| piece).collect()
    }
}
