use super::*;

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap_or_default()
}

/// A deal of what sold whole, at `price` over its land and a tenth of it over its building.
fn whole(on: &str, zone: ZoneGroup, price: f64) -> SoldDeal {
    SoldDeal {
        day: day(on),
        zone,
        sold: SoldPart::Whole,
        price_10k_krw_per_m2: Some(price),
        price_10k_krw_per_building_m2: Some(price / 10.0),
    }
}

fn medians(prices: &[f64]) -> Option<f64> {
    area_price(PriceBasis::Land, prices.iter().copied()).median_10k_krw_per_m2
}

#[test]
fn a_median_is_of_five_prices_or_not_given() {
    assert_eq!(medians(&[10.0, 20.0, 30.0, 40.0]), None);
    assert_eq!(medians(&[90.0, 20.0, 30.0, 40.0, 10.0]), Some(30.0));
    assert_eq!(
        medians(&[10.0, 20.0, 30.0, 41.0, 50.0, 60.0]),
        Some(35.5),
        "of an even count the middle of the two in the middle"
    );
    assert_eq!(
        medians(&[1.25; 5]),
        Some(1.3),
        "a half is rounded away from nothing"
    );
}

#[test]
fn a_share_counts_and_is_in_no_price() {
    let mut deals: Vec<_> = (1..=5)
        .map(|price| whole("2099-01-01", ZoneGroup::Green, f64::from(price)))
        .collect();
    deals[4].sold = SoldPart::Share;
    deals.push(SoldDeal {
        sold: SoldPart::Unit,
        ..deals[0].clone()
    });
    let years = by_year(&deals);
    assert_eq!(years.len(), 1);
    assert_eq!(years[0].deal_count, 6);
    let counts = [
        &years[0].whole_price,
        &years[0].whole_price_by_building,
        &years[0].unit_price,
    ]
    .map(|price| (price.basis, price.deal_count));
    assert_eq!(
        counts,
        [
            (PriceBasis::Land, 4),
            (PriceBasis::Building, 4),
            (PriceBasis::Building, 1)
        ]
    );
}

#[test]
fn years_are_told_from_the_oldest() {
    let deals =
        ["2099-12-31", "2098-01-01", "2099-01-01"].map(|on| whole(on, ZoneGroup::Other, 1.0));
    let years: Vec<_> = by_year(&deals)
        .iter()
        .map(|year| (year.year, year.deal_count))
        .collect();
    assert_eq!(years, [(2098, 1), (2099, 2)]);
}

#[test]
fn the_zonings_are_of_three_years_and_in_their_order() {
    let deals = [
        whole("2099-06-30", ZoneGroup::Other, 1.0),
        whole("2096-07-01", ZoneGroup::Industrial, 1.0),
        whole("2096-06-30", ZoneGroup::Green, 1.0),
        whole("2099-07-01", ZoneGroup::Green, 1.0),
    ];
    let told = by_zone(&deals, day("2099-06-30"));
    assert_eq!(
        (told.from.as_str(), told.to.as_str()),
        ("2096-07-01", "2099-06-30")
    );
    let groups: Vec<_> = told.groups.iter().map(|group| group.zone).collect();
    assert_eq!(groups, [ZoneGroup::Industrial, ZoneGroup::Other]);
    assert_eq!(
        by_zone(&[], day("2096-02-29")).from,
        "2093-03-01",
        "the year before has no such day"
    );
}

#[test]
fn a_group_is_at_its_place() {
    for (place, zone) in ZoneGroup::PLACES.into_iter().enumerate() {
        assert_eq!(ZoneGroup::at(place), zone);
    }
    assert!(ZoneGroup::PLACES.is_sorted());
}
