//! `switch-serving-edition`: puts the edition the lanes built in service, as the Dagster lane `serving_edition_switch`.
//!
//! Lanes write what they make of a release of the registry beside the edition in service. Once all of it is there, its
//! files are of one set of parcels and the data API tells of it what the lanes gave, this moves the one pointer, and from
//! then on every answer is from it. Where nothing is built beside it, what customers are told of the one in service is
//! looked at again.
//!
//! A person's run (`REQUEST`) only looks, takes the pointer back, or lets go what was taken back and goes on. Going back
//! asks the work store alone: it works on a day the catalog and Dagster do not answer, from a task started with this
//! command.

use std::{collections::BTreeMap, future::Future};

use anyhow::{bail, Context as _};
use chrono::Utc;
use foundation_publisher_core::{
    lakehouse_catalog, pipes,
    serving_store::{edition_of, ServingStore},
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    input_source::{InputPins, Source},
    place_files_stage,
    place_id_join::PLACES_SOURCE,
};
use foundation_serving_files::{
    customer::Service,
    datasets::{
        COMPLEX, COMPLEX_DEAL, COMPLEX_EDGE, COMPLEX_REGION, DEAL, DEAL_CELL, DEAL_REGIONS,
        FACILITY, FACTORY_POINTS, FACTORY_REGION, HIGHWAY_ACCESS, OTHER_CODE, PARCEL, PARCEL_ID,
        PARCEL_NUMBER, REGION, REGION_MOVE, ROAD_ADDRESS, STORE,
    },
    read::Files,
    write::{Release, Store, Switched, Writer},
};
use foundation_shared_kernel::settings;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::serving_inputs::{self, NotYet};

mod data_api;

/// The lane's environment prefix (contract `collect.command_env_prefixes`).
const PREFIX: &str = "FOUNDATION_PLATFORM_SERVING_EDITION";

/// The datasets whose kept rows are held against what a customer is told of them.
const ASKED: [&str; 4] = [PARCEL, PARCEL_ID, PARCEL_NUMBER, COMPLEX];
/// Those no question asks for by itself yet: their rows are held against nothing. No edition is without one of either.
const UNASKED: [&str; 14] = [
    DEAL,
    DEAL_CELL,
    DEAL_REGIONS,
    REGION,
    REGION_MOVE,
    OTHER_CODE,
    COMPLEX_EDGE,
    COMPLEX_REGION,
    ROAD_ADDRESS,
    FACILITY,
    HIGHWAY_ACCESS,
    STORE,
    FACTORY_REGION,
    FACTORY_POINTS,
];

/// As [`UNASKED`], but the first editions are without it: it is told once the documents of every 시도 name their deals. From
/// then on the next edition has it too, for it goes on with those of the one in service and none may be of another release.
const LATER: &str = COMPLEX_DEAL;

/// A run's outcome and what it says of it.
type Ended = (&'static str, Value);

/// What a person asks for.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    /// To look at what is built of the next edition, which does not come into service.
    Rehearse,
    /// The edition that was in service before, by its name.
    BackToEdition(String),
    /// A list that a dataset had before in the same edition, by its name.
    BackToList { dataset: String, list: String },
    /// That runs move again what was taken back, this one first.
    LetGo,
}

/// One run of the lane.
///
/// # Errors
/// A setting is missing; the catalog, the work store or the data API fails; the edition is not of one set of parcels, or
/// customers are told of it otherwise than lanes gave it; or what a person asks for cannot be.
pub(crate) async fn run() -> anyhow::Result<()> {
    let request: Option<Request> = settings::one(&format!("{PREFIX}_REQUEST"))?
        .map(|text| serde_json::from_str(&text))
        .transpose()
        .context("a person asks by rehearse, back_to_edition, back_to_list or let_go")?;
    let rehearsal = request == Some(Request::Rehearse);
    let store = ServingStore::from_env().await?;
    let run = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let writer = Writer::new(store.clone(), run);
    let ended = match turned(&writer, request.as_ref()).await? {
        Some(turned) => Ok((if turned { "changed" } else { "unchanged" }, json!({}))),
        None => next(&writer, rehearsal).await?,
    };
    let (outcome, mut summary) = match ended {
        Ok(ended) => ended,
        // The person is told, and no tick starts it again for them.
        Err(why) if rehearsal => bail!("there is nothing to look at yet: {why:?}"),
        Err(why) => {
            why.say();
            return Ok(());
        }
    };
    let pointer = Files::new(store, &[], 0).pointer().await?;
    summary["pointer"] = serde_json::to_value(pointer)?;
    println!("serving-edition {summary}");
    pipes::outcome(outcome, Some(&summary));
    Ok(())
}

