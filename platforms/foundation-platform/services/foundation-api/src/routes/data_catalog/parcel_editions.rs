//! Every cadastral edition's readiness and the promotions ledger (root ADR-0291 §2, ADR-0379), as
//! `scripts/ops/parcel-edition-readiness.sh` last wrote them on the host. Foundation only reads the
//! file, as it reads the service checks (root ADR-0209); a missing or unreadable one is said in
//! `error`, not a 500, so the console shows why the editions are not listed.

use std::path::Path;
use std::sync::Arc;

use axum::{extract::State, Json};
use foundation_contracts::data_catalog::ParcelEditions;

use crate::state::AppState;

pub(super) const PATH_ENV: &str = foundation_shared_kernel::settings::names::PARCEL_EDITIONS_PATH;

/// Every cadastral edition, whether it is all there, and who served which edition when.
#[utoipa::path(
    get,
    path = "/data-catalog/v1/parcel-editions",
    operation_id = "readParcelEditions",
    responses(
        (status = 200, body = ParcelEditions),
        (status = 401, description = "No staff identity"),
        (status = 403, description = "Principal may not read the data catalog"),
    )
)]
pub(super) async fn parcel_editions(State(_state): State<Arc<AppState>>) -> Json<ParcelEditions> {
    let Some(path) = crate::environment::lookup(PATH_ENV) else {
        return Json(unread(format!("{PATH_ENV} is not set on this host")));
    };
    Json(read(Path::new(&path)))
}

/// A few kilobytes, so it is read in place rather than on a blocking thread.
fn read(path: &Path) -> ParcelEditions {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            return unread(format!(
                "the edition readiness check has not written {} yet ({error})",
                path.display()
            ))
        }
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        unread(format!(
            "{} is not an edition readiness report ({error})",
            path.display()
        ))
    })
}

const fn unread(error: String) -> ParcelEditions {
    ParcelEditions {
        checked_at_utc: None,
        served_edition: None,
        editions: Vec::new(),
        promotions: Vec::new(),
        promotion_requests: Vec::new(),
        error: Some(error),
    }
}

#[cfg(test)]
mod tests;
