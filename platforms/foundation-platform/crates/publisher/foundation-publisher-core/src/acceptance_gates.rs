//! The acceptance gates' numbers, read from their one list (root ADR-0647).
//!
//! `infra/lakehouse/contracts/acceptance-gates.contract.json` declares every bound that accepts or
//! refuses data as one ODCS v3.1.0 `DataQuality` entry: what the gate measures, its numbers, and each
//! number's unit and reason. A gate's code asks this module for its numbers by the gate's id and
//! never writes one itself (`scripts/guard/acceptance-gates-come-from-the-list.sh`); the Python
//! reader is `infra/lakehouse/spark/jobs/acceptance_gates.py`, over the same list. The gate is still
//! judged where it runs, before anything is written; only its numbers live in the list, with the
//! tables it judges, on which the code locations declare its check (`crate::pipes::gate_verdict`).

use std::fmt;
use std::sync::OnceLock;

use anyhow::{anyhow, bail, Context};
use serde_json::Value;

const LIST: &str =
    include_str!("../../../../infra/lakehouse/contracts/acceptance-gates.contract.json");
const SCHEMA_VERSION: &str = "foundation-platform.acceptance_gates.v1";

/// An ODCS v3.1.0 `DataQualityOperators` comparison of a measured number with one bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    /// `mustBeLessThan`.
    LessThan,
    /// `mustBeLessOrEqualTo`.
    LessOrEqualTo,
    /// `mustBeGreaterThan`.
    GreaterThan,
    /// `mustBeGreaterOrEqualTo`.
    GreaterOrEqualTo,
}

impl Operator {
    const ALL: [Self; 4] = [
        Self::LessThan,
        Self::LessOrEqualTo,
        Self::GreaterThan,
        Self::GreaterOrEqualTo,
    ];

    const fn key(self) -> &'static str {
        match self {
            Self::LessThan => "mustBeLessThan",
            Self::LessOrEqualTo => "mustBeLessOrEqualTo",
            Self::GreaterThan => "mustBeGreaterThan",
            Self::GreaterOrEqualTo => "mustBeGreaterOrEqualTo",
        }
    }

    const fn symbol(self) -> &'static str {
        match self {
            Self::LessThan => "<",
            Self::LessOrEqualTo => "<=",
            Self::GreaterThan => ">",
            Self::GreaterOrEqualTo => ">=",
        }
    }
}

/// One threshold of a gate: a measured value passes when `measured <operator> value`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bound {
    /// How the measured value is compared.
    pub operator: Operator,
    /// What it is compared with.
    pub value: f64,
}

impl Bound {
    /// Whether `measured` passes the bound.
    #[must_use]
    pub const fn admits(self, measured: f64) -> bool {
        match self.operator {
            Operator::LessThan => measured < self.value,
            Operator::LessOrEqualTo => measured <= self.value,
            Operator::GreaterThan => measured > self.value,
            Operator::GreaterOrEqualTo => measured >= self.value,
        }
    }
}

impl fmt::Display for Bound {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}", self.operator.symbol(), self.value)
    }
}

/// The threshold `name` of the gate `gate`, with the one ODCS operator it is compared by.
///
/// # Errors
/// The list does not declare the gate or the threshold, or the threshold has no single operator.
pub fn threshold(gate: &str, name: &str) -> anyhow::Result<Bound> {
    let declared = named(gate, "thresholds", name)?;
    let mut compared = Operator::ALL.into_iter().filter_map(|operator| {
        declared[operator.key()]
            .as_f64()
            .map(|value| Bound { operator, value })
    });
    match (compared.next(), compared.next()) {
        (Some(bound), None) => Ok(bound),
        _ => bail!(
            "acceptance-gates.contract.json: {gate}.{name} needs exactly one numeric ODCS operator"
        ),
    }
}

/// The threshold of `key` in a gate keyed by it (`implementation.keyedBy`: a table, a file), else the gate's
/// `implementation.default`.
///
/// # Errors
/// The list declares no threshold for `key` and no default, or the one it names is malformed.
pub fn threshold_for(gate: &str, key: &str) -> anyhow::Result<Bound> {
    let implementation = &entry(gate)?["implementation"];
    if !implementation["thresholds"][key].is_null() {
        return threshold(gate, key);
    }
    let default = implementation["default"].as_str().with_context(|| {
        format!("acceptance-gates.contract.json: acceptance gate {gate} declares no threshold for {key} and no default")
    })?;
    threshold(gate, default)
}

/// The threshold `name` of the gate `gate` as a whole number, as declared: a bound on a count (rows).
///
/// # Errors
/// The list does not declare the gate or the threshold, or its bound is not a whole non-negative number.
pub fn threshold_count(gate: &str, name: &str) -> anyhow::Result<u64> {
    let declared = named(gate, "thresholds", name)?;
    Operator::ALL
        .iter()
        .find_map(|operator| declared[operator.key()].as_u64())
        .with_context(|| format!("acceptance-gates.contract.json: {gate}.{name} is not a count"))
}

/// The argument `name` of the gate `gate` as a count: a whole, non-negative number (a minimum sample).
///
/// # Errors
/// The list does not declare the gate or the argument, or its value is not a whole non-negative number.
pub fn count(gate: &str, name: &str) -> anyhow::Result<u64> {
    named(gate, "arguments", name)?["value"]
        .as_u64()
        .with_context(|| format!("acceptance-gates.contract.json: {gate}.{name} is not a count"))
}

