//! What a request may say, and when its agent may give up on calling.

use super::{Conditions, HandledBy, Said};
use crate::refusal::Reason;

/// The most a member writes to the agent.
pub const MOST_WORDS: usize = 500;

/// On how many days the agent calls in vain before a request ends as `unreachable`.
pub const DAYS_CALLED: i64 = 3;

/// The 시군구 of the country are some 250.
const MOST_REGIONS: usize = 300;

/// Whether someone could look for a place on `conditions`.
#[must_use]
pub fn sound(conditions: &Conditions) -> bool {
    /// From nothing up, and not upside down.
    fn range<T: PartialOrd + Default + Copy>(least: Option<T>, most: Option<T>) -> bool {
        let there = |end: Option<T>| end.is_none_or(|end| end >= T::default());
        there(least) && there(most) && least.zip(most).is_none_or(|(least, most)| least <= most)
    }
    conditions.regions.len() <= MOST_REGIONS
        && conditions.categories.len() <= 3
        && conditions
            .regions
            .iter()
            .all(|region| region.len() == 5 && region.bytes().all(|byte| byte.is_ascii_digit()))
        && range(conditions.price_min_krw, conditions.price_max_krw)
        && range(conditions.land_area_min_m2, conditions.land_area_max_m2)
        && range(
            conditions.building_area_min_m2,
            conditions.building_area_max_m2,
        )
}

/// What the member tells the agent, trimmed: nothing when it is empty.
///
/// # Errors
/// It is past [`MOST_WORDS`].
pub fn note(said: Option<&str>) -> Result<Option<&str>, Reason> {
    match said.map(str::trim).filter(|said| !said.is_empty()) {
        Some(said) if said.chars().count() > MOST_WORDS => Err(Reason::ValuesInvalid),
        said => Ok(said),
    }
}

/// Whether a member may answer `said` of a listing of `handled_by`.
///
/// No agent shows one its owner lists themselves, that one alone is left to the brokerage, and that they wrote to its
/// owner is not theirs to say.
#[must_use]
pub const fn takes(handled_by: HandledBy, said: Said) -> bool {
    match said {
        Said::Visit => matches!(handled_by, HandledBy::PlatformBrokerage),
        Said::Broker => matches!(handled_by, HandledBy::Direct),
        Said::Direct => false,
        Said::Known | Said::No => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_asks_for_what_there_could_be() {
        let regions = |region: &str| Conditions {
            regions: vec![region.to_owned()],
            ..Conditions::default()
        };
        assert!(sound(&Conditions::default()));
        assert!(sound(&regions("99999")));
        assert!(!sound(&regions("9999")));
        assert!(!sound(&regions("9999a")));
        let price = |least, most| Conditions {
            price_min_krw: least,
            price_max_krw: most,
            ..Conditions::default()
        };
        assert!(sound(&price(Some(1), Some(1))));
        assert!(sound(&price(None, Some(0))));
        assert!(!sound(&price(Some(2), Some(1))));
        assert!(!sound(&price(Some(-1), None)));
        let area = |least| Conditions {
            land_area_min_m2: Some(least),
            ..Conditions::default()
        };
        assert!(sound(&area(0.5)));
        assert!(!sound(&area(f64::NAN)));
    }

    #[test]
    fn a_note_is_trimmed_and_not_past_its_length() {
        assert_eq!(note(None), Ok(None));
        assert_eq!(note(Some("  ")), Ok(None));
        assert_eq!(note(Some(" 말 ")), Ok(Some("말")));
        assert_eq!(note(Some(&"가".repeat(501))), Err(Reason::ValuesInvalid));
    }

    #[test]
    fn an_owners_own_listing_is_left_to_the_brokerage_and_not_visited() {
        assert!(!takes(HandledBy::Direct, Said::Visit));
        assert!(takes(HandledBy::Direct, Said::No));
        assert!(takes(HandledBy::PlatformBrokerage, Said::Visit));
        assert!(takes(HandledBy::Direct, Said::Broker));
        assert!(!takes(HandledBy::PlatformBrokerage, Said::Broker));
        assert!(!takes(HandledBy::Direct, Said::Direct));
    }
}
