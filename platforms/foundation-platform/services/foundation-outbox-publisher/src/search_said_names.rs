//! The words people say for a 시도 or a 시군구, worked out from the names' table: a region renamed again is found by its
//! short, old and new name with nothing written by hand.
//!
//! A 시도 is said by its name now and by each name it had (`aliases`: the names of the codes the code-current read
//! model says moved into it), whole or short; a 시군구 by the names it had. A dong's own former names stay its aliases.

use std::collections::{BTreeMap, BTreeSet};

/// A word said, and the names in force it stands for: the engine's `synonyms`.
pub type SaidNames = BTreeMap<String, Vec<String>>;

/// A 시도 or 시군구 in force.
pub struct Region<'a> {
    pub name: &'a str,
    /// The names it had before.
    pub former: Vec<String>,
    pub sido: bool,
}

/// What each word said stands for. One word may stand for several names (two 시도 made one, a 구 of two cities).
pub fn said_names<'a>(regions: impl IntoIterator<Item = Region<'a>>) -> SaidNames {
    let mut said: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for region in regions {
        for whole in std::iter::once(region.name).chain(region.former.iter().map(String::as_str)) {
            let short = if region.sido {
                short_forms(whole)
            } else {
                Vec::new()
            };
            for word in std::iter::once(whole.to_owned()).chain(short) {
                if word != region.name {
                    said.entry(word).or_default().insert(region.name);
                }
            }
        }
    }
    said.into_iter()
        .map(|(word, names)| (word, names.into_iter().map(str::to_owned).collect()))
        .collect()
}

/// The short ways a 시도's name is said: `가나특별시` is 가나 and 가나시, `가나특별자치도` is 가나 and 가나도, `가나도` is
/// 가나, and `가나북도` is 가북.
fn short_forms(name: &str) -> Vec<String> {
    let letters: Vec<char> = name.chars().collect();
    if let [first, _, side @ ('북' | '남'), '도'] = letters[..] {
        return vec![format!("{first}{side}")];
    }
    let Some(kind) = ['시', '도'].into_iter().find(|kind| name.ends_with(*kind)) else {
        return Vec::new();
    };
    let stem = name.trim_end_matches(kind);
    let stem = ["통합특별", "특별자치", "특별", "광역"]
        .into_iter()
        .find_map(|word| stem.strip_suffix(word))
        .unwrap_or(stem);
    if stem.is_empty() {
        return Vec::new();
    }
    vec![stem.to_owned(), format!("{stem}{kind}")]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(name: &str, former: &[&str], sido: bool) -> SaidNames {
        said_names([Region {
            name,
            former: former.iter().map(|name| (*name).to_owned()).collect(),
            sido,
        }])
    }

    fn words(said: &SaidNames) -> Vec<&str> {
        said.keys().map(String::as_str).collect()
    }

    /// 2026-12-23: the short names were a list by hand, and a 시도 whose name had changed was not found by any of them.
    #[test]
    fn a_renamed_sido_is_said_by_its_short_old_and_new_name() {
        let merged = said("가나다라통합특별시", &["가나광역시", "다마남도"], true);
        assert_eq!(
            words(&merged),
            [
                "가나",
                "가나광역시",
                "가나다라",
                "가나다라시",
                "가나시",
                "다남",
                "다마남도"
            ]
        );
        assert!(merged
            .values()
            .all(|names| names == &["가나다라통합특별시"]));
        assert_eq!(
            words(&said("가나특별자치도", &["가나도"], true)),
            ["가나", "가나도"]
        );
        assert_eq!(
            words(&said("가라특별자치도", &["가라북도"], true)),
            ["가라", "가라도", "가라북도", "가북"]
        );
        assert_eq!(words(&said("가나특별시", &[], true)), ["가나", "가나시"]);
        assert_eq!(words(&said("가나도", &[], true)), ["가나"]);
    }

    #[test]
    fn a_sigungu_is_said_by_the_names_it_had_and_no_short_one() {
        let two = said_names([
            Region {
                name: "하나시",
                former: vec!["하나군".to_owned(), "둘구".to_owned()],
                sido: false,
            },
            Region {
                name: "셋구",
                former: vec!["둘구".to_owned()],
                sido: false,
            },
        ]);
        assert_eq!(words(&two), ["둘구", "하나군"]);
        assert_eq!(two["둘구"], ["셋구", "하나시"], "one word said for two");
    }
}