/// The argument `name` of the gate `gate`: a parameter of its measure (a floor, a minimum sample).
///
/// # Errors
/// The list does not declare the gate or the argument, or the argument's value is not a number.
pub fn argument(gate: &str, name: &str) -> anyhow::Result<f64> {
    named(gate, "arguments", name)?["value"]
        .as_f64()
        .with_context(|| {
            format!("acceptance-gates.contract.json: {gate}.{name} has no numeric value")
        })
}

/// Whether the gate is an asset check of `table` (`implementation.tables`): a table a run judges
/// the gate on and reports it for (root ADR-0647, addendum 2026-12-09 on stage 5).
///
/// # Errors
/// Returns an error when the list does not declare `gate`.
pub fn judges(gate: &str, table: &str) -> anyhow::Result<bool> {
    Ok(entry(gate)?["implementation"]["tables"]
        .as_array()
        .is_some_and(|tables| tables.iter().any(|declared| *declared == table)))
}

/// Whether a failed check of the gate holds back what reads the table: an ODCS severity `error`
/// refuses, a `warning` only shows.
///
/// # Errors
/// Returns an error when the list does not declare `gate`.
pub fn refuses(gate: &str) -> anyhow::Result<bool> {
    Ok(entry(gate)?["severity"] == "error")
}

fn named(gate: &str, section: &str, name: &str) -> anyhow::Result<&'static Value> {
    let declared = &entry(gate)?["implementation"][section][name];
    if declared.is_null() {
        bail!(
            "acceptance-gates.contract.json: acceptance gate {gate} declares no {section} entry {name}"
        );
    }
    Ok(declared)
}

fn entry(gate: &str) -> anyhow::Result<&'static Value> {
    list()?["gates"]
        .as_array()
        .context("acceptance-gates.contract.json holds no gates")?
        .iter()
        .find(|declared| declared["id"] == gate)
        .with_context(|| {
            format!("acceptance-gates.contract.json declares no acceptance gate {gate}")
        })
}

/// The list, parsed once per process (it changes only with a release).
fn list() -> anyhow::Result<&'static Value> {
    static PARSED: OnceLock<Result<Value, String>> = OnceLock::new();
    PARSED
        .get_or_init(|| {
            let list: Value = serde_json::from_str(LIST).map_err(|error| error.to_string())?;
            if list["schema_version"] == SCHEMA_VERSION {
                Ok(list)
            } else {
                Err(format!("schema_version is not {SCHEMA_VERSION}"))
            }
        })
        .as_ref()
        .map_err(|error| anyhow!("acceptance-gates.contract.json: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_threshold_compares_by_its_declared_operator() -> anyhow::Result<()> {
        let bound = threshold("gold_versions_changed_key_share", "changed_key_share")?;
        assert_eq!(bound.operator, Operator::LessOrEqualTo);
        assert!(bound.admits(bound.value));
        assert!(!bound.admits(bound.value + 0.01));
        assert_eq!(bound.to_string(), format!("<= {}", bound.value));
        let strict = threshold("parcel_source_resolution", "resolved_share_drop")?;
        assert_eq!(strict.operator, Operator::LessThan);
        assert!(!strict.admits(strict.value));
        Ok(())
    }

    #[test]
    fn a_gate_names_the_tables_it_judges_and_whether_it_refuses() -> anyhow::Result<()> {
        assert!(judges(
            "real_transaction_unmasked_lot_link",
            "silver.real_transaction"
        )?);
        assert!(!judges(
            "real_transaction_unmasked_lot_link",
            "silver.legal_dong_code"
        )?);
        assert!(!judges("write_amplification", "gold.parcel_panel")?);
        assert!(refuses("real_transaction_unmasked_lot_link")?);
        assert!(!refuses("parcel_source_resolution")?);
        assert!(judges("no_such_gate", "silver.real_transaction").is_err());
        Ok(())
    }

    #[test]
    fn every_declared_number_reads() -> anyhow::Result<()> {
        let gates = list()?["gates"].as_array().context("no gates")?;
        assert!(!gates.is_empty());
        for entry in gates {
            let gate = entry["id"].as_str().context("a gate without an id")?;
            for name in entry["implementation"]["thresholds"]
                .as_object()
                .into_iter()
                .flat_map(serde_json::Map::keys)
            {
                threshold(gate, name)?;
            }
            for name in entry["implementation"]["arguments"]
                .as_object()
                .into_iter()
                .flat_map(serde_json::Map::keys)
            {
                argument(gate, name)?;
            }
        }
        Ok(())
    }

    #[test]
    fn a_gate_keyed_by_table_falls_back_to_its_default() -> anyhow::Result<()> {
        let default = entry("gold_row_loss")?["implementation"]["default"]
            .as_str()
            .context("gold_row_loss declares no default")?;
        assert_eq!(
            threshold_for("gold_row_loss", "gold.parcel_panel")?,
            threshold("gold_row_loss", "gold.parcel_panel")?
        );
        assert_eq!(
            threshold_for("gold_row_loss", "gold.no_such_kind")?,
            threshold("gold_row_loss", default)?
        );
        assert!(threshold_for("gold_unit_price_history_shrink", "gold.no_such_table").is_err());
        assert!(count("served_section_coverage", "min_region_pnus")? > 0);
        assert!(threshold_count("legal_dong_full_table_size", "rows")? > 0);
        assert!(threshold_count("legal_dong_full_table_size", "shrink_share").is_err());
        Ok(())
    }

    #[test]
    fn an_undeclared_gate_or_number_is_an_error_not_a_default() {
        assert!(threshold("no_such_gate", "no_such_bound").is_err());
        assert!(threshold("write_amplification", "no_such_bound").is_err());
        assert!(argument("write_amplification", "no_such_argument").is_err());
    }
}
