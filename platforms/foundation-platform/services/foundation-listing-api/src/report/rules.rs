//! What a report may say and how a reviewer decides it (`x-listing.report` of the listing contract).

use serde::Deserialize;

/// The reason that names nothing its lister could put right: staff who restrict for it write them why.
pub const OTHER: &str = "other";

/// What a decision does beyond being recorded.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Nothing.
    None,
    /// Takes the listing down, until staff take that back.
    Close,
    /// Tells the owner.
    NotifyOwner,
    /// Keeps the owner and the office or business from putting a listing out for a while.
    RestrictPosting,
}

/// A reason a report may give.
#[derive(Debug, Deserialize)]
pub struct Reason {
    /// Its code.
    pub code: String,
}

/// A decision a reviewer may make.
#[derive(Debug, Deserialize)]
pub struct Decision {
    /// Its name.
    pub decision: String,
    /// What it does.
    pub effect: Effect,
    /// The days a restriction may last, for one that restricts.
    #[serde(default)]
    pub days: Vec<i64>,
}

/// `x-listing.report`.
#[derive(Debug, Deserialize)]
pub struct Reporting {
    /// The reasons.
    pub reasons: Vec<Reason>,
    /// The longest memo.
    pub memo_max_chars: usize,
    /// How many reports one member files in 24 hours.
    pub per_member_per_day: i64,
    /// The decisions.
    pub decisions: Vec<Decision>,
}

impl Reporting {
    /// Whether a report may give the reason `code`.
    #[must_use]
    pub fn has_reason(&self, code: &str) -> bool {
        self.reasons.iter().any(|reason| reason.code == code)
    }

    /// What the decision `name` does, when the contract has it.
    #[must_use]
    pub fn effect(&self, name: &str) -> Option<Effect> {
        let decision = self.decisions.iter().find(|one| one.decision == name)?;
        Some(decision.effect)
    }

    /// The decision `name`, when the contract has it and `days` is what it takes: one of its days when it restricts,
    /// none when it does not.
    #[must_use]
    pub fn decision(&self, name: &str, days: Option<i64>) -> Option<&Decision> {
        self.decisions
            .iter()
            .find(|decision| decision.decision == name)
            .filter(|decision| {
                days.map_or(decision.days.is_empty(), |days| {
                    decision.days.contains(&days)
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Context as _;

    use super::{Effect, Reporting, OTHER};

    #[test]
    fn a_decision_takes_its_days_and_no_other() -> anyhow::Result<()> {
        let schema = crate::fields::schema()?;
        let report: Reporting = serde_json::from_value(schema["x-listing"]["report"].clone())?;
        let effect = |name, days| report.decision(name, days).map(|decision| decision.effect);
        assert_eq!(effect("dismiss", None), Some(Effect::None));
        assert_eq!(effect("take_down", None), Some(Effect::Close));
        assert_eq!(effect("take_down", Some(7)), None);
        assert_eq!(effect("restrict", Some(30)), Some(Effect::RestrictPosting));
        assert_eq!(effect("restrict", Some(31)), None);
        assert_eq!(effect("restrict", None), None);
        assert_eq!(effect("burn", None), None);
        let reason = report.reasons.first().context("no reasons")?;
        assert!(report.has_reason(&reason.code) && !report.has_reason("none of them"));
        assert!(report.has_reason(OTHER));
        Ok(())
    }
}
