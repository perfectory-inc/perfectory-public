//! What a run that puts files for the services reads, or why it reads nothing yet.

use foundation_publisher_core::pipes;
use foundation_publisher_silver::input_source::InputPins;
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::json;

use crate::{
    gold_versions_commit::{current_pins, input_pins, InputNotReady},
    gold_versions_support::{CURRENT_TABLE_UNBUILT, HELD},
};

/// Why a run reads nothing. It is started again when that changes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NotYet {
    /// Something it reads is not there, or is being rebuilt.
    Waits(String),
    /// An input's current table is not built ([`current_pins`]).
    Held(String),
}

impl NotYet {
    /// Ends the run by telling its lane.
    pub(crate) fn say(&self) {
        match self {
            Self::Waits(what) => {
                pipes::not_ready(what);
                pipes::outcome("waiting", None);
            }
            Self::Held(why) => pipes::outcome(HELD, Some(&json!({ CURRENT_TABLE_UNBUILT: why }))),
        }
    }
}

/// `inputs` at their heads, with their current tables beside them.
///
/// # Errors
/// The catalog does not answer, or an input lost what it held.
pub(crate) async fn pins(
    catalog: &IcebergRestCatalog,
    inputs: &[&str],
) -> anyhow::Result<Result<InputPins, NotYet>> {
    let mut pins = match input_pins(catalog, inputs).await {
        Ok(pins) => pins,
        // Any other failure is given on as it is.
        Err(error) => {
            let waits = error.downcast::<InputNotReady>()?;
            return Ok(Err(NotYet::Waits(waits.to_string())));
        }
    };
    Ok(match current_pins(catalog, &pins).await? {
        Ok(currents) => {
            pins.extend(currents);
            Ok(InputPins(pins))
        }
        Err(unbuilt) => Err(NotYet::Held(unbuilt)),
    })
}

#[cfg(test)]
mod tests;
