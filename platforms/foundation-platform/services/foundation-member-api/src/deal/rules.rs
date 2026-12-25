//! What a request may say, and when its agent may give up on calling.

use super::{Category, Complex, Conditions, HandledBy, Inside, Purpose, Said, Side, Site};
use crate::refusal::Reason;

/// The most a member writes to the agent.
pub const MOST_WORDS: usize = 500;

/// On how many days the agent calls in vain before a request ends as `unreachable`.
pub const DAYS_CALLED: i64 = 3;

/// The 시군구 of the country are some 250.
const MOST_REGIONS: usize = 300;

/// The most parcels one request sells.
const MOST_PLACES: usize = 100;

/// Whether `conditions` are ones a request for `purpose` could have: a seller's without a listing of theirs says what they
/// sell (`sited`), and only that one does.
#[must_use]
pub fn sound(purpose: Purpose, conditions: &Conditions, sited: bool) -> bool {
    match purpose.side() {
        Side::Buy => {
            conditions.site.is_none()
                && conditions.leaseback.is_none()
                && conditions.complex.is_none()
                && looked_for(conditions)
        }
        Side::Sell => {
            // What a buyer looks for says nothing of what is sold.
            let own = Conditions {
                site: conditions.site.clone(),
                leaseback: conditions.leaseback,
                complex: conditions.complex,
                ..Conditions::default()
            };
            let back = purpose == Purpose::Leaseback;
            *conditions == own
                && conditions.site.is_some() == sited
                && conditions.site.as_ref().is_none_or(|site| {
                    there_is(site) && !(back && matches!(site.category, Category::Land))
                })
                && (back || conditions.leaseback.is_none())
                && conditions.leaseback.is_none_or(|back| {
                    [back.deposit_krw, back.monthly_rent_krw]
                        .into_iter()
                        .flatten()
                        .all(|won| won >= 0)
                })
                && conditions.complex.is_none_or(
                    |Complex {
                         inside,
                         completed_on,
                     }| completed_on.is_none() || inside == Inside::Yes,
                )
        }
    }
}

/// Whether `site` names a place.
fn there_is(site: &Site) -> bool {
    (1..=MOST_PLACES).contains(&site.place_ids.len())
        && site
            .place_ids
            .iter()
            .all(|place| (1..=100).contains(&place.trim().len()))
        && (1..=200).contains(&site.address.trim().chars().count())
        && site.price_krw.is_none_or(|won| won >= 0)
}

/// Whether someone could look for a place on `conditions`.
fn looked_for(conditions: &Conditions) -> bool {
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
        Said::Visit => matches!(
            handled_by,
            HandledBy::PlatformBrokerage | HandledBy::CoBroker
        ),
        Said::Broker => matches!(handled_by, HandledBy::Direct),
        Said::Direct => false,
        Said::Known | Said::No => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deal::Leaseback;

    #[test]
    fn a_request_asks_for_what_there_could_be() {
        let regions = |region: &str| Conditions {
            regions: vec![region.to_owned()],
            ..Conditions::default()
        };
        let sound = |conditions: &Conditions| super::sound(Purpose::Undecided, conditions, false);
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
    fn a_seller_says_what_they_sell_and_not_what_a_buyer_looks_for() {
        let site = |category| Conditions {
            site: Some(Site {
                place_ids: vec!["place-1".to_owned()],
                address: "예시도 예시시 예시동 1".to_owned(),
                category,
                price_krw: None,
            }),
            ..Conditions::default()
        };
        let factory = site(Category::Factory);
        assert!(sound(Purpose::Plain, &factory, true));
        assert!(sound(Purpose::Leaseback, &factory, true));
        assert!(!sound(Purpose::Undecided, &factory, false));
        // A listing says it already, and with none nothing else does.
        assert!(!sound(Purpose::Plain, &factory, false));
        assert!(sound(Purpose::Plain, &Conditions::default(), false));
        assert!(!sound(Purpose::Plain, &Conditions::default(), true));
        assert!(!sound(Purpose::Leaseback, &site(Category::Land), true));

        let back = |won| Conditions {
            leaseback: Some(Leaseback {
                deposit_krw: Some(won),
                ..Leaseback::default()
            }),
            ..Conditions::default()
        };
        assert!(sound(Purpose::Leaseback, &back(0), false));
        assert!(!sound(Purpose::Leaseback, &back(-1), false));
        assert!(!sound(Purpose::Plain, &back(0), false));

        let inside = |inside| Conditions {
            complex: Some(Complex {
                inside,
                completed_on: chrono::NaiveDate::from_ymd_opt(2001, 1, 1),
            }),
            ..Conditions::default()
        };
        assert!(sound(Purpose::Plain, &inside(Inside::Yes), false));
        assert!(!sound(Purpose::Plain, &inside(Inside::No), false));
        let looks = Conditions {
            regions: vec!["99999".to_owned()],
            ..Conditions::default()
        };
        assert!(!sound(Purpose::Plain, &looks, false));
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
        assert!(takes(HandledBy::CoBroker, Said::Visit));
        assert!(!takes(HandledBy::CoBroker, Said::Broker));
        assert!(takes(HandledBy::Direct, Said::Broker));
        assert!(!takes(HandledBy::PlatformBrokerage, Said::Broker));
        assert!(!takes(HandledBy::Direct, Said::Direct));
    }
}
