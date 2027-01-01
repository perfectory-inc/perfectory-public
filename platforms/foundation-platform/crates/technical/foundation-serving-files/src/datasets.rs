//! What the datasets customers are answered from are called: a lane writes each under the name the service reads it by.
//!
//! One of plain rows has one section, of its own name.

/// Each parcel's document, by the 동 it was born in and its own id.
pub const PARCEL: &str = "parcel";
/// What the sources asked every day say of a parcel, by the same key.
pub const PARCEL_DAILY: &str = "parcel-daily";
/// The parcel each id names, the merged ones too.
pub const PARCEL_ID: &str = "parcel-id";
/// The parcel each number (PNU) names, today's and earlier ones.
pub const PARCEL_NUMBER: &str = "parcel-number";
/// The units of the buildings on each parcel, by the parcels' key.
pub const UNIT: &str = "unit";
/// The official prices of the units in each building on a parcel, by the parcel's key and then the building's number in
/// the register; under the parcel's key alone, of the units no building is known for.
pub const UNIT_PRICE: &str = "unit-price";
/// Each industrial complex, by its id: its line in the list, and the whole.
pub const COMPLEX: &str = "complex";
/// The names of the regions in force, by code.
pub const REGION: &str = "region";
/// The other codes the same 동 is under, by code.
pub const OTHER_CODE: &str = "other-code";
/// The edges of the industrial complexes' boundaries, by the complex's id.
pub const COMPLEX_EDGE: &str = "complex-edge";
