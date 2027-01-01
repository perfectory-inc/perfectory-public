//! Where a text says a person's number, as the contract every platform's hiding reads tells it: the same line has the same
//! numbers in the auction documents and on an appraisal's pages.

use std::{collections::HashMap, sync::LazyLock};

use regex::{Captures, Regex};
use serde::Deserialize;

const CONTRACT: &str = include_str!("../../../../config/personal-data.contract.json");

/// None when the contract does not read, which the test below holds it to.
static RULE: LazyLock<Option<Rule>> = LazyLock::new(|| Rule::new().ok());

#[derive(Deserialize)]
struct Contract {
    fold: Fold,
    mask: String,
    called: Vec<String>,
    numbers: Vec<Shape>,
    long: Long,
}

#[derive(Deserialize)]
struct Fold {
    from: String,
    to: String,
}

#[derive(Deserialize)]
struct Shape {
    name: String,
    shape: String,
}

#[derive(Deserialize)]
struct Long {
    shape: String,
    kept: Vec<Shape>,
    never: String,
}

struct Rule {
    fold: HashMap<char, char>,
    /// Every shape known, each a group named by what it is and its place.
    numbers: Regex,
    long: Regex,
    kept: Regex,
    never: Regex,
}

/// A number of a person's in a text, with the letter on each side of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// What it is: `resident`, `telephone`, `born`, `account`, or `long` when no one has thought of its shape.
    pub what: String,
    /// How many letters stand before it.
    pub at: usize,
    /// How it reads, its letters folded.
    pub says: String,
}

impl Rule {
    fn new() -> anyhow::Result<Self> {
        let contract: Contract = serde_json::from_str(CONTRACT)?;
        let words = contract.called.join("|");
        let shapes = contract.numbers.iter().enumerate().map(|(at, number)| {
            let shape = number.shape.replace("{mask}", &contract.mask);
            let shape = shape.replace("{called}", &words);
            format!("(?P<{}_{at}>{shape})", number.name)
        });
        let kept = contract.long.kept.iter().map(|kept| kept.shape.as_str());
        let fold = contract.fold.from.chars().zip(contract.fold.to.chars());
        Ok(Self {
            fold: fold.collect(),
            numbers: Regex::new(&shapes.collect::<Vec<_>>().join("|"))?,
            long: Regex::new(&contract.long.shape)?,
            kept: Regex::new(&format!("^(?:{})$", kept.collect::<Vec<_>>().join("|")))?,
            never: Regex::new(&contract.long.never)?,
        })
    }

    fn folded(&self, letter: char) -> char {
        self.fold.get(&letter).copied().unwrap_or(letter)
    }

    fn found(&self, text: &str) -> Vec<Piece> {
        let mut text: String = text.chars().map(|letter| self.folded(letter)).collect();
        let mut pieces = Vec::new();
        // Twice: a piece takes the letter on each side of it, so a number right after another is found the second time.
        for _ in 0..2 {
            for found in self.numbers.captures_iter(&text) {
                let mut groups = self.numbers.capture_names().flatten();
                let matched = groups.find_map(|group| Some((group, found.name(group)?)));
                if let Some((name, number)) = matched {
                    let what = name.split('_').next().unwrap_or_default();
                    pieces.push(piece(&text, what, number));
                }
            }
            let hidden = self.numbers.replace_all(&text, |found: &Captures<'_>| {
                found[0].replace(|letter: char| letter.is_ascii_digit(), "○")
            });
            text = hidden.into_owned();
        }
        for found in self.long.find_iter(&text) {
            if !self.kept.is_match(found.as_str()) || self.never.is_match(found.as_str()) {
                pieces.push(piece(&text, "long", found));
            }
        }
        pieces
    }
}

fn piece(text: &str, what: &str, found: regex::Match<'_>) -> Piece {
    Piece {
        what: what.to_owned(),
        at: text[..found.start()].chars().count(),
        says: found.as_str().to_owned(),
    }
}

/// `letter` in the one way of writing the shapes are told in.
#[must_use]
pub fn folded(letter: char) -> char {
    RULE.as_ref().map_or(letter, |rule| rule.folded(letter))
}

/// The numbers of a person's in `text`; none when the contract does not read.
#[must_use]
pub fn found(text: &str) -> Option<Vec<Piece>> {
    RULE.as_ref().map(|rule| rule.found(text))
}

#[cfg(test)]
mod tests {
    use anyhow::Context as _;

    use super::{folded, found};

    const CASES: &str = include_str!("../../../../config/personal-data-cases.json");

    #[derive(serde::Deserialize)]
    struct Cases {
        cases: Vec<Vec<String>>,
    }

    #[test]
    fn a_line_shows_what_it_shows_in_the_other_languages() -> anyhow::Result<()> {
        for case in serde_json::from_str::<Cases>(CASES)?.cases {
            let said = case.first().context("a line")?;
            let mut letters: Vec<char> = said.chars().map(folded).collect();
            for piece in found(said).context("the contract reads")? {
                for (place, letter) in (piece.at..).zip(piece.says.chars()) {
                    if letter.is_ascii_digit() {
                        letters[place] = '○';
                    }
                }
            }
            assert_eq!(Some(&String::from_iter(letters)), case.last(), "{said}");
        }
        Ok(())
    }
}
