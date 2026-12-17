use shared_kernel::admin_division::EupmyeondongCode;
use shared_kernel::land_use_type::LandUseType;
use shared_kernel::zoning::Zoning;

use crate::entity::Listing;

/// PNU lookup denormalized fields accepted by `update_parcel_denormalize`.
///
/// The PNU itself remains listing identity. This struct only carries lookup facts that can be
/// refreshed from the parcel/PNU source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingParcelDenormalize {
    /// Eight-digit administrative division code.
    pub admin_code: EupmyeondongCode,
    /// Land use type.
    pub land_use_type: LandUseType,
    /// Zoning from the Foundation parcel document when available.
    pub zoning: Option<Zoning>,
    /// Foundation contract the values were read under (root ADR-0223).
    pub source_contract: String,
    /// Foundation Gold snapshot the values were baked from: their as-of (root ADR-0223).
    pub source_snapshot_id: String,
}

/// Listing detail page response projection.
#[derive(Debug, Clone, PartialEq)]
pub struct ListingDetail {
    /// Full listing aggregate.
    pub listing: Listing,
    /// Active photos ordered by display order.
    pub photos: Vec<ListingPhotoSummary>,
    /// View count from the `listing_view_event` log.
    pub view_count: i64,
    /// Bookmark count from the bookmark relation.
    pub bookmark_count: i64,
    /// Whether the viewer bookmarked this listing.
    pub is_bookmarked: bool,
}

/// Photo projection used by listing detail responses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingPhotoSummary {
    /// Photo id.
    pub photo_id: String,
    /// R2 object key.
    pub r2_key: String,
    /// sha256 of the stored bytes: the photo's content-addressed key and its display ladder
    /// (root ADR-0427). `None` for an id-key photo the backfill has not mapped yet.
    pub content_sha256: Option<String>,
    /// Optional caption.
    pub caption: Option<String>,
    /// Display order.
    pub display_order: i32,
    /// MIME content type.
    pub content_type: String,
}
