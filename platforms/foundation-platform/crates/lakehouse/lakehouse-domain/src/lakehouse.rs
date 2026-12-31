//! Lakehouse table contracts for Catalog-owned data products.
//!
//! These contracts intentionally do not depend on a concrete Iceberg SDK. They define the table
//! names, columns, partitioning, sorting, and quality gates that writer/query adapters must honor.

/// Medallion layer that owns a lakehouse table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LakehouseLayer {
    /// Cleaned, typed, source-aligned canonical table.
    Silver,
    /// Serving-oriented projection or artifact input table.
    Gold,
    /// Externally issued registry or crosswalk table that other layers join against.
    Reference,
}

/// Physical file format used by the lakehouse table.
///
/// This is the canonical Silver/Gold storage contract. App-layer JSONL handoff payloads are
/// transient writer/model inputs and must not be treated as lakehouse table storage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LakehousePhysicalFormat {
    /// Apache Parquet table without geometry metadata.
    Parquet,
    /// `GeoParquet` table with geometry metadata.
    GeoParquet,
}

/// Serving role of a lakehouse table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LakehouseServingRole {
    /// Canonical source table for the domain fact.
    Canonical,
    /// Consumer/API-oriented projection derived from canonical tables.
    Projection,
    /// Spatial pruning locator derived from canonical geometry.
    SpatialLocator,
}

/// The current row of a key in an append-only table: the newest by `newest_first`.
///
/// A tie on every `newest_first` column is ambiguous, and readers refuse it rather than pick,
/// unless `keep_ties` says a key's version is a set of rows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LakehouseCurrentRowLatest {
    /// Columns naming one logical row.
    pub key: &'static [&'static str],
    /// Columns ordering a key's versions, newest first, each compared descending.
    pub newest_first: &'static [&'static str],
    /// The column whose value `removed` marks the key as gone from its source: a key whose current
    /// row is such a marker has no current row. `None` when the table never removes.
    pub removal_column: Option<&'static str>,
    /// Columns of this table that say nothing of the row beside [`LOAD_STAMPS`] and [`BUILD_STAMPS`], such as which of an
    /// item's rounds a read asked through: a row that differs from its key's current one in these alone is no change. None
    /// is of the key.
    pub not_content: &'static [&'static str],
    /// Whether a key's newest version may be several rows: every row tying on `newest_first` is
    /// current, none is picked. For a source that repeats a key within one release.
    pub keep_ties: bool,
}

/// The value of a [`LakehouseCurrentRowLatest::removal_column`] that marks a key as gone; the
/// Rust twin of `platform_contracts.REMOVED`.
pub const REMOVED_MARKER: &str = "removed";

/// How a table's rows pile up, and so which rows a reader takes as current.
///
/// Required on every contract: a table that appends without saying how is what failed the complex
/// boundary release on 2026-10-16. Modelled on Delta Live Tables `KEYS / SEQUENCE BY / SCD TYPE`,
/// Hudi's record key and ordering field, and Kimball's transaction and periodic-snapshot facts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LakehouseRowVersions {
    /// One row per key; a load replaces the rows it covers (the whole table, or the partitions or
    /// keys its `overwritePartitions` or `MERGE` touches). SCD Type 1.
    Replaced {
        /// The key, or why the table has none.
        key: LakehouseRowKey,
    },
    /// Versions accumulate per key and the newest is current. SCD Type 2.
    LatestPerKey(LakehouseCurrentRowLatest),
    /// A load appends one complete edition; a reader reads one. Kimball periodic snapshot.
    Editions {
        /// The column naming a row's edition: it groups rows into editions.
        edition_column: &'static str,
        /// What orders the editions: each edition's maximum of these columns, compared in turn,
        /// then the load that appended it ([`LOAD_STAMP`], when the table has it: an edition
        /// appended again is read as its newest load). Not the edition id, which is not in time
        /// order (Hudi's ordering field, applied per edition).
        newest_first: &'static [&'static str],
        /// Columns whose values each hold their own editions (empty: the table is one group).
        per: &'static [&'static str],
        /// Which edition a reader takes by default.
        read: LakehouseEditionRead,
    },
    /// Every row is a fact and every row is current. Kimball transaction fact.
    Events {
        /// The domain fold every reader goes through, when the table's current state is one
        /// (`module.function` under the Spark jobs).
        canonical_reader: Option<&'static str>,
    },
}

