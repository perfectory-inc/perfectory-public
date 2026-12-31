//! A lot number in a query (`고잔동 123-4`, `고잔동 산 12`) and the PNU prefix it names; a building number
//! after a road (`가나대로 12-3`, `가나대로 지하 12`) is read the same way.
//!
//! The ways people write one are read here and nowhere else: `번지` after it, full-width digits and dashes,
//! spaces around the dash, `산` glued to the dong (`고잔동산12`), `지하` before a building number.
//!
//! A PNU is the legal-dong code (10 digits), the mountain digit (1 land, 2 산), the main number (4)
//! and the sub number (4) (PNU contract), so a dong found by name and the number typed after it
//! name every parcel they can mean as one prefix: no address table is needed.

/// A lot number typed after a place's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lot {
    /// The words before the number: the dong or ri to find by name.
    pub place: String,
    /// `산` before the number.
    pub mountain: bool,
    /// `지하` before the number: a building number underground, never a lot number.
    pub underground: bool,
    /// The main number (본번).
    pub main: u16,
    /// The sub number (부번), when typed.
    pub sub: Option<u16>,
}

/// The lot number at the end of `query`, if it ends with one after a name.
#[must_use]
pub fn parse(query: &str) -> Option<Lot> {
    let query = plain(query);
    let query = query.trim();
    let query = query.strip_suffix("번지").unwrap_or(query).trim_end();
    let number_start = query
        .char_indices()
        .rev()
        .take_while(|(_, character)| character.is_ascii_digit() || *character == '-')
        .last()
        .map(|(at, _)| at)?;
    let (main, sub) = numbers(&query[number_start..])?;
    let head = query[..number_start].trim_end();
    // `산` is the mountain mark as a word of its own or glued to a dong or ri (`고잔동산12`); `부산 12`
    // is a name and a number.
    let (head, mountain) = match head.strip_suffix('산') {
        Some(rest)
            if rest.is_empty()
                || rest.ends_with(char::is_whitespace)
                || rest.ends_with(['동', '리']) =>
        {
            (rest.trim_end(), true)
        }
        _ => (head, false),
    };
    let (head, underground) = match head.strip_suffix("지하") {
        Some(rest) if !mountain && (rest.is_empty() || rest.ends_with(char::is_whitespace)) => {
            (rest.trim_end(), true)
        }
        _ => (head, false),
    };
    (!head.is_empty()).then(|| Lot {
        place: head.to_owned(),
        mountain,
        underground,
        main,
        sub,
    })
}

/// `query` with full-width digits as digits, every dash as `-` and no space beside a dash.
fn plain(query: &str) -> String {
    let mut plain = String::with_capacity(query.len());
    for character in query.chars() {
        let character = match character {
            '０'..='９' => {
                char::from_digit(u32::from(character) - u32::from('０'), 10).unwrap_or(character)
            }
            '－' | '‐' | '‑' | '‒' | '–' | '—' | '―' | '−' => '-',
            other => other,
        };
        if character == '-' {
            plain.truncate(plain.trim_end().len());
        } else if character.is_whitespace() && plain.ends_with('-') {
            continue;
        }
        plain.push(character);
    }
    plain
}

/// `main` or `main-sub`, each one to four digits, the main number not zero.
fn numbers(text: &str) -> Option<(u16, Option<u16>)> {
    let mut parts = text.split('-');
    let main = number(parts.next()?)?;
    let sub = parts.next().map(number);
    if parts.next().is_some() || main == 0 {
        return None;
    }
    match sub {
        Some(None) => None,
        Some(Some(sub)) => Some((main, Some(sub))),
        None => Some((main, None)),
    }
}

