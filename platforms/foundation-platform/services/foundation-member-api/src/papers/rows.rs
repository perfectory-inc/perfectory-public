//! A page's rows, made again from its words alone.
//!
//! The reader's own lines are not used: how it cuts and orders them changes with the angle and the shade of a photo. A
//! word is told by where its corners are, so the page is laid straight first: turned the way its text runs, then along
//! the curve its rows take on a page seen at an angle or bent, which the slopes of its longer words tell.
#![allow(
    clippy::suboptimal_flops,
    reason = "the sums are written as the curve is"
)]

use super::reader::Word;

/// A word where it stands on the page laid straight, in pixels.
#[derive(Debug, Clone)]
pub struct Placed {
    /// The word as it was read.
    pub word: Word,
    /// Where it starts along its row.
    pub left: f64,
    /// Where it ends.
    pub right: f64,
    /// How high its letters are.
    pub high: f64,
    /// Its middle, along the row.
    middle: f64,
    /// Its middle, down the page.
    down: f64,
    /// How much it falls for each pixel along.
    slope: f64,
}

/// The words of one row, left to right.
#[derive(Debug, Clone)]
pub struct Row {
    /// Its words.
    pub words: Vec<Placed>,
    /// How far down the page it is.
    pub down: f64,
    /// How high its highest word is.
    pub high: f64,
}

/// A character of a row.
#[derive(Debug, Clone, Copy)]
pub struct Letter {
    /// What it was read as.
    pub says: char,
    /// Its word's place in the row.
    pub word: usize,
    /// Its start and end along its word, 0–1.
    pub span: (f32, f32),
}

/// How wide a character is printed beside a digit.
#[must_use]
pub const fn width(character: char) -> f32 {
    match character {
        '-' | '.' | ',' | ':' | ';' | '(' | ')' | '[' | ']' | '\'' | '|' | '/' | ' ' => 0.6,
        c if c.is_ascii() => 1.0,
        _ => 1.8,
    }
}

impl Row {
    /// Its characters in order.
    pub fn letters(&self) -> impl Iterator<Item = Letter> + '_ {
        self.words.iter().enumerate().flat_map(|(at, placed)| {
            let whole: f32 = placed.word.text.chars().map(width).sum();
            let mut from = 0.0;
            placed.word.text.chars().map(move |says| {
                let to = from + width(says);
                let span = (from / whole, to / whole);
                from = to;
                Letter {
                    says,
                    word: at,
                    span,
                }
            })
        })
    }
}

/// How the rows of a page run: at `U` from its middle a row whose height there is `z` is at
/// `z + U(a + bz) + U²(c + dz) + U³(e + fz)`, all in halves of the page's width.
struct Curve {
    middle: f64,
    down: f64,
    scale: f64,
    by: [f64; 6],
}

/// How strongly each of the six is held to a straight row: a few words' slopes tell little of a bend.
const HELD: [f64; 6] = [1e-6, 0.02, 0.02, 0.05, 0.05, 0.1];

impl Curve {
    /// `U` of what stands `along` the text.
    fn past_middle(&self, along: f64) -> f64 {
        (along - self.middle) / self.scale
    }

    /// The height at the page's middle of the row through the point, in halves of the page's width.
    fn height(&self, along: f64, down: f64) -> f64 {
        let u = self.past_middle(along);
        let [lean, _, bend, _, twist, _] = self.by;
        let below = (down - self.down) / self.scale;
        (below - u * lean - u * u * bend - u * u * u * twist) / self.spread(u)
    }

    /// How much further apart two rows are at `u` than at the middle.
    fn spread(&self, u: f64) -> f64 {
        1.0 + u * self.by[1] + u * u * self.by[3] + u * u * u * self.by[5]
    }

    /// What each of the six adds to the slope of `word`.
    fn terms(&self, word: &Placed) -> [f64; 6] {
        let (u, z) = (
            self.past_middle(word.middle),
            self.height(word.middle, word.down),
        );
        let (second, third) = (2.0 * u, 3.0 * u * u);
        [1.0, z, second, second * z, third, third * z]
    }