/// Does to the pointer what a person asks. Whether it went back, or was there already; none where the run goes on.
async fn turned<S: Store>(
    writer: &Writer<S>,
    request: Option<&Request>,
) -> anyhow::Result<Option<bool>> {
    let now = Utc::now();
    let turned = match request {
        None | Some(Request::Rehearse) => return Ok(None),
        Some(Request::LetGo) => {
            writer.turn(|pointer| Ok(pointer.let_go())).await?;
            return Ok(None);
        }
        Some(Request::BackToEdition(edition)) => {
            writer
                .turn(|pointer| pointer.back_to_edition(edition, now))
                .await?
        }
        Some(Request::BackToList { dataset, list }) => {
            let list = list.parse()?;
            writer
                .turn(|pointer| pointer.back_to_list(dataset, &list, now))
                .await?
        }
    };
    Ok(Some(turned))
}

/// [`switch`] by the registry as it is now.
async fn next(
    writer: &Writer<ServingStore>,
    rehearsal: bool,
) -> anyhow::Result<Result<Ended, NotYet>> {
    let catalog = lakehouse_catalog::catalog_from_env().await?;
    let registry = PLACES_SOURCE.as_str();
    let pins = match serving_inputs::pins(&catalog, &[registry]).await? {
        Ok(pins) => pins,
        Err(not_yet) => return Ok(Err(not_yet)),
    };
    let snapshot = pins.of(registry)?;
    let service = data_api::DataApi::from_env()?;
    let standing = async { tokio::task::spawn_blocking(move || standing(&pins)).await? };
    switch(writer, snapshot, rehearsal, standing, &service).await
}

/// How many lands stand in the registry, by the first two digits of their numbers.
fn standing(pins: &InputPins) -> anyhow::Result<BTreeMap<String, u64>> {
    let reads = LakehouseRead::from_env()?;
    let duck = DuckDbParquetStage::open_reading_lakehouse(&std::env::temp_dir(), &reads)?;
    let source = Source::Pinned {
        catalog: LAKEHOUSE_CATALOG,
        pins,
    };
    place_files_stage::standing(duck.connection(), &source)
}

/// Puts the edition of the registry's version `registry` in service, or in a rehearsal looks at what is there of it.
/// `standing` counts the lands that stand in the registry.
async fn switch<S: Store + Clone>(
    writer: &Writer<S>,
    registry: i64,
    rehearsal: bool,
    standing: impl Future<Output = anyhow::Result<BTreeMap<String, u64>>> + Send,
    service: &impl Service,
) -> anyhow::Result<Result<Ended, NotYet>> {
    let edition = edition_of(registry);
    let release = Release {
        edition: &edition,
        table: PLACES_SOURCE.as_str(),
        snapshot: registry,
        datasets: &[&ASKED[..], &UNASKED].concat(),
        unasked: &[&UNASKED[..], &[LATER]].concat(),
        rehearsal,
    };
    let (outcome, found, asked) = match writer.switch(&release, standing, service).await? {
        Switched::Now(found, asked) => ("changed", Some(found), asked),
        Switched::Rehearsed(found, asked) => ("unchanged", Some(found), asked),
        Switched::Already(asked) => ("unchanged", None, asked),
        Switched::Waits(why) => return Ok(Err(NotYet::Waits(why))),
    };
    let summary = json!({ "edition": edition, "found": found, "asked": asked });
    Ok(Ok((outcome, summary)))
}

#[cfg(test)]
mod tests;
