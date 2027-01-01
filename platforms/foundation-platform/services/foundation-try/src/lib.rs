//! The data API's new modules without its engine, for a quick look while they are written. This crate is not landed.

mod answers;
mod closed;
mod complexes;
mod edition;
mod factory_points;
mod industries;
mod limits;
pub mod lot;
mod nearby;
mod parcel;
mod refusal;
mod regions;
mod routes;
pub mod search;
mod serving;

pub use closed::object_key;
pub use routes::router;
pub use serving::{Bucket, Keeper, Serving};

/// The document of the new routes.
#[derive(utoipa::OpenApi)]
#[openapi(paths(
    parcel::route::parcel,
    parcel::route::units,
    parcel::route::unit_prices,
    nearby::nearby,
    parcel::by_place::place,
    parcel::by_place::lookup,
    parcel::by_place::place_nearby,
    complexes::route::complexes,
    complexes::route::complex,
    edition::edition,
    regions::regions,
    regions::region_lookup,
    industries::industries,
    industries::industry_regions,
    factory_points::factory_points,
    answers::answer,
    search::search
))]
pub struct Document;

#[cfg(test)]
mod tests {
    use utoipa::OpenApi as _;

    #[test]
    #[expect(clippy::print_stdout, reason = "the job's log hands the document over")]
    fn the_document_tells_every_type() -> anyhow::Result<()> {
        println!("OPENAPI {}", serde_json::to_string(&super::Document::openapi())?);
        Ok(())
    }
}