/// The key of a [`LakehouseRowVersions::Replaced`] table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LakehouseRowKey {
    /// Columns naming one row.
    Columns(&'static [&'static str]),
    /// No key, and why: the source repeats keys and gives no row id. Such a table may not become an
    /// appending lane before a key is measured.
    Keyless {
        /// Why there is no key.
        reason: &'static str,
    },
}

/// Which edition of a [`LakehouseRowVersions::Editions`] table a reader takes by default.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LakehouseEditionRead {
    /// The newest edition (per group).
    Newest,
    /// The edition the caller names; there is no default.
    Pinned,
}

/// One column in a lakehouse table contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LakehouseColumn {
    /// Stable column name.
    pub name: &'static str,
    /// Iceberg-facing logical type name used by docs and adapters.
    pub logical_type: &'static str,
    /// Whether the column must be present and non-null for valid rows.
    pub required: bool,
}

/// Static contract for a Catalog-owned lakehouse table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LakehouseTableContract {
    /// Fully qualified logical table name, declared here once (`TableName`).
    pub table_name: crate::TableName,
    /// Medallion layer for this table.
    pub layer: LakehouseLayer,
    /// Physical file format.
    pub physical_format: LakehousePhysicalFormat,
    /// Serving role.
    pub serving_role: LakehouseServingRole,
    /// Machine-readable predicate selecting the current logical row, when the table is versioned.
    pub current_row_predicate: Option<&'static str>,
    /// How the rows pile up and which are current. Applied after `current_row_predicate`;
    /// readers take both through one helper, never by hand: this crate's `current_rows`
    /// and `current_rows_sql_template`.
    pub row_versions: LakehouseRowVersions,
    /// Stable column contract.
    pub columns: &'static [LakehouseColumn],
    /// Iceberg partition spec expressed as stable contract text.
    pub partition_spec: &'static [&'static str],
    /// Sort order expressed as stable contract text.
    pub sort_order: &'static [&'static str],
    /// How a write spreads the rows over data files.
    pub write_distribution: LakehouseWriteDistribution,
    /// Quality gates that must pass before publish/promote.
    pub quality_gates: &'static [&'static str],
    /// What one load of this table carries, and how the re-run guard reads it.
    pub load: LakehouseLoadUnit,
}

/// What a load writes on a row: the object it was read in, its part and line there, the load and its instant.
pub const LOAD_STAMPS: [&str; 6] = [
    "source_record_id",
    "bronze_object_key",
    "source_part_id",
    "source_line_number",
    "source_snapshot_id",
    LOAD_STAMP,
];

/// The day and the month the source writes on every row of a file alike: the file's, not the row's.
const FILE_STAMPS: [&str; 2] = ["data_reference_date", "base_year_month"];

/// What a build writes on a row: its instant, the release or the snapshots of what it read, the edits it had folded in and
/// the number of its commit.
const BUILD_STAMPS: [&str; 6] = [
    "published_at_utc",
    "release_id",
    "iceberg_snapshot_id",
    "silver_iceberg_snapshot_id",
    "edits_through_change_seq",
    crate::GOLD_VERSION_SEQ_COLUMN,
];

