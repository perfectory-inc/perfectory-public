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
/// The regions in force, by code: their names and their centres.
pub const REGION: &str = "region";
/// The codes no longer in force, each with the one it became, if it became one, and the last name of its own.
pub const REGION_MOVE: &str = "region-move";
/// The other codes the same 동 is under, by code.
pub const OTHER_CODE: &str = "other-code";
/// The edges of the industrial complexes' boundaries, by the complex's id.
pub const COMPLEX_EDGE: &str = "complex-edge";
/// The 법정동 whose deals are shown for each industrial complex, by its id.
pub const COMPLEX_REGION: &str = "complex-region";
/// The parcel of each building number of a road, by the number and then the road's name.
pub const ROAD_ADDRESS: &str = "road-address";
/// The 공항, 철도역, 도시철도역, 초중등학교 and 대학 of the country, by the place of their kind in an answer.
pub const FACILITY: &str = "facility";
/// The 고속도로 출입시설, by 시군구.
pub const HIGHWAY_ACCESS: &str = "highway-access";
/// How many stores (상가) stand at each point of the country, by bands of latitude and in each from west to east.
pub const STORE: &str = "store";
/// How many registered factories of each 법정동 report no known industry, and how many are not on the map, by code.
pub const FACTORY_REGION: &str = "factory-region";
/// Every standing deal of land, shops and offices, and factories, by 읍면동, a letter of its kind, 리 and day.
pub const DEAL: &str = "deal";
/// The deals on parcels inside each industrial complex or maybe there, by its id, a letter of their kind and the day.
pub const COMPLEX_DEAL: &str = "complex-deal";
/// What a map draws of the deals on the parcels of each of its squares at zoom 14, by five digits of the column and five
/// of the row.
pub const DEAL_CELL: &str = "deal-cell";
/// What the regions of the country sold for in the last year: a finished answer for each kind and level.
pub const DEAL_REGIONS: &str = "deal-regions";
/// Every registered factory as a point: one finished answer, under `all`.
pub const FACTORY_POINTS: &str = "factory-points";