    /// The curve of `words`, a page's: by least squares, a word counting by its length.
    #[allow(
        clippy::cast_precision_loss,
        reason = "a page has a few thousand words"
    )]
    fn of(words: &[Placed]) -> Self {
        let bounds = words
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(from, to), word| {
                (from.min(word.middle), to.max(word.middle))
            });
        let half = (bounds.1 - bounds.0) / 2.0;
        let mut curve = Self {
            middle: f64::midpoint(bounds.0, bounds.1),
            down: words.iter().map(|word| word.down).sum::<f64>() / words.len() as f64,
            scale: if half > 0.0 { half } else { 1.0 },
            by: [0.0; 6],
        };
        let mut told: Vec<&Placed> = words
            .iter()
            .filter(|word| word.right - word.left > 1.5 * word.high)
            .collect();
        for round in 0..5 {
            if told.len() < 4 {
                break;
            }
            let square = |word: &Placed| (word.right - word.left).powi(2);
            let all: f64 = told.iter().map(|word| square(word)).sum();
            let mut sums = [[0.0; 7]; 6];
            for (at, held) in HELD.into_iter().enumerate() {
                sums[at][at] = held;
            }
            for word in &told {
                let terms = curve.terms(word);
                for (sum, term) in sums.iter_mut().zip(terms) {
                    let weight = square(word) / all * term;
                    for (cell, other) in sum.iter_mut().zip(terms.into_iter().chain([word.slope])) {
                        *cell += weight * other;
                    }
                }
            }
            curve.by = solved(sums);
            // A word whose corners are off (a stamp, handwriting) is left out once the others agree.
            if round == 1 {
                let off: Vec<f64> = told
                    .iter()
                    .map(|word| {
                        let terms = curve.terms(word);
                        let slope: f64 = terms.iter().zip(curve.by).map(|(x, by)| x * by).sum();
                        (word.slope - slope).abs() * (word.right - word.left) / word.high
                    })
                    .collect();
                let mut sorted = off.clone();
                sorted.sort_by(f64::total_cmp);
                let most = 4.0 * sorted[sorted.len() / 2] + 0.05;
                let mut off = off.into_iter();
                told.retain(|_| off.next().is_some_and(|off| off <= most));
            }
        }
        curve
    }
}

/// The six unknowns of six equations, each with its sum last.
fn solved(mut equations: [[f64; 7]; 6]) -> [f64; 6] {
    for at in 0..6 {
        let by = equations[at];
        for equation in equations.iter_mut().skip(at + 1) {
            let times = equation[at] / by[at];
            for (cell, other) in equation.iter_mut().zip(by) {
                *cell -= times * other;
            }
        }
    }
    let mut known = [0.0; 6];
    for (at, equation) in equations.iter().enumerate().rev() {
        let rest: f64 = equation.iter().zip(known).map(|(cell, x)| cell * x).sum();
        known[at] = (equation[6] - rest) / equation[at];
    }
    known
}

/// A word and its corners on the page turned the way its text runs, in pixels.
type Turned = (Word, [(f64, f64); 4]);

/// `words` with those that stand down the page undone: the first letters of labels under one another, printed far apart,
/// are read as one word (`상성개` of 상호, 성명 and 개업연월일). Each letter goes back to its row, unless it was read there
/// as well. A number down the page stays whole: it may be one to paint over.
#[allow(clippy::cast_precision_loss, reason = "a word has a few letters")]
fn undone(words: &[Turned], on_page: impl Fn((f64, f64)) -> (f32, f32)) -> Vec<Turned> {
    let bounds: Vec<_> = words
        .iter()
        .map(|(_, corners)| {
            let start = (f64::INFINITY, f64::INFINITY);
            let end = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            corners.iter().fold((start, end), |(from, to), at| {
                (
                    (from.0.min(at.0), from.1.min(at.1)),
                    (to.0.max(at.0), to.1.max(at.1)),
                )
            })
        })
        .collect();
    let mut all = Vec::with_capacity(words.len());
    for (at, (word, corners)) in words.iter().enumerate() {
        let (from, to) = bounds[at];
        let count = word.text.chars().count();
        let hangul = word.text.chars().all(|c| matches!(c, '가'..='힣'));
        if count < 2 || !hangul || to.1 - from.1 <= 1.5 * (to.0 - from.0) {
            all.push((word.clone(), *corners));
            continue;
        }
        let high = (to.1 - from.1) / count as f64;
        for (nth, letter) in word.text.chars().enumerate() {
            let top = from.1 + high * nth as f64;
            let middle = (f64::midpoint(from.0, to.0), top + high / 2.0);
            let is_read_twice = bounds.iter().enumerate().any(|(other, (from, to))| {
                other != at
                    && (from.0..to.0).contains(&middle.0)
                    && (from.1..to.1).contains(&middle.1)
            });
            if is_read_twice {
                continue;
            }
            let corners = [
                (from.0, top),
                (to.0, top),
                (to.0, top + high),
                (from.0, top + high),
            ];
            let word = Word {
                text: letter.to_string(),
                confidence: word.confidence,
                corners: corners.map(&on_page),
            };
            all.push((word, corners));
        }
    }
    all
}

