//! Columns of the complex Gold tables. Moved out of `lakehouse.rs` unchanged.

use super::LakehouseColumn;

pub(super) const GOLD_INDUSTRIAL_COMPLEX_PROFILE_COLUMNS: &[LakehouseColumn] = &[
    LakehouseColumn {
        name: "complex_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "official_complex_code",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "name",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "kind",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "status",
        logical_type: "string",
        required: true,
    },
    // One code per site-formation word the source states, named after it.
    // Optional because rows loaded before it existed carry none; every new load fills it.
    LakehouseColumn {
        name: "development_stage",
        logical_type: "string",
        required: false,
    },
    // The source's own words for the codes above, trimmed and otherwise verbatim. The codes are
    // for filtering; these are what a person is shown. Several words can share one code (`준비중`
    // and `보상중` are both `planned`), so the code alone cannot say which.
    LakehouseColumn {
        name: "kind_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "status_raw",
        logical_type: "string",
        required: false,
    },
    // The projection cannot require what the canonical table no longer carries for every
    // row.
    LakehouseColumn {
        name: "sido_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "sigungu_code",
        logical_type: "string",
        required: false,
    },
    // The current name of `sido_code` in the 법정동 code table.
    LakehouseColumn {
        name: "sido_name",
        logical_type: "string",
        required: false,
    },
    // The columns from here to `invited_industries_raw` describe the complex itself and reach Gold
    // unchanged from Silver. They are optional here for the same reason they are optional there:
    // the profile source leaves a cell blank rather than stating a value, and a projection may not
    // fill one in.
    //
    // `primary_bjdong_code` is deliberately not among them. Silver declares the column, but zero of
    // its 1,442 rows carry a value — the address resolution reaches sigungu granularity at best.
    // Projecting it would add a column no producer fills, which is a shape
    // to refuse. It reaches Gold when something fills it in Silver, not before.
    LakehouseColumn {
        name: "address_text",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "management_agency_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "developer_name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "designated_date",
        logical_type: "date",
        required: false,
    },
    LakehouseColumn {
        name: "construction_start_date",
        logical_type: "date",
        required: false,
    },
    LakehouseColumn {
        name: "completion_date",
        logical_type: "date",
        required: false,
    },
    LakehouseColumn {
        name: "official_area_sqm",
        logical_type: "decimal(18,2)",
        required: false,
    },
    // The remaining ten Silver columns the profile source fills, projected unchanged. Same rule as
    // the block above: the projection carries what Silver carries and fills nothing in.
    LakehouseColumn {
        name: "development_progress_percent",
        logical_type: "decimal(5,2)",
        required: false,
    },
    LakehouseColumn {
        name: "lot_sales_status",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "lot_sales_status_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "business_period_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "business_period_start_month",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "business_period_end_month",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "designation_basis_law_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "development_method_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "development_purpose_raw",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "invited_industries_raw",
        logical_type: "string",
        required: false,
    },
    // Silver's ILIS tree, unchanged: a list counts and sums the complexes of level 0 (or none) so a
    // complex and its parts are not counted twice (coordinator 2026-12-18).
    LakehouseColumn {
        name: "hierarchy_level",
        logical_type: "int",
        required: false,
    },
    LakehouseColumn {
        name: "parent_official_complex_code",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "parent_method",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "calculated_area_sqm",
        logical_type: "decimal(18,2)",
        required: false,
    },
    LakehouseColumn {
        name: "parcel_count",
        logical_type: "long",
        required: true,
    },
    LakehouseColumn {
        name: "boundary_object_key",
        logical_type: "string",
        required: false,
    },
    // The middle of the served boundary in EPSG:4326: where search and a map put the complex. Null for one
    // without a boundary.
    LakehouseColumn {
        name: "lon",
        logical_type: "double",
        required: false,
    },
    LakehouseColumn {
        name: "lat",
        logical_type: "double",
        required: false,
    },
    LakehouseColumn {
        name: "source_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "iceberg_snapshot_id",
        logical_type: "string",
        required: true,
    },
    LakehouseColumn {
        name: "published_at_utc",
        logical_type: "timestamp",
        required: true,
    },
];
