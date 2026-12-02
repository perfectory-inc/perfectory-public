use std::time::Duration;

use super::{InFlight, InFlightRule};

fn rule() -> InFlightRule {
    InFlightRule {
        start: 4,
        min: 1,
        max: 8,
        increase_after: 3,
        decrease_factor: 0.5,
        slow_answer: Duration::from_secs(2),
    }
}

#[test]
fn it_starts_at_the_rules_start_width() {
    assert_eq!(InFlight::new(rule()).map(|gate| gate.width()).ok(), Some(4));
}

#[test]
fn a_streak_of_clear_answers_widens_by_one_up_to_the_max() {
    let Ok(gate) = InFlight::new(rule()) else {
        return;
    };
    for _ in 0..3 {
        gate.answered(Duration::from_millis(100));
    }
    assert_eq!(gate.width(), 5);
    for _ in 0..30 {
        gate.answered(Duration::from_millis(100));
    }
    assert_eq!(gate.width(), rule().max);
}

#[test]
fn a_setback_halves_the_width_down_to_the_min() {
    let Ok(gate) = InFlight::new(rule()) else {
        return;
    };
    gate.setback();
    assert_eq!(gate.width(), 2);
    gate.setback();
    gate.setback();
    assert_eq!(gate.width(), rule().min);
}

#[test]
fn a_slow_answer_is_a_setback_and_breaks_the_streak() {
    let Ok(gate) = InFlight::new(rule()) else {
        return;
    };
    gate.answered(Duration::from_millis(100));
    gate.answered(Duration::from_millis(100));
    gate.answered(Duration::from_secs(3));
    assert_eq!(gate.width(), 2);
}

#[test]
fn a_rule_with_its_floor_above_its_ceiling_is_refused() {
    assert!(InFlight::new(InFlightRule { min: 9, ..rule() }).is_err());
}

#[tokio::test]
async fn no_more_than_the_width_are_in_flight() {
    let Ok(gate) = InFlight::new(InFlightRule { start: 1, ..rule() }) else {
        return;
    };
    let first = gate.acquire().await;
    let second = tokio::time::timeout(Duration::from_millis(30), gate.acquire()).await;
    assert!(
        second.is_err(),
        "a second request waits while the width is one"
    );
    drop(first);
    assert!(tokio::time::timeout(Duration::from_secs(1), gate.acquire())
        .await
        .is_ok());
}
