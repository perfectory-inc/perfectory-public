// Fixture for tools/semgrep/rules/parcel-boundary-final-name.yml (`opengrep scan --test`). Not compiled.

// ruleid: parcel-boundary-final-name
const SILVER_PARCEL_SOURCE: &str = "lakehouse:silver.parcel_boundaries";

// ruleid: parcel-boundary-final-name
pub const TABLE: &str = "silver.parcel_boundaries";

// ok: parcel-boundary-final-name
pub const FINAL: &str = "silver.parcel_boundary";

// ok: parcel-boundary-final-name
const BASIN_COMPARE: &str = "SELECT count(*) FROM r2.silver.parcel_boundaries";

// ok: parcel-boundary-final-name
const SERVED: &str = "gold.parcel_boundary_served";

// ruleid: parcel-boundary-final-name
const SPARK_READ: &str = "SELECT pnu FROM `lakehouse`.`silver`.`parcel_boundaries`";

// ok: parcel-boundary-final-name
const SPARK_FINAL: &str = "SELECT pnu FROM `lakehouse`.`silver`.`parcel_boundary`";
