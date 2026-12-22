//! Reference-date official prices indexed by a unit's parcel, dong and ho.

/// One reference date's official assessment, in the source's integer won.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnitOfficialPrice {
    /// Assessment reference date in YYYYMMDD format.
    pub base_date: String,
    /// Official assessed value in won.
    pub price_won: i64,
}

/// Whether a reference date has the wire contract's eight ASCII digits (YYYYMMDD).
#[must_use]
pub fn valid_base_date(value: &str) -> bool {
    value.len() == 8 && value.bytes().all(|byte| byte.is_ascii_digit())
}
