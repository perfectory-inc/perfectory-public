//! `run-lineage-review-queue`: the stewards' review queue as one AWS lane command.
//!
//! The queue lists what the lineage and the placing of the sources left open. It is a lane of its own
//! because its inputs come after the parcels: a source places its rows by the parcel edition the place
//! release chose, that release needs the edition registered, and the registration needs the lineage. A
//! queue built with the lineage makes the lineage wait for those sources, and so each edition for rows
//! that can only be placed once it is there.

use std::path::PathBuf;

use foundation_shared_kernel::settings::{self, names};

use crate::{gold_versions_lane, lineage_stewardship_lane::publisher};

const PREFIX: &str = "FOUNDATION_PLATFORM_LINEAGE_REVIEW_QUEUE";
const BUILD: &str = "build-lineage-review-queue-versions";
/// The queue's units, each loaded into the steward database from its own handoff.
const UNITS: [&str; 2] = ["parcel", "place_reference"];

/// One run: the queue's changed items, then, when the table took a commit, both units into the steward
/// database (it holds the list of every earlier commit).
///
/// # Errors
/// The build or a load fails.
pub(crate) fn run_lane() -> anyhow::Result<()> {
    let work = PathBuf::from(settings::required(&format!("{PREFIX}_OUTPUT_DIR"))?);
    let handoffs = work.join("queue");
    let handoff_dir = (names::LINEAGE_REVIEW_HANDOFF_DIR, handoffs.clone().into());
    let Some(summary) = gold_versions_lane::built(BUILD, &work, &[handoff_dir])? else {
        return Ok(());
    };
    if summary["outcome"] == "committed" {
        for unit in UNITS {
            publisher(
                "load-lineage-review-items",
                &[
                    (
                        names::LINEAGE_REVIEW_HANDOFF_INPUT,
                        handoffs.join(format!("{unit}.json")).into(),
                    ),
                    (names::LINEAGE_REVIEW_LOAD_CONFIRM, "true".into()),
                ],
            )?;
        }
    }
    gold_versions_lane::report(BUILD, summary)
}