/// `words`, a page's `size` pixels wide and high, each where it stands along and across the text.
fn turned(words: Vec<Word>, size: (f32, f32)) -> Vec<Placed> {
    let pixels = |(x, y): (f32, f32)| (f64::from(x * size.0), f64::from(y * size.1));
    let edges = |corners: [(f64, f64); 4]| {
        let [top_left, top_right, bottom_right, bottom_left] = corners;
        (
            top_right.0 - top_left.0 + bottom_right.0 - bottom_left.0,
            top_right.1 - top_left.1 + bottom_right.1 - bottom_left.1,
        )
    };
    let run = words.iter().fold((0.0_f64, 0.0_f64), |sum, word| {
        let edge = edges(word.corners.map(pixels));
        (sum.0 + edge.0, sum.1 + edge.1)
    });
    let length = run.0.hypot(run.1);
    let (x, y) = if length > 0.0 {
        (run.0 / length, run.1 / length)
    } else {
        (1.0, 0.0)
    };
    let words: Vec<Turned> = words
        .into_iter()
        .map(|word| {
            let corners = word.corners.map(pixels);
            let corners = corners.map(|at| (at.0 * x + at.1 * y, at.1 * x - at.0 * y));
            (word, corners)
        })
        .collect();
    #[allow(clippy::cast_possible_truncation, reason = "a ratio of the page")]
    let on_page = |at: (f64, f64)| {
        (
            ((at.0 * x - at.1 * y) / f64::from(size.0)) as f32,
            ((at.0 * y + at.1 * x) / f64::from(size.1)) as f32,
        )
    };
    undone(&words, on_page)
        .into_iter()
        .map(|(word, corners)| {
            let [top_left, top_right, bottom_right, bottom_left] = corners;
            let edge = edges(corners);
            Placed {
                word,
                left: f64::midpoint(top_left.0, bottom_left.0),
                right: f64::midpoint(top_right.0, bottom_right.0),
                high: f64::midpoint(bottom_left.1 - top_left.1, bottom_right.1 - top_right.1).abs(),
                middle: corners.iter().map(|corner| corner.0).sum::<f64>() / 4.0,
                down: corners.iter().map(|corner| corner.1).sum::<f64>() / 4.0,
                slope: if edge.0 == 0.0 { 0.0 } else { edge.1 / edge.0 },
            }
        })
        .collect()
}

/// The rows, top to bottom, of a page `size` pixels wide and high on which `words` were read.
#[must_use]
#[allow(clippy::cast_precision_loss, reason = "a row has a few dozen words")]
pub fn rows(words: Vec<Word>, size: (f32, f32)) -> Vec<Row> {
    let mut placed = turned(words, size);
    let curve = Curve::of(&placed);
    for word in &mut placed {
        word.high /= curve.spread(curve.past_middle(word.middle));
        word.down = curve.height(word.middle, word.down) * curve.scale + curve.down;
    }
    placed.sort_by(|a, b| a.down.total_cmp(&b.down));
    let mut rows: Vec<Vec<Placed>> = Vec::new();
    for word in placed {
        // On a row when its middle is within half a letter of the row's word next to it.
        let latest = rows.len().saturating_sub(6);
        let nearest = rows[latest..]
            .iter_mut()
            .filter_map(|row| {
                let beside = row.iter().min_by(|a, b| {
                    let far = |other: &Placed| (other.middle - word.middle).abs();
                    far(a).total_cmp(&far(b))
                })?;
                let apart = (beside.down - word.down).abs();
                (apart < 0.5 * beside.high.min(word.high)).then_some((row, apart))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((row, _)) = nearest {
            row.push(word);
        } else {
            rows.push(vec![word]);
        }
    }
    let mut rows: Vec<Row> = rows
        .into_iter()
        .map(|mut words| {
            words.sort_by(|a, b| a.middle.total_cmp(&b.middle));
            Row {
                down: words.iter().map(|word| word.down).sum::<f64>() / words.len() as f64,
                high: words.iter().map(|word| word.high).fold(0.0, f64::max),
                words,
            }
        })
        .collect();
    rows.sort_by(|a, b| a.down.total_cmp(&b.down));
    rows
}
