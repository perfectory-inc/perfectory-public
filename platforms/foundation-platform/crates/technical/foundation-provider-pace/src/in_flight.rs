use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use tower_resilience_core::aimd::{AimdConfig, AimdConfigError, AimdController};

/// How one provider's requests in flight move: Netflix-style AIMD (tower-resilience-core's
/// `AimdController`). For a website the start is today's measured width (root ADR-0629 §5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InFlightRule {
    /// Requests in flight at the start.
    pub start: usize,
    /// The floor a decrease never goes below (at least 1).
    pub min: usize,
    /// The ceiling an increase never goes above.
    pub max: usize,
    /// Clear, timely answers in a row that earn one more request in flight.
    pub increase_after: u32,
    /// What a setback multiplies the width by (0.5 halves it).
    pub decrease_factor: f64,
    /// An answer slower than this is a setback, like a block.
    pub slow_answer: Duration,
}

#[derive(Debug, Default)]
struct State {
    in_flight: usize,
    clear_streak: u32,
}

/// The live width of one provider (or endpoint group) and the requests in flight under it.
pub struct InFlight {
    controller: AimdController,
    rule: InFlightRule,
    state: Mutex<State>,
    freed: Notify,
}

impl std::fmt::Debug for InFlight {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InFlight")
            .field("width", &self.width())
            .field("rule", &self.rule)
            .finish_non_exhaustive()
    }
}

/// One request's place under an [`InFlight`]; dropping it frees the place.
#[derive(Debug)]
pub struct InFlightPermit<'a> {
    gate: &'a InFlight,
}

impl Drop for InFlightPermit<'_> {
    fn drop(&mut self) {
        self.gate.state().in_flight -= 1;
        self.gate.freed.notify_waiters();
    }
}

impl InFlight {
    /// A gate at the rule's start width.
    ///
    /// # Errors
    /// When the rule's bounds or decrease factor are invalid (`min` above `max`, a factor outside
    /// `[0, 1)`).
    pub fn new(rule: InFlightRule) -> Result<Self, AimdConfigError> {
        let controller = AimdController::new(
            AimdConfig::default()
                .with_initial_limit(rule.start)
                .with_min_limit(rule.min.max(1))
                .with_max_limit(rule.max.max(1))
                .with_increase_by(1)
                .with_decrease_factor(rule.decrease_factor),
        )?;
        Ok(Self {
            controller,
            rule,
            state: Mutex::new(State::default()),
            freed: Notify::new(),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The width allowed now.
    #[must_use]
    pub fn width(&self) -> usize {
        self.controller.limit()
    }

    /// Waits until fewer requests than the width are in flight, then takes a place.
    pub async fn acquire(&self) -> InFlightPermit<'_> {
        loop {
            let freed = self.freed.notified();
            tokio::pin!(freed);
            freed.as_mut().enable();
            let taken = {
                let mut state = self.state();
                let free = state.in_flight < self.width();
                state.in_flight += usize::from(free);
                free
            };
            if taken {
                return InFlightPermit { gate: self };
            }
            freed.await;
        }
    }

    /// A clear answer that took `elapsed`: after `increase_after` timely ones in a row the width
    /// grows by one; a slow one is a setback.
    pub fn answered(&self, elapsed: Duration) {
        if elapsed >= self.rule.slow_answer {
            self.setback();
            return;
        }
        let grow = {
            let mut state = self.state();
            state.clear_streak += 1;
            let grow = state.clear_streak >= self.rule.increase_after.max(1);
            if grow {
                state.clear_streak = 0;
            }
            grow
        };
        if grow {
            self.controller.record_success();
            self.freed.notify_waiters();
        }
    }

    /// A block or a slow answer: the width shrinks by the rule's factor (never below its floor)
    /// and the streak starts again.
    pub fn setback(&self) {
        self.state().clear_streak = 0;
        self.controller.record_failure();
    }
}

#[cfg(test)]
mod tests;
