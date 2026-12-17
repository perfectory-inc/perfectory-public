//! An operator's `run_now` of an AWS lane and the rule its reason meets (root ADR-0282).
//!
//! The ledger (`catalog.operator_action`) refuses the same things; this is checked first so the
//! caller is told which rule failed instead of receiving a database error.

/// The ledger's name of the one action the console asks (root ADR-0282 §4).
pub const RUN_NOW: &str = "run_now";

/// How long a `run_now` request may wait to be consumed (root ADR-0282 §4).
pub const RUN_NOW_EXPIRY_MINUTES: i64 = 10;

/// The longest reason the ledger keeps, in characters.
pub const MAX_REASON_CHARS: usize = 300;

/// Why an operator request is refused before it reaches the ledger.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum OperatorActionError {
    /// The reason is blank, longer than [`MAX_REASON_CHARS`], or holds a control character.
    #[error("the reason must be one line of 1 to 300 characters")]
    InvalidReason,
}

/// Checks a reason the way the ledger does: not blank, at most [`MAX_REASON_CHARS`], no control
/// character (one line).
///
/// # Errors
/// Returns [`OperatorActionError::InvalidReason`] when it is not.
pub fn check_reason(reason: &str) -> Result<(), OperatorActionError> {
    let fits = !reason.trim().is_empty()
        && reason.chars().count() <= MAX_REASON_CHARS
        && !reason.chars().any(char::is_control);
    if fits {
        Ok(())
    } else {
        Err(OperatorActionError::InvalidReason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_is_one_line_of_one_to_three_hundred_characters() {
        assert_eq!(check_reason("원천 회차 확인 뒤 한 번 돌림"), Ok(()));
        assert_eq!(check_reason(&"가".repeat(300)), Ok(()));
        for wrong in [
            String::new(),
            "   ".to_owned(),
            "two\nlines".to_owned(),
            "a\ttab".to_owned(),
            "가".repeat(301),
        ] {
            assert_eq!(
                check_reason(&wrong),
                Err(OperatorActionError::InvalidReason)
            );
        }
    }
}
