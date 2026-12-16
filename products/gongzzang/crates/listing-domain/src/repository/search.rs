use shared_kernel::id::{Id, UserMarker};
use shared_kernel::pnu::Pnu;

use crate::listing_filter::ListingFilter;

/// Card list search query.
#[derive(Debug, Clone)]
pub struct CardSearchQuery {
    /// Exact PNU filter.
    pub pnu: Option<Pnu>,
    /// The listing filter the map markers and their count also apply.
    pub filter: ListingFilter,
    /// Zero-based page number.
    pub page: u32,
    /// Page size.
    pub size: u32,
    /// Sort order.
    pub sort: CardSearchSort,
    /// Viewer id used for bookmark joins.
    pub viewer_user_id: Id<UserMarker>,
}

/// Card list sort order. The `snake_case` names are the `sort` query values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CardSearchSort {
    /// Newest listings first.
    #[default]
    CreatedAtDesc,
    /// Lowest price first.
    PriceAsc,
    /// Highest price first.
    PriceDesc,
    /// Smallest area first.
    AreaAsc,
    /// Largest area first.
    AreaDesc,
}

impl CardSearchSort {
    /// Every value, in declaration order.
    pub const ALL: [Self; 5] = [
        Self::CreatedAtDesc,
        Self::PriceAsc,
        Self::PriceDesc,
        Self::AreaAsc,
        Self::AreaDesc,
    ];

    /// The `sort` query value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CreatedAtDesc => "created_at_desc",
            Self::PriceAsc => "price_asc",
            Self::PriceDesc => "price_desc",
            Self::AreaAsc => "area_asc",
            Self::AreaDesc => "area_desc",
        }
    }
}
