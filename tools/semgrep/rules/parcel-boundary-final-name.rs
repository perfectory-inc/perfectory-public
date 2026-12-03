// Fixture for tools/semgrep/rules/parcel-boundary-final-name.yml (`opengrep scan --test`). Not compiled.

// names-are-declared-once: the old name this rule refuses, planted.
// ruleid: parcel-boundary-final-name
const SILVER_PARCEL_SOURCE: &str = "lakehouse:silver.parcel_boundaries";

// names-are-declared-once: the old name this rule refuses, planted.
// ruleid: parcel-boundary-final-name
pub const TABLE: &str = "silver.parcel_boundaries";

// ok: parcel-boundary-final-name
pub const FINAL: &str = "silver.parcel_boundary";

// names-are-declared-once: Basin's own name, read through its catalog.
// ok: parcel-boundary-final-name
const BASIN_COMPARE: &str = "SELECT count(*) FROM r2.silver.parcel_boundaries";

// ok: parcel-boundary-final-name
const SERVED: &str = "gold.parcel_boundary_served";

// names-are-declared-once: the old name this rule refuses, planted.
// ruleid: parcel-boundary-final-name
const SPARK_READ: &str = "SELECT pnu FROM `lakehouse`.`silver`.`parcel_boundaries`";

// ok: parcel-boundary-final-name
const SPARK_FINAL: &str = "SELECT pnu FROM `lakehouse`.`silver`.`parcel_boundary`";