fn number(text: &str) -> Option<u16> {
    (!text.is_empty() && text.len() <= 4 && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// Whether `code` is a legal-dong code of a 읍면동 or a 리: the level a lot number belongs to.
#[must_use]
pub fn is_dong_code(code: &str) -> bool {
    code.len() == 10 && code.bytes().all(|byte| byte.is_ascii_digit()) && &code[5..8] != "000"
}

/// The PNU prefix of `lot` in the dong `code`.
#[must_use]
pub fn prefix(code: &str, lot: &Lot) -> String {
    let mountain = if lot.mountain { '2' } else { '1' };
    let main = lot.main;
    lot.sub.map_or_else(
        || format!("{code}{mountain}{main:04}"),
        |sub| format!("{code}{mountain}{main:04}{sub:04}"),
    )
}

/// The lot number of `pnu` as a person writes it after the dong's name (`산 12-3`, `45`).
#[must_use]
pub fn written(pnu: &str) -> Option<String> {
    if !foundation_shared_kernel::pnu::is_pnu(pnu) {
        return None;
    }
    let mountain = if &pnu[10..11] == "2" { "산 " } else { "" };
    let main: u16 = pnu[11..15].parse().ok()?;
    let sub: u16 = pnu[15..19].parse().ok()?;
    Some(if sub == 0 {
        format!("{mountain}{main}")
    } else {
        format!("{mountain}{main}-{sub}")
    })
}

/// The last characters a region's or road's word may be typed without (`안산` for `안산시`).
const NAME_SUFFIXES: [char; 10] = ['도', '시', '군', '구', '읍', '면', '동', '리', '로', '길'];

/// Whether `place`, the words typed before a number, names `full_name` word for word.
///
/// `full_name` is a region's or road's whole name (`가상도 나상시 다상읍 라상리`); `place` is its words typed in its order, spaces or none, each word
/// its own, without its last [`NAME_SUFFIXES`] character, or a word `synonyms` gives for it, and any
/// word left out. Nothing near is a match: an address is read, matched exactly, or not found
/// (`라제리` never names `라문리`), so a lot number is never answered in another region.
#[must_use]
pub fn names(
    place: &str,
    full_name: &str,
    synonyms: &std::collections::BTreeMap<String, Vec<String>>,
) -> bool {
    let typed = unspaced(place);
    !typed.is_empty() && reads_all(&typed, &forms(full_name, synonyms))
}

/// Whether `typed` is all of `name`, or a word `synonyms` gives for it, with the words `above` it as [`names`] reads them.
///
/// Part of a name is not it: `가상` is neither `가상동` nor `가상일반산업단지`.
#[must_use]
pub fn is_name(
    typed: &str,
    above: &str,
    name: &str,
    synonyms: &std::collections::BTreeMap<String, Vec<String>>,
) -> bool {
    let typed = unspaced(typed).to_lowercase();
    let said = synonyms
        .iter()
        .filter(|(_, words)| words.iter().any(|named| named == name))
        .map(|(said, _)| said.as_str());
    let above = forms(above, synonyms);
    std::iter::once(name).chain(said).any(|name| {
        typed
            .strip_suffix(&unspaced(name).to_lowercase())
            .is_some_and(|rest| reads_all(rest, &above))
    })
}

/// `text` as one word, its digits and dashes as [`plain`] writes them.
fn unspaced(text: &str) -> String {
    plain(text).split_whitespace().collect()
}

/// What each word of `full_name` may be typed as: itself, it without its last [`NAME_SUFFIXES`] character, or a word
/// `synonyms` gives for it.
fn forms(
    full_name: &str,
    synonyms: &std::collections::BTreeMap<String, Vec<String>>,
) -> Vec<Vec<String>> {
    full_name
        .split_whitespace()
        .map(|word| {
            let mut forms = vec![word.to_owned()];
            if let Some(stem) = word.strip_suffix(NAME_SUFFIXES) {
                if stem.chars().count() >= 2 {
                    forms.push(stem.to_owned());
                }
            }
            forms.extend(
                synonyms
                    .iter()
                    .filter(|(_, words)| words.iter().any(|named| named == word))
                    .map(|(said, _)| said.clone()),
            );
            forms
        })
        .collect()
}

/// Whether the words typed above `place`'s last word name `full_name`'s words above its last.
///
/// Word for word (`names`): what a near hit must still match exactly. `다상읍 라재리` may mean `… 다상읍 라상리`,
/// never a ri of another 읍, and `다상읍라재리` is read as it is; `라재리` alone gives nothing above it.
#[must_use]
pub fn names_above(
    place: &str,
    full_name: &str,
    synonyms: &std::collections::BTreeMap<String, Vec<String>>,
) -> bool {
    let (above, last) = full_name.rsplit_once(' ').unwrap_or(("", full_name));
    left_of_last(&plain(place), &forms(above, synonyms), false)
        .iter()
        .any(|rest| !holds_a_region(rest) || holds_a_region(last))
}

/// The road names `place` may end with in the region `full_name`: its last word, or what is left of it after regions
/// typed in it with no space (`나상시가나대로`).
///
/// The words before are the region's as [`names`] reads them, or a dong or ri, which a road's whole name does not have.
#[must_use]
pub fn roads_in(
    place: &str,
    full_name: &str,
    synonyms: &std::collections::BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    left_of_last(&plain(place), &forms(full_name, synonyms), true)
        .into_iter()
        .filter(|rest| rest.ends_with(['로', '길']))
        .map(str::to_owned)
        .collect()
}

/// A region's whole names: `display_name`, and it with each former name (`aliases`, a code that
/// moved into it) for its last word.
#[must_use]
pub fn region_names(display_name: &str, aliases: &[String]) -> Vec<String> {
    let above = display_name.rsplit_once(' ').map_or("", |(above, _)| above);
    std::iter::once(display_name.to_owned())
        .chain(
            aliases
                .iter()
                .map(|alias| format!("{above} {alias}").trim().to_owned()),
        )
        .collect()
}

/// `place` without its words of a dong or ri (`다상읍`, `라상리`, `마상1가`), none when it ends with one: a road's
/// whole name stops at its 시군구, and a road name is one within it.
#[must_use]
pub fn road_words(place: &str) -> Option<String> {
    let place = plain(place);
    let words: Vec<&str> = place.split_whitespace().collect();
    if words.last().is_none_or(|last| is_dong_word(last)) {
        return None;
    }
    let road: Vec<&str> = words
        .into_iter()
        .filter(|word| !is_dong_word(word))
        .collect();
    Some(road.join(" "))
}

/// Whether `word` ends as a dong's or a ri's name does.
fn is_dong_word(word: &str) -> bool {
    word.ends_with(['읍', '면', '동', '리', '가'])
}

/// Whether `word` holds a region's name and what stands below it (`나상시라상리`), as few names do by themselves (`압구정동`).
fn holds_a_region(word: &str) -> bool {
    let letters: Vec<char> = word.chars().collect();
    letters.len() > 3
        && letters[1..letters.len() - 2]
            .iter()
            .any(|letter| ['시', '군', '구', '읍', '면'].contains(letter))
}

/// Whether all of `typed` is forms of `forms`' words, each once, in their order.
fn reads_all(typed: &str, forms: &[Vec<String>]) -> bool {
    rests(typed, forms).iter().any(|(rest, _)| rest.is_empty())
}

/// What may be left of `place`'s last word: every word read as [`rests`] reads one, on from the word before it, of which
/// nothing is left but, with `dongs`, a dong's or ri's name.
fn left_of_last<'place>(
    place: &'place str,
    forms: &[Vec<String>],
    dongs: bool,
) -> Vec<&'place str> {
    let mut left = vec![("", forms)];
    for word in place.split_whitespace() {
        left = left
            .into_iter()
            .filter(|(rest, _)| {
                rest.is_empty() || (dongs && is_dong_word(rest) && !holds_a_region(rest))
            })
            .flat_map(|(_, forms)| rests(word, forms))
            .collect();
    }
    left.into_iter().map(|(rest, _)| rest).collect()
}

