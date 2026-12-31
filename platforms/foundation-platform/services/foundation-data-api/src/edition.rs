//! `GET /v1/edition`: the edition in service, where each section of its answers comes from and of which day that is.
//!
//! It is told here once. An answer that told it too would change with every reading of a source, whether its own rows
//! did or not.

use std::collections::BTreeMap;

use axum::{
    extract::State,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use foundation_serving_files::shape::Fact;
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    refusal::Refusal,
    serving::{Serving, DATASETS},
};

/// The edition in service.
#[derive(Debug, Serialize, ToSchema)]
pub struct ServedEdition<'a> {
    /// Its name, which the header `Foundation-Parcel-Edition` of the answers read from it says too.
    edition: &'a str,
    /// Where each section of its answers comes from, by the section's name; `place` is what a parcel's answer says above
    /// its sections, its numbers and where it is.
    sections: BTreeMap<&'a str, SectionSources<'a>>,
}

/// Where a section comes from.
#[derive(Debug, Serialize, ToSchema)]
pub struct SectionSources<'a> {
    sources: Vec<OfficialSource<'a>>,
    /// What it is read from where those say nothing: the answer's `source` then says so.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    other_sources: Vec<OfficialSource<'a>>,
}

/// An official source.
#[derive(Debug, Serialize, ToSchema)]
pub struct OfficialSource<'a> {
    name: &'a str,
    /// The day or the month whose state it tells, by the 시도 a parcel was first registered in (its `as_of_region`); of
    /// what is no parcel's, under `00`. One it is not read for yet is not among them.
    as_of: BTreeMap<&'a str, &'a str>,
}

/// The sources `names` of a section, with their dates.
fn sources<'a>(names: &'a [String], fact: &'a Fact) -> Vec<OfficialSource<'a>> {
    let source = |name: &'a String| {
        let dates = fact.built.iter().filter_map(|(region, built)| {
            let date = built.as_of.get(name)?;
            Some((region.as_str(), date.as_str()))
        });
        OfficialSource {
            name,
            as_of: dates.collect(),
        }
    };
    names.iter().map(source).collect()
}

/// The edition in service: its name, and every section's sources with their dates.
///
/// # Errors
/// No edition was read yet (503).
#[utoipa::path(
    get,
    path = "/v1/edition",
    security(()),
    responses(
        (status = 200, description = "The edition in service and its sources", body = ServedEdition<'static>),
        (status = 503, description = "No edition was read yet")
    )
)]
pub async fn edition(State(serving): State<Serving>) -> Result<Response, Refusal> {
    let reading = serving.reading().ok_or_else(Refusal::opening)?;
    let facts = reading
        .facts(DATASETS)
        .map_err(|error| Refusal::unread(&error))?;
    let sections = facts.into_iter().map(|(name, fact)| {
        let sources = SectionSources {
            sources: sources(&fact.section.sources, fact),
            other_sources: sources(&fact.section.other_sources, fact),
        };
        (name, sources)
    });
    let edition = ServedEdition {
        edition: reading.edition(),
        sections: sections.collect(),
    };
    Ok((
        StatusCode::OK,
        [(header::CACHE_CONTROL, "private, max-age=60")],
        Json(edition),
    )
        .into_response())
}
