//! The registered factories on the map. The lane that writes the answer and the service that gives it share its shape.

use serde::Serialize;
use utoipa::ToSchema;

/// An industry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Industry {
    /// Its code of 한국표준산업분류 11차.
    pub code: String,
    /// Its name.
    pub name: String,
}

/// The registered factories as points, column by column: the `n`th of every list from `lon` on is of one point, one of
/// the factories of one industry and size on one parcel.
///
/// The points stand in the order of `industry`, those of `-1` first, and `industries` in that of the codes: both orders
/// are kept, so the points of one industry lie together and those of a division too.
#[derive(Debug, Default, Serialize, ToSchema)]
pub struct FactoryPoints {
    /// The industries the points report, by code: five digits of 한국표준산업분류 11차 and its name.
    pub industries: Vec<Industry>,
    /// Longitude of the parcel's marker point.
    pub lon: Vec<f64>,
    /// Latitude of the same point.
    pub lat: Vec<f64>,
    /// The parcel.
    pub pnu: Vec<String>,
    /// The place in `industries` of the industry the factories report; `-1` when none is known. A factory that reports
    /// two is a point of each.
    pub industry: Vec<i32>,
    /// The workers of a factory: `0` not known, `1` under 10, `2` 10 to 49, `3` 50 to 299, `4` 300 and more.
    pub size: Vec<i8>,
    /// How many factories the point is.
    pub count: Vec<i32>,
    /// Whether the factory register names an industrial complex for them.
    pub in_complex: Vec<bool>,
}