/// What is left of `typed` after forms of `forms`' words in their order, any word left out and none read too, each with the
/// words after the last one read.
fn rests<'typed, 'forms>(
    typed: &'typed str,
    forms: &'forms [Vec<String>],
) -> Vec<(&'typed str, &'forms [Vec<String>])> {
    let mut left = vec![(typed, forms)];
    for (at, word) in forms.iter().enumerate() {
        for form in word {
            if let Some(rest) = typed.strip_prefix(form.as_str()) {
                left.extend(rests(rest, &forms[at + 1..]));
            }
        }
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_names_a_region_only_word_for_word() {
        let synonyms =
            std::collections::BTreeMap::from([("가상".to_owned(), vec!["가상도".to_owned()])]);
        let region = "가상도 나상시 다상읍 라상리";
        for typed in [
            "라상리",
            "다상읍 라상리",
            "가상도 나상시 다상읍 라상리",
            "가상 나상 라상리",
            "나상시다상읍라상리",
            "라상",
        ] {
            assert!(names(typed, region, &synonyms), "{typed}");
        }
        // One letter off is another ri: its same lot number is not this one (owner report 2026-12-22).
        for typed in [
            "라제리",
            "다상읍 라제리",
            "마상시 라상리",
            "라상리 다상읍",
            "라",
            "",
        ] {
            assert!(!names(typed, region, &synonyms), "{typed}");
        }
        let former = region_names(region, &["옛라리".to_owned()]);
        assert_eq!(former[1], "가상도 나상시 다상읍 옛라리");
        assert!(former
            .iter()
            .any(|name| names("다상읍 옛라리", name, &synonyms)));
        assert!(
            names_above("다상읍 라재리", region, &synonyms),
            "a near ri under the 읍 typed"
        );
        assert!(
            names_above("라재리", region, &synonyms),
            "nothing above typed"
        );
        assert!(
            !names_above("마상읍 라상리", region, &synonyms),
            "another 읍"
        );
        assert!(
            !names_above("마상도 나상시 다상읍 라상리", region, &synonyms),
            "another 도"
        );
        // With no space the regions are read all the same: another city's lot is no candidate.
        for typed in [
            "나상시라재리",
            "가상나상시다상읍라재리",
            "가상도 나상시라재리",
        ] {
            assert!(names_above(typed, region, &synonyms), "{typed}");
        }
        for typed in ["마상시라재리", "가상도마상시라재리", "가상도 마상시라재리"]
        {
            assert!(!names_above(typed, region, &synonyms), "{typed}");
        }
        assert!(
            names_above("다시마둥", "가상도 나상시 다시마동", &synonyms),
            "a name that is itself so written"
        );
        let road = "가상도 나상시 가나대로";
        assert!(names(
            &road_words("나상시 다상읍 가나대로").unwrap_or_default(),
            road,
            &synonyms
        ));
        assert!(!names(
            &road_words("나상시 가다대로").unwrap_or_default(),
            road,
            &synonyms
        ));
        // A lot number's words end with its dong: no road is asked for.
        assert_eq!(road_words("가상도 나상시 다상동"), None);
        assert_eq!(road_words("마상3가"), None);
    }

    #[test]
    fn a_name_is_named_by_all_of_it_and_never_by_a_part() {
        let synonyms = std::collections::BTreeMap::from([(
            "가상광역시".to_owned(),
            vec!["가상특별시".to_owned()],
        )]);
        let above = "가상특별시 나상구";
        for typed in [
            "다상동",
            "나상 다상동",
            "가상광역시 나상구 다상동",
            "가상특별시다상동",
        ] {
            assert!(is_name(typed, above, "다상동", &synonyms), "{typed}");
        }
        for typed in [
            "다상",
            "나상구",
            "마상구 다상동",
            "다상동 1",
            "새다상동",
            "",
        ] {
            assert!(!is_name(typed, above, "다상동", &synonyms), "{typed}");
        }
        assert!(
            is_name("가상광역시", "", "가상특별시", &synonyms),
            "a former name"
        );
        assert!(is_name("다상 ptc", "", "다상PTC", &synonyms));
        assert!(!is_name("다상", "", "다상 PTC", &synonyms));
        assert!(!is_name("PTC", "", "다상 PTC", &synonyms));
    }

    /// 2026-12-23: a lot under a 시도 that had been renamed was found by its new whole name alone.
    #[test]
    fn a_renamed_region_above_a_dong_is_read_by_its_short_old_and_new_name() {
        let now = |name: &str| vec![name.to_owned()];
        let said = std::collections::BTreeMap::from([
            ("가나".to_owned(), now("가나다라통합특별시")),
            ("가나시".to_owned(), now("가나다라통합특별시")),
            ("가나광역시".to_owned(), now("가나다라통합특별시")),
            ("하나군".to_owned(), now("하나시")),
        ]);
        let region = "가나다라통합특별시 하나시 둘동";
        for typed in [
            "가나 둘동",
            "가나시 둘동",
            "가나광역시 하나시 둘동",
            "가나다라통합특별시 하나시 둘동",
            "가나광역시 하나군 둘동",
            "하나군 둘동",
        ] {
            assert!(names(typed, region, &said), "{typed}");
        }
        assert!(!names("마바광역시 둘동", region, &said), "another 시도");
    }

    fn lot(place: &str, mountain: bool, main: u16, sub: Option<u16>) -> Lot {
        Lot {
            place: place.to_owned(),
            mountain,
            underground: false,
            main,
            sub,
        }
    }

    #[test]
    fn the_ways_people_write_a_lot_are_one_lot() {
        let lot_123_4 = Some(lot("가상동", false, 123, Some(4)));
        for written in [
            "가상동 123-4번지",
            "가상동 123 - 4",
            "가상동 １２３－４",
            "가상동 123–4 번지",
        ] {
            assert_eq!(parse(written), lot_123_4, "{written}");
        }
        assert_eq!(parse("가상동 12번지"), Some(lot("가상동", false, 12, None)));
        assert_eq!(parse("가상동산12"), Some(lot("가상동", true, 12, None)));
        assert_eq!(parse("가상리산 3-1"), Some(lot("가상리", true, 3, Some(1))));
        assert_eq!(
            parse("가상동 산 12번지"),
            Some(lot("가상동", true, 12, None))
        );
    }

    #[test]
    fn jiha_before_a_number_is_an_underground_building_number() {
        let underground = |place: &str, main, sub| Lot {
            underground: true,
            ..lot(place, false, main, sub)
        };
        assert_eq!(
            parse("가나대로 지하 12"),
            Some(underground("가나대로", 12, None))
        );
        assert_eq!(
            parse("가나대로 지하12-3"),
            Some(underground("가나대로", 12, Some(3)))
        );
        // A name ending in 지하 is a name.
        assert_eq!(parse("가지하 5"), Some(lot("가지하", false, 5, None)));
        assert_eq!(parse("지하 12"), None);
    }

    #[test]
    fn a_name_then_a_number_is_a_lot() {
        assert_eq!(
            parse("가상동 123-4"),
            Some(lot("가상동", false, 123, Some(4)))
        );
        assert_eq!(parse(" 가상동 12 "), Some(lot("가상동", false, 12, None)));
        assert_eq!(parse("가상동123"), Some(lot("가상동", false, 123, None)));
        assert_eq!(
            parse("가상동 산 12-3"),
            Some(lot("가상동", true, 12, Some(3)))
        );
        assert_eq!(parse("가상동 산12"), Some(lot("가상동", true, 12, None)));
        assert_eq!(
            parse("가상시 가상동 7"),
            Some(lot("가상시 가상동", false, 7, None))
        );
    }

    #[test]
    fn a_name_ending_in_san_is_still_a_name() {
        assert_eq!(parse("가산 12"), Some(lot("가산", false, 12, None)));
    }

    #[test]
    fn what_is_not_a_lot_is_refused() {
        assert_eq!(parse("가상동"), None);
        assert_eq!(parse("123"), None);
        assert_eq!(parse("산 12"), None);
        assert_eq!(parse("가상동 0"), None);
        assert_eq!(parse("가상동 12345"), None);
        assert_eq!(parse("가상동 1-2-3"), None);
        assert_eq!(parse("가상동 12-"), None);
    }

    #[test]
    fn a_lot_names_its_pnu_prefix() -> Result<(), &'static str> {
        let typed = parse("가상동 산 12-3").ok_or("not a lot")?;
        assert_eq!(prefix("9999910100", &typed), "9999910100200120003");
        let typed = parse("가상동 45").ok_or("not a lot")?;
        assert_eq!(prefix("9999910100", &typed), "999991010010045");
        assert!(is_dong_code("9999910100"));
        assert!(!is_dong_code("9999900000"));
        assert_eq!(written("9999910100200120003").as_deref(), Some("산 12-3"));
        assert_eq!(written("9999910100100450000").as_deref(), Some("45"));
        Ok(())
    }
}
