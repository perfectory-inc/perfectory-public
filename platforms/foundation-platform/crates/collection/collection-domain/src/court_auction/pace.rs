use serde::Deserialize;

/// How one endpoint group's requests-in-flight move, from the contract (AIMD; the gate is
/// `foundation_provider_pace::InFlight`, root ADR-0629).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct PaceRule {
    /// Requests in flight at the start.
    pub start: u32,
    /// The floor a decrease never goes below.
    pub min: u32,
    /// The ceiling an increase never goes above.
    pub max: u32,
    /// Clear answers in a row that earn one more request in flight.
    pub increase_after: u32,
    /// The divisor a setback applies to the current width (2 halves it).
    pub decrease_divisor: u32,
    /// A response slower than this counts as a setback, like a block.
    pub slow_response_millis: u64,
}
