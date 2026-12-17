//! `ListingRepository` port and listing read contracts.
//!
//! The read models live in `read_models`.

#![allow(clippy::module_name_repetitions)]

use async_trait::async_trait;
use shared_kernel::id::{Id, ListingMarker as ListingIdMarker, UserMarker};
use shared_kernel::listing_status::ListingStatus;
use shared_kernel::mutation::MutationContext;
use thiserror::Error;

use crate::entity::Listing;

mod read_models;

pub use read_models::{ListingDetail, ListingParcelDenormalize, ListingPhotoSummary};

/// Listing persistence and read-model port.
#[async_trait]
pub trait ListingRepository: Send + Sync {
    /// Find a listing aggregate by id.
    ///
    /// # Errors
    ///
    /// Returns [`RepoError::Database`] when the backing repository fails.
    async fn find(&self, id: &Id<ListingIdMarker>) -> Result<Option<Listing>, RepoError>;

    /// Find listings owned by a user, optionally constrained by listing status.
    ///
    /// # Errors
    ///
    /// Returns [`RepoError::Database`] when the backing repository fails.
    async fn find_by_owner(
        &self,
        owner_id: &Id<UserMarker>,
        status: Option<ListingStatus>,
    ) -> Result<Vec<Listing>, RepoError>;

    /// Insert or update a listing aggregate.
    ///
    /// # Errors
    ///
    /// Returns [`RepoError::Conflict`] for optimistic-lock failures and [`RepoError::Database`] for
    /// backing repository failures.
    async fn save(&self, listing: &Listing, ctx: MutationContext) -> Result<(), RepoError>;

    /// Find listing detail data for a viewer.
    ///
    /// # Errors
    ///
    /// Returns [`RepoError::Database`] when the backing repository fails.
    async fn find_detail_by_id(
        &self,
        id: &Id<ListingIdMarker>,
        viewer_user_id: &Id<UserMarker>,
    ) -> Result<Option<ListingDetail>, RepoError>;

    /// Append one view event for the listing. Views are counted by readers, never stored on
    /// the aggregate, so recording one neither touches `version` nor `updated_at`.
    ///
    /// # Errors
    ///
    /// Returns [`RepoError::NotFound`] when the listing is absent and [`RepoError::Database`] when
    /// the backing repository fails.
    async fn record_view(&self, id: &Id<ListingIdMarker>) -> Result<(), RepoError>;

    /// Update PNU lookup denormalized fields on the listing row.
    ///
    /// # Errors
    ///
    /// Returns [`RepoError::NotFound`] when the listing is absent and [`RepoError::Database`] when
    /// the backing repository fails.
    async fn update_parcel_denormalize(
        &self,
        id: &Id<ListingIdMarker>,
        denormalize: &ListingParcelDenormalize,
    ) -> Result<(), RepoError>;
}

/// Repository error.
#[derive(Debug, Error)]
pub enum RepoError {
    /// Aggregate was not found.
    #[error("not found")]
    NotFound,
    /// Optimistic lock version mismatch.
    #[error("conflict (version mismatch)")]
    Conflict,
    /// Backing database or repository failure.
    #[error("database error: {0}")]
    Database(String),
}
