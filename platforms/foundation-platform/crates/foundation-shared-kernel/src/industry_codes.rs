//! 한국표준산업분류 11차 (`config/industry-codes.contract.json`).
//!
//! The codes a reported industry is held to, their names and the words people say for one, for the factory points' lane,
//! the data API that answers from its file and a listing's answer.

use std::collections::BTreeMap;

use serde::Deserialize;

const CONTRACT: &str = include_str!("../../../config/industry-codes.contract.json");

/// The industry codes and the words said for them.
#[derive(Debug, Deserialize)]
pub struct IndustryCodes {
    /// The words people say, in the order they are shown.
    pub popular: Vec<PopularWord>,
    /// Every code's name, two to five digits.
    pub codes: BTreeMap<String, String>,
}

/// A word people say for an industry.
#[derive(Debug, Deserialize)]
pub struct PopularWord {
    /// The word.
    pub term: String,
    /// The code it is said for.
    pub code: String,
}

impl IndustryCodes {
    /// The codes of `digits` digits and their names, in code order.
    pub fn of_length(&self, digits: usize) -> impl Iterator<Item = (&str, &str)> {
        self.codes
            .iter()
            .filter(move |(code, _)| code.len() == digits)
            .map(|(code, name)| (code.as_str(), name.as_str()))
    }
}

/// The contract as it is read.
///
/// # Errors
/// It is not the contract's shape.
pub fn industry_codes() -> serde_json::Result<IndustryCodes> {
    serde_json::from_str(CONTRACT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_stands_under_its_division_and_every_word_names_a_code() -> serde_json::Result<()>
    {
        let codes = industry_codes()?;
        for (code, name) in &codes.codes {
            assert!(
                (2..=5).contains(&code.len()) && code.bytes().all(|digit| digit.is_ascii_digit()),
                "{code}"
            );
            assert!(
                codes.codes.contains_key(&code[..code.len().max(3) - 1]),
                "{code}"
            );
            assert!(!name.trim().is_empty(), "{code}");
        }
        for word in &codes.popular {
            assert!(codes.codes.contains_key(&word.code), "{}", word.term);
        }
        Ok(())
    }
}
