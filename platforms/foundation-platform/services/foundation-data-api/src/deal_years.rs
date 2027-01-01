//! The deals' files by year, and the routes answered from them beside an edition.

use std::{path::Path, sync::Arc};

use axum::{
    extract::{Request, State},
    middleware::{from_fn_with_state, Next},
    response::Response,
    routing::get,
    Router,
};
use foundation_outbox::object_storage::DEAL_YEARS;
use foundation_shared_kernel::panics::in_background;

use crate::{
    copy::{follow, Copy, Source, Store},
    deal_map::{deal_cell, deal_regions},
    deals::{deals, DealZones},
    serving::Reading,
    IndexContract,
};

/// What the deals are answered from.
#[derive(Clone)]
pub struct Deals {
    /// Their files by year; none until their lane's first run.
    pub years: Copy,
    source: Source,
    /// The table of the deals that may be inside a complex.
    pub placed: Arc<str>,
    /// The table of the deals on their parcels.
    pub mapped: Arc<str>,
    pub zones: Arc<DealZones>,
    release: Option<Arc<str>>,
}

/// Where the deals' files come from, and lie in `dir`.
pub fn source(contract: &IndexContract, dir: &Path) -> Source {
    Source {
        kind: DEAL_YEARS,
        first: dir.join(&contract.serving_files.deals_by_year),
        tables: contract.deals_by_year.kinds.keys().cloned().collect(),
    }
}

impl Deals {
    /// Those the init left in `dir`, if it did, answered by this `release`.
    ///
    /// # Errors
    /// The files do not open or lack a kind.
    pub fn open(
        contract: &IndexContract,
        dir: &Path,
        release: Option<&str>,
    ) -> anyhow::Result<Self> {
        let (years, source) = (Copy::open()?, source(contract, dir));
        if !years.serve_first(&source)? {
            tracing::warn!(path = %source.first.display(), "no deals yet: nothing is answered of them");
        }
        Ok(Self {
            years,
            source,
            placed: contract.deals_by_year.placed.table.as_str().into(),
            mapped: contract.deals_by_year.mapped.as_str().into(),
            zones: Arc::new(DealZones::open()?),
            release: release.map(Into::into),
        })
    }

    /// Takes the newer files their lane leaves in `store`, for as long as the service runs.
    pub fn follow(&self, store: Store) {
        in_background(follow(self.years.clone(), store, self.source.clone()));
    }

    /// The routes.
    pub fn routes(self) -> Router {
        Router::new()
            .route("/v1/deals", get(deals))
            .route("/v1/deals/regions", get(deal_regions))
            .route("/v1/deals/cells/14/{x}/{y}", get(deal_cell))
            .route_layer(from_fn_with_state(self.clone(), unless_changed))
            .with_state(self)
    }
}

/// Answers "unchanged" to who holds this release's answer from the same edition and deals, reading none of them.
async fn unless_changed(
    State(deals): State<Deals>,
    reading: Reading,
    request: Request,
    next: Next,
) -> Response {
    match deals.release.as_deref().zip(deals.years.edition()) {
        Some((release, years)) => {
            let edition = format!("{release} {} {years}", reading.state());
            foundation_http_validators::validate_edition(&edition, request, next).await
        }
        None => next.run(request).await,
    }
}