impl LakehouseTableContract {
    /// The columns that say what a row is. Two rows of a key are the same when these are: every compare of a new row with
    /// the one held reads these, and no digest of them is kept.
    ///
    /// Every column but the row's key (an edition's group), what names and orders its versions, what a load, the file or a
    /// build writes on it, the mark of a key that left, and those the contract names itself (`not_content`): a column added
    /// to the table is content until one of these says otherwise.
    #[must_use]
    pub fn content_columns(&self) -> Vec<&'static str> {
        let own: Vec<&str> = match self.row_versions {
            LakehouseRowVersions::LatestPerKey(latest) => latest
                .key
                .iter()
                .chain(latest.newest_first)
                .chain(latest.not_content)
                .chain(&latest.removal_column)
                .copied()
                .collect(),
            LakehouseRowVersions::Editions {
                edition_column,
                newest_first,
                per,
                ..
            } => [&[edition_column], newest_first, per].concat(),
            LakehouseRowVersions::Replaced {
                key: LakehouseRowKey::Columns(key),
            } => key.to_vec(),
            LakehouseRowVersions::Replaced { .. } | LakehouseRowVersions::Events { .. } => vec![],
        };
        self.columns
            .iter()
            .map(|column| column.name)
            .filter(|name| {
                !own.contains(name)
                    && !LOAD_STAMPS.contains(name)
                    && !BUILD_STAMPS.contains(name)
                    && !FILE_STAMPS.contains(name)
            })
            .collect()
    }

    /// The newest-per-key rule of a [`LakehouseRowVersions::LatestPerKey`] table.
    #[must_use]
    pub const fn current_row_latest(&self) -> Option<LakehouseCurrentRowLatest> {
        match self.row_versions {
            LakehouseRowVersions::LatestPerKey(latest) => Some(latest),
            _ => None,
        }
    }

    /// The rows of the newest edition of an [`LakehouseRowVersions::Editions`] table, per `per`
    /// group: the edition whose maxima of `newest_first`, compared in turn, are the greatest: a
    /// tie is refused, and the order is never the edition id. Readers that pick an edition by
    /// their own rule read a second copy of the contract's meaning (the `max(snapshot_date)` of
    /// 2026-11-04).
    ///
    /// # Errors
    ///
    /// The table does not append editions, or two editions of one group tie on every column.
    pub fn newest_edition_rows<'a>(
        &self,
        rows: &'a [serde_json::Map<String, serde_json::Value>],
    ) -> Result<Vec<&'a serde_json::Map<String, serde_json::Value>>, NewestEditionError> {
        let LakehouseRowVersions::Editions {
            edition_column,
            newest_first,
            per,
            ..
        } = self.row_versions
        else {
            return Err(NewestEditionError::NotEditions(self.table_name.as_str()));
        };
        let text = |row: &serde_json::Map<String, serde_json::Value>, column: &str| -> String {
            match row.get(column) {
                None | Some(serde_json::Value::Null) => String::new(),
                Some(serde_json::Value::String(value)) => value.clone(),
                Some(other) => other.to_string(),
            }
        };
        let group_of = |row| {
            per.iter()
                .map(|column| text(row, column))
                .collect::<Vec<_>>()
        };
        // A load is the unit, as in [`Self::newest_edition_sql`]: the edition and its load stamp.
        let load = self.load_stamp();
        let unit_of = |row| {
            let mut unit = text(row, edition_column);
            if let Some(stamp) = load {
                unit.push('\u{1f}');
                unit.push_str(&text(row, stamp));
            }
            unit
        };
        // Each edition's maxima, per group. Text order: the columns are ISO dates, `YYYYMMDD` and
        // instants, whose text order is their time order.
        let mut maxima: std::collections::BTreeMap<(Vec<String>, String), Vec<String>> =
            std::collections::BTreeMap::new();
        for row in rows {
            let order: Vec<String> = newest_first
                .iter()
                .chain(&load)
                .map(|column| text(row, column))
                .collect();
            let entry = maxima
                .entry((group_of(row), unit_of(row)))
                .or_insert_with(|| order.clone());
            for (held, value) in entry.iter_mut().zip(order) {
                if value > *held {
                    *held = value;
                }
            }
        }
        let mut newest: std::collections::BTreeMap<Vec<String>, (Vec<String>, Vec<String>)> =
            std::collections::BTreeMap::new();
        for ((group, edition), order) in maxima {
            match newest.entry(group) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert((order, vec![edition]));
                }
                std::collections::btree_map::Entry::Occupied(mut slot) => {
                    let (held, editions) = slot.get_mut();
                    match order.cmp(held) {
                        std::cmp::Ordering::Greater => *slot.get_mut() = (order, vec![edition]),
                        std::cmp::Ordering::Equal => editions.push(edition),
                        std::cmp::Ordering::Less => {}
                    }
                }
            }
        }
        if let Some((_, editions)) = newest.values().find(|(_, editions)| editions.len() > 1) {
            return Err(NewestEditionError::Tied {
                table: self.table_name.as_str(),
                editions: editions.clone(),
            });
        }
        Ok(rows
            .iter()
            .filter(|row| {
                newest
                    .get(&group_of(row))
                    .is_some_and(|(_, editions)| editions[0] == unit_of(row))
            })
            .collect())
    }

    /// What a commit stamps on every row it appends ([`LOAD_STAMP`]), when the table has it: the
    /// newest-edition reads tell two loads of one edition apart by it.
    fn load_stamp(&self) -> Option<&'static str> {
        self.columns
            .iter()
            .any(|column| column.name == LOAD_STAMP)
            .then_some(LOAD_STAMP)
    }
}

