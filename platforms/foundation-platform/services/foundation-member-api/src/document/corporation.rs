//! What tells a corporation from a person: what its name holds and how its registration number (법인등록번호) is made.

/// What a corporation's name holds; a person's never does.
pub const CORPORATE: [&str; 9] = [
    "회사", "(주)", "㈜", "법인", "조합", "재단", "사단", "공사", "공단",
];

/// Whether `number` starts as a corporation's registration number: its registry's code (four digits, from 1101 to 2850)
/// and its kind's (two, from 11 to 86), by the rule on registration numbers (별표 2, 3).
#[must_use]
pub fn starts_as_corporations(number: &str) -> bool {
    let two = |at: usize| {
        number
            .get(at..at + 2)
            .and_then(|two| two.parse::<u32>().ok())
    };
    matches!(two(0), Some(11..=28)) && matches!(two(4), Some(11..=15 | 21 | 22 | 31..=86))
}

/// Whether `number` is 13 digits, the last a corporation's registration number's check digit (weights 1, 2, 1, 2, …).
#[must_use]
pub fn is_corporate(number: &str) -> bool {
    let digits: Vec<u32> = number.chars().filter_map(|c| c.to_digit(10)).collect();
    let [body @ .., check] = digits.as_slice() else {
        return false;
    };
    let sum: u32 = body
        .iter()
        .zip([1, 2].into_iter().cycle())
        .map(|(digit, weight)| digit * weight)
        .sum();
    digits.len() == 13 && (10 - sum % 10) % 10 == *check
}
