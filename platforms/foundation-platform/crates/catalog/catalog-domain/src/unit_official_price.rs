//! The reference date of a unit's official price.

/// Whether a reference date has the wire contract's eight ASCII digits (YYYYMMDD).
#[must_use]
pub fn valid_base_date(value: &str) -> bool {
    value.len() == 8 && value.bytes().all(|byte| byte.is_ascii_digit())
}