/// The column a commit stamps on every row it appends, one instant per load.
pub const LOAD_STAMP: &str = "ingested_at_utc";

/// Why [`LakehouseTableContract::newest_edition_rows`] names no newest edition.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum NewestEditionError {
    /// The table's rows do not pile up as editions.
    #[error("{0} does not append editions")]
    NotEditions(&'static str),
    /// Two editions of one group tie on every `newest_first` column.
    #[error(
        "{table} holds editions tied on its edition order, so none is the newest: {editions:?}"
    )]
    Tied {
        /// The table.
        table: &'static str,
        /// The tied editions.
        editions: Vec<String>,
    },
}

/// What one load of a table carries.
///
/// The re-run guard compares the identities a batch carries against the ones the table records.
/// It assumed every table identified its loads the same way, and on 2026-09-01 the six live
/// tables between them used three kinds: an object key, a collection run, and — for a derived
/// table — nothing at all. Read as one kind, five of the six recorded no identity the guard could
/// use and would have been appended a second time.
///
/// Declared rather than inferred from the values. A table loaded once looks like every kind at
/// once, so inference would answer from whatever happens to be in the table today.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LakehouseLoadUnit {
    /// One collected object per identity.
    Object {
        /// Column holding the identity.
        column: &'static str,
        /// Text before the object key, when the value wraps it. `silver.industrial_complex`
        /// writes `foundation-platform:bronze:{key}#{code}`, so reading the value whole would
        /// report 1,442 objects for one archive.
        object_prefix: Option<&'static str>,
        /// Separator after the object key, when the value carries more than the key.
        object_suffix_separator: Option<&'static str>,
    },
    /// One collection execution per identity — coarser than an object, and still an identity.
    Run {
        /// Column holding the run identity.
        column: &'static str,
    },
    /// Derived from other tables, with no collected source. The producer replaces rather than
    /// appends, so there is nothing for the guard to compare and its absence is not a gap.
    Derived,
}

impl LakehouseLoadUnit {
    /// The column the guard reads, or `None` for a derived table.
    #[must_use]
    pub const fn column(&self) -> Option<&'static str> {
        match self {
            Self::Object { column, .. } | Self::Run { column } => Some(column),
            Self::Derived => None,
        }
    }

    /// The name this unit is written as in the contract artifact.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Object { .. } => "object",
            Self::Run { .. } => "run",
            Self::Derived => "derived",
        }
    }
}

/// How a write spreads a table's rows over its data files.
///
/// A reader can skip a data file only when the file's column bounds exclude what it looks for. Rows
/// spread by hash land in files whose bounds each span nearly the whole key range, so nothing can
/// be skipped: on 2026-10-08 every one of 126 by-PNU bake shards read all 33 data files of the
/// parcels' Gold to keep one PNU prefix of them, and the bake took about seven hours. Range
/// distribution gives each file one contiguous slice of the sort order instead.
///
/// Declared rather than implied by `sort_order`: most tables list a sort order their loads apply
/// within a task, and turning every one of them into a table-wide range sort would change loads
/// nobody measured.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LakehouseWriteDistribution {
    /// Rows are clustered by partition (Iceberg `write.distribution-mode=hash`). Files of one
    /// partition overlap in every other column.
    Hash,
    /// The table's Iceberg sort order is the contract's `sort_order` and rows are range-partitioned
    /// by it (`ALTER TABLE ... WRITE ORDERED BY`, which sets `write.distribution-mode=range`). Each
    /// data file then holds one contiguous slice of the sort order, so the bounds Iceberg records
    /// for the leading sort column tell a reader which files can hold a key.
    Range,
}

impl LakehouseWriteDistribution {
    /// The Iceberg `write.distribution-mode` value, which is also how the contract artifact
    /// writes it.
    #[must_use]
    pub const fn mode(&self) -> &'static str {
        match self {
            Self::Hash => "hash",
            Self::Range => "range",
        }
    }
}

mod building_and_gold_columns;
mod core_contracts;
mod core_silver_columns;
mod current_rows;
mod current_table;
mod legal_dong_and_place_id;
mod map_edit_and_boundaries;

pub use core_contracts::*;
pub use core_silver_columns::*;
pub use current_rows::{
    CurrentRowsError, CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE,
};
pub use current_table::{
    current_tables, ComputedCurrentTable, COMPUTED_CURRENT_TABLES, COMPUTED_DAY_CRON,
    COMPUTED_DAY_TIMEZONE, CURRENT_OF_PROPERTY, CURRENT_SNAPSHOT_PROPERTY, CURRENT_TABLE_SUFFIX,
    PAST_EDITION_PROPERTY,
};
pub use legal_dong_and_place_id::*;
pub use map_edit_and_boundaries::*;

const INDUSTRIAL_COMPLEX_LAKEHOUSE_CONTRACTS: &[LakehouseTableContract] = &[
    crate::SILVER_BUILDING_REGISTER_APARTMENT_PRICE,
    crate::SILVER_BUILDING_PERMIT_BASIS_OUTLINE,
    crate::SILVER_HOUSING_PERMIT_BASIS_OUTLINE,
    crate::SILVER_BUILDING_REGISTER_RECAP_TITLE,
    crate::SILVER_BUILDING_ENERGY_MONTHLY_ELECTRICITY,
    crate::SILVER_BUILDING_ENERGY_MONTHLY_GAS,
    crate::SILVER_BUILDING_PERMIT_DEMOLITION_LOSS,
    crate::SILVER_BUILDING_REGISTER_SUB_PARCEL,
    crate::SILVER_BUILDING_PERMIT_PARKING,
    crate::SILVER_BUILDING_PERMIT_ANNEX_PARKING,
    crate::SILVER_BUILDING_PERMIT_BUILDING_OUTLINE,
    crate::SILVER_BUILDING_PERMIT_MAJOR_REPAIR,
    crate::SILVER_BUILDING_PERMIT_STRUCTURE_REGISTER,
    crate::SILVER_BUILDING_PERMIT_FLOOR_OVERVIEW,
    crate::SILVER_BUILDING_PERMIT_TEMPORARY_BUILDING,
    crate::SILVER_BUILDING_PERMIT_SITE_LOCATION,
    crate::SILVER_BUILDING_REGULAR_INSPECTION,
    crate::SILVER_HIGHWAY_ACCESS_POINT,
    crate::SILVER_HOUSEHOLD_COUNT,
    crate::SILVER_DONG_POPULATION,
    crate::SILVER_RAILWAY_STATION,
    crate::SILVER_PORT,
    crate::SILVER_AIRPORT,
    crate::SILVER_COMMERCIAL_DISTRICT,
    crate::SILVER_ADM_DONG_CODE_LINKAGE,
    crate::SILVER_SCHOOL_LOCATION,
    crate::SILVER_UNIVERSITY,
    crate::SILVER_SUBWAY_STATION,
    crate::SILVER_STANDARD_LAND_PRICE,
    crate::SILVER_ELEVATOR_INSTALLATION,
    crate::SILVER_KNOWLEDGE_INDUSTRY_CENTER,
    SILVER_INDUSTRIAL_COMPLEXES,
    SILVER_INDUSTRIAL_COMPLEX_BOUNDARIES,
    SILVER_ADMINISTRATIVE_BOUNDARIES,
    SILVER_PARCEL_BOUNDARIES,
    SILVER_LAND_USE_PLAN,
    SILVER_LAND_USE_ZONE_CODES,
    SILVER_REGULATION_ZONE,
    SILVER_LAND_INDIVIDUAL_PRICE,
    SILVER_LAND_CHARACTERISTIC,
    SILVER_LAND_FOREST_REGISTER,
    SILVER_LAND_TRANSFER,
    SILVER_LAND_TRANSFER_RELATION,
    SILVER_LAND_RIGHT_REGISTRATION,
    SILVER_LAND_OWNERSHIP,
    crate::SILVER_REAL_ESTATE_BROKER_OFFICE,
    crate::SILVER_REAL_ESTATE_BROKER_MEMBER,
    crate::SILVER_JUSO_ROAD_ADDRESS,
    crate::SILVER_JUSO_RELATED_LOT,
    SILVER_BUILDING_REGISTER_FLOORS,
    SILVER_BUILDING_REGISTER_TITLES,
    SILVER_BUILDING_REGISTER_UNITS,
    SILVER_BUILDING_REGISTER_UNIT_AREAS,
    SILVER_MAP_EDIT_LEDGER,
    GOLD_STALE_MAP_EDIT,
    REFERENCE_LEGAL_DONG_CODE_SNAPSHOT,
    REFERENCE_LEGAL_DONG_CODE_CHANGE,
    SILVER_SIGUNGU_CROSSWALK,
    SILVER_LEGAL_DONG_CODE_CURRENT,
    SILVER_PARCEL_NUMBER_CHANGE_HISTORY,
    SILVER_ONBID_REAL_ESTATE_ITEM,
    SILVER_ONBID_ITEM_BID_RESULT,
    SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO,
    SILVER_ONBID_ANNOUNCEMENT,
    SILVER_ONBID_ANNOUNCEMENT_BID_RESULT,
    SILVER_ONBID_ANNOUNCEMENT_DETAIL,
    SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL,
    SILVER_ONBID_ITEM_BID_INFO,
    SILVER_REGISTERED_FACTORY,
    SILVER_EMPLOYMENT_INSURANCE_WORKPLACE,
    SILVER_REAL_TRANSACTION,
    SILVER_REAL_TRANSACTION_REJECTED,
    SILVER_COURT_AUCTION_ITEM,
    SILVER_COURT_AUCTION_SALE_RESULT,
    SILVER_COURT_AUCTION_ITEM_PHOTO,
    SILVER_COURT_AUCTION_CASE,
    SILVER_COURT_AUCTION_ITEM_SPEC,
    SILVER_COURT_AUCTION_ITEM_SCHEDULE,
    SILVER_COURT_AUCTION_ITEM_OBJECT,
    SILVER_COURT_AUCTION_ITEM_ANNEX,
    SILVER_COURT_AUCTION_APPRAISAL_POINT,
    SILVER_COURT_AUCTION_CODE,
    SILVER_COURT_AUCTION_CASE_RELATED,
    SILVER_COURT_AUCTION_CASE_OBJECT,
    SILVER_COURT_AUCTION_CASE_SCHEDULE,
    SILVER_COURT_AUCTION_CASE_PARTY,
    SILVER_COURT_AUCTION_CASE_FILING,
    SILVER_COURT_AUCTION_CASE_DELIVERY,
    SILVER_COURT_AUCTION_SURVEY_TENANT,
    SILVER_COURT_AUCTION_SALE_NOTICE,
    SILVER_COURT_AUCTION_SALE_NOTICE_ITEM,
    SILVER_COURT_AUCTION_DIVIDEND_NOTICE,
    SILVER_COURT_AUCTION_SURVEY,
    SILVER_COURT_AUCTION_SURVEY_OBJECT,
    SILVER_COURT_AUCTION_APPRAISAL,
    SILVER_COURT_AUCTION_APPRAISAL_REPORT,
    SILVER_INDUSTRIAL_COMPLEX_NOTICE_DETAIL,
    SILVER_INDUSTRIAL_COMPLEX_NOTICE_ATTACHMENT,
    SILVER_INDUSTRIAL_LAND_SALE_NOTICE_FETCH_ATTEMPT,
    SILVER_INDUSTRIAL_LAND_SALE_NOTICE_ATTACHMENT,
    SILVER_PARCEL_LINEAGE,
    SILVER_PARCEL_LINEAGE_RUN,
    SILVER_PARCEL_REGISTRY,
    crate::GOLD_COMPLEX_DOCUMENT_FACTS,
    crate::SILVER_MEDIA_PAPER_CHECK,
    crate::SILVER_PUBLIC_CLOSING,
];

/// Returns every lakehouse table contract.
///
/// Those written whole above, then the Silver table of every HUB
/// family lane, and the Golds of appended row versions, each made from its shape.
#[must_use]
pub fn industrial_complex_lakehouse_contracts() -> &'static [LakehouseTableContract] {
    static ALL: std::sync::OnceLock<Vec<LakehouseTableContract>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        [
            INDUSTRIAL_COMPLEX_LAKEHOUSE_CONTRACTS,
            &crate::hub_lane_family::hub_family_tables(),
            crate::gold_versions_table::gold_versions_tables(),
        ]
        .concat()
    })
}

/// Finds an industrial complex lakehouse contract by fully qualified table name.
#[must_use]
pub fn industrial_complex_lakehouse_contract_by_table_name(
    table_name: &str,
) -> Option<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .chain(current_tables())
        .find(|contract| contract.table_name == table_name)
}
