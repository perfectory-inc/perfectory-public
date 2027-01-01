//! The keys of the objects in Bronze.

use std::fmt::Write as _;

use foundation_shared_kernel::{ObjectKey, ObjectKeyError};
use thiserror::Error;

/// Inputs required to build a canonical Bronze object key.
///
/// The key is a readable physical location label and is request/file-deterministic: it
/// carries no `run_id` (the run lives only in the record that the object came), no
/// `partition=` wrapper, and no unique-id-as-directory. Partitions are clean Hive `key=value`
/// segments and the provider file/page identity is the leaf filename, not a directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BronzeObjectKeyParts<'a> {
    /// Stable canonical source slug, for example `datagokr__building_register_main`.
    pub source_slug: &'a str,
    /// Meaningful low-cardinality Hive partition path, for example
    /// `period=2026-05` or `sigungu=11680/bjdong=10300`. Each `/`-separated segment must be a
    /// `key=value` pair. May be empty when the dataset has no meaningful partition.
    pub partition_path: &'a str,
    /// Deterministic leaf filename stem, without extension: the provider file id for bulk lanes
    /// (`OPN209912310000000008`) or a sequence/page id for API-page lanes (`page-000001`). This is
    /// a filename, never a directory.
    pub leaf_name: &'a str,
    /// File extension without a leading dot.
    pub extension: &'a str,
}

/// Error returned while building a canonical Bronze object key.
#[derive(Debug, Error)]
pub enum BronzeObjectKeyError {
    /// A caller supplied an invalid key part.
    #[error("invalid Bronze object key {field}: {reason}")]
    InvalidPart {
        /// Field that failed validation.
        field: &'static str,
        /// Human-readable validation failure.
        reason: String,
    },
    /// The composed key failed provider-neutral object-key validation.
    #[error("invalid generated Bronze object key: {0}")]
    ObjectKey(#[from] ObjectKeyError),
}

/// Builds the canonical R2 object key for an immutable Bronze payload.
///
/// The key is a readable physical location label and is request/file-deterministic: the
/// same provider file or same page request resolves to the same key, with no `run_id` segment and no
/// `partition=` wrapper. The provider file/page identity is the leaf filename; content identity,
/// the day it is of and the run it came in live in the record that it came.
///
/// # Errors
///
/// Returns `BronzeObjectKeyError` when any key part is empty, path-like, the partition path is not
/// a sequence of Hive `key=value` segments, or the result is outside the canonical Bronze object
/// layout.
pub fn build_bronze_object_key(
    parts: BronzeObjectKeyParts<'_>,
) -> Result<ObjectKey, BronzeObjectKeyError> {
    validate_source_slug(parts.source_slug)?;
    validate_partition_path("partition_path", parts.partition_path)?;
    validate_operation_partition(parts.source_slug, parts.partition_path)?;
    validate_leaf_name(parts.leaf_name)?;
    validate_extension(parts.extension)?;

    let mut key = format!("bronze/source={}", parts.source_slug);
    if !parts.partition_path.is_empty() {
        key.push('/');
        key.push_str(parts.partition_path);
    }
    let _ = write!(&mut key, "/{}.{}", parts.leaf_name, parts.extension);

    Ok(ObjectKey::parse(&key)?)
}

/// Builds the key of a file a provider gave: `bronze/source=<source>/<file_id>[--sha256-<sha256>].<extension>`.
///
/// `operation` is a directory of its own unless the source is called after it. The SHA-256 is given when the provider may
/// give other bytes under the same id.
///
/// # Errors
/// As [`build_bronze_object_key`].
pub fn build_bronze_file_key(
    source_slug: &str,
    operation: &str,
    file_id: &str,
    extension: &str,
    sha256: Option<&str>,
) -> Result<ObjectKey, BronzeObjectKeyError> {
    let of_the_source =
        crate::operation_dataset_slug::operation_collapses_into_slug(operation, source_slug);
    let partition_path = if of_the_source {
        String::new()
    } else {
        format!("operation={operation}")
    };
    let key = build_bronze_object_key(BronzeObjectKeyParts {
        source_slug,
        partition_path: &partition_path,
        leaf_name: file_id,
        extension,
    })?;
    match sha256 {
        Some(sha256) => build_bronze_content_object_key(&key, sha256),
        None => Ok(key),
    }
}

/// Validates an existing key with the same canonical contract used by Bronze writers.
///
/// # Errors
///
/// Returns [`BronzeObjectKeyError`] when the key is outside the canonical Bronze layout.
pub fn validate_bronze_object_key_contract(key: &str) -> Result<(), BronzeObjectKeyError> {
    let Some(rest) = key.strip_prefix("bronze/source=") else {
        return Err(invalid_bronze_key_part(
            "object_key",
            "must start with 'bronze/source='",
        ));
    };
    let Some((source_slug, tail)) = rest.split_once('/') else {
        return Err(invalid_bronze_key_part(
            "object_key",
            "must include a source slug and filename",
        ));
    };
    let (partition_path, filename) = tail.rsplit_once('/').unwrap_or(("", tail));
    let Some((leaf_name, extension)) = filename.rsplit_once('.') else {
        return Err(invalid_bronze_key_part(
            "object_key",
            "filename must include an extension",
        ));
    };

    let rebuilt = build_bronze_object_key(BronzeObjectKeyParts {
        source_slug,
        partition_path,
        leaf_name,
        extension,
    })?;
    if rebuilt.as_str() != key {
        return Err(invalid_bronze_key_part(
            "object_key",
            "must equal the canonical key produced from its parts",
        ));
    }
    Ok(())
}

/// Separator between a Bronze key's provider file identity and the payload's SHA-256.
pub const BRONZE_CONTENT_KEY_SEPARATOR: &str = "--sha256-";

/// Qualifies a canonical Bronze key with its payload's SHA-256: `<stem>--sha256-<hex>.<ext>`.
///
/// For providers that reuse a file number for new bytes (`VWorld` publishes every upload of a file
/// under the same number), the provider identity alone names more than one payload, and a bucket
/// that refuses to overwrite a key turns the second upload into a failure. The checksum makes the
/// key name exactly one payload: a new upload gets a new key, and the same bytes again get the same
/// key, so a rerun finds its own object. This is the key shape the `연속지적도`
/// objects of 2026-09 already carry (`30563-<n>--sha256-<hex>.zip`).
///
/// # Errors
///
/// Returns [`BronzeObjectKeyError`] when `base_key` is not canonical, already carries a checksum,
/// or `checksum_sha256` is not 64 lowercase hex characters.
pub fn build_bronze_content_object_key(
    base_key: &ObjectKey,
    checksum_sha256: &str,
) -> Result<ObjectKey, BronzeObjectKeyError> {
    validate_bronze_object_key_contract(base_key.as_str())?;
    if !(checksum_sha256.len() == 64 && is_lowercase_hex_run(checksum_sha256, 64)) {
        return Err(invalid_bronze_key_part(
            "checksum_sha256",
            "must be 64 lowercase hex characters",
        ));
    }
    let (stem, extension) = base_key
        .as_str()
        .rsplit_once('.')
        .ok_or_else(|| invalid_bronze_key_part("object_key", "requires a file extension"))?;
    if stem.contains(BRONZE_CONTENT_KEY_SEPARATOR) {
        return Err(invalid_bronze_key_part(
            "object_key",
            "already carries a content checksum",
        ));
    }
    let key = format!("{stem}{BRONZE_CONTENT_KEY_SEPARATOR}{checksum_sha256}.{extension}");
    validate_bronze_object_key_contract(&key)?;
    Ok(ObjectKey::parse(&key)?)
}

/// The SHA-256 a content-qualified Bronze key names, or `None` for a key without one.
#[must_use]
pub fn bronze_content_object_key_checksum(key: &str) -> Option<&str> {
    let (stem, _extension) = key.rsplit_once('.')?;
    let (_, checksum) = stem.rsplit_once(BRONZE_CONTENT_KEY_SEPARATOR)?;
    (checksum.len() == 64 && is_lowercase_hex_run(checksum, 64)).then_some(checksum)
}

fn validate_source_slug(source_slug: &str) -> Result<(), BronzeObjectKeyError> {
    if source_slug.is_empty() {
        return Err(invalid_bronze_key_part("source_slug", "must not be empty"));
    }
    // The source slug must be the canonical `{providerid}__{dataset_slug}` shape. This
    // is the single Bronze write-boundary backstop: it makes a non-canonical slug (old hyphenated
    // names, single-underscore variants, unknown providers, uppercase) impossible to write, no
    // matter which producer assembled it. A permissive charset check is intentionally NOT enough.
    //
    // SCOPE: this boundary checks the slug SHAPE only — it does NOT verify that the
    // dataset_slug is actually REGISTERED in the catalog (e.g. `datagokr__foo` passes the shape).
    // This Collection domain package is a pure low-level crate with no registry I/O, so membership
    // cannot be checked here without embedding a generated table or file I/O (meta-machine/ceremony,
    // against the product-first rule). Source membership is enforced upstream, closer to where the
    // slug is born: (1) the catalog parity test (source_slug_catalog_parity.rs) and (2) the curated
    // operation->dataset_slug maps (operation_dataset_slug.rs) which return None for any unregistered
    // operation. This boundary is the last-resort *shape* gate, not a membership gate — by design.
    if !crate::source_slug::is_canonical_source_slug(source_slug) {
        return Err(invalid_bronze_key_part(
            "source_slug",
            "must be canonical \"{providerid}__{dataset_slug}\" \
             (known provider id + '__' + lowercase snake_case dataset, no '-')",
        ));
    }
    Ok(())
}

/// Validates a Hive partition path: zero or more `/`-separated `key=value` segments.
///
/// An empty path is allowed (a dataset without a meaningful partition). When non-empty, every
/// segment must be a clean Hive `key=value` pair (no `partition=` wrapper, no bare directory).
fn validate_partition_path(field: &'static str, value: &str) -> Result<(), BronzeObjectKeyError> {
    if value.is_empty() {
        return Ok(());
    }
    if value.starts_with('/') || value.ends_with('/') {
        return Err(invalid_bronze_key_part(
            field,
            "must not start or end with '/'",
        ));
    }
    if value.contains('\\') {
        return Err(invalid_bronze_key_part(
            field,
            "must not contain backslash separators",
        ));
    }
    if value.contains("..") {
        return Err(invalid_bronze_key_part(
            field,
            "must not contain traversal markers",
        ));
    }
    for segment in value.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(invalid_bronze_key_part(
                field,
                "must not contain empty, '.', or '..' path segments",
            ));
        }
        // Each partition segment must be a single Hive key=value pair. This rejects the legacy
        // `partition=operation=...` double wrapper and any bare directory segment.
        let Some((key, partition_value)) = segment.split_once('=') else {
            return Err(invalid_bronze_key_part(
                field,
                "each partition segment must be a Hive 'key=value' pair",
            ));
        };
        if key.is_empty() || partition_value.is_empty() || partition_value.contains('=') {
            return Err(invalid_bronze_key_part(
                field,
                "each partition segment must be exactly one non-empty 'key=value' pair",
            ));
        }
        // SEMANTIC GUARD 1: reserved partition-KEY blocklist. A partition key names
        // *what a slice of the dataset is* (region, period, dataset, pnu). These reserved names are
        // request knobs (page-size, format, paging) or constants/secrets (service key, filter kind)
        // — they are NOT a meaningful partition axis and were the seed of prior cadastral jank. A
        // careless new lane that folds a request knob into the path is rejected structurally here.
        if is_reserved_partition_key(key) {
            return Err(invalid_bronze_key_part(
                field,
                "partition key is a reserved request-knob/constant, not a meaningful \
                 partition axis (e.g. size, pageno, format, servicekey, filter_kind)",
            ));
        }
        // SEMANTIC GUARD 2a: an opaque hash/uuid as a partition VALUE means the path
        // encodes an unreadable digest instead of meaning (the old `filter_sha256=<region hash>`).
        if is_opaque_hash_or_uuid(partition_value) {
            return Err(invalid_bronze_key_part(
                field,
                "partition value must be a readable identifier, not an opaque hash/uuid digest",
            ));
        }
    }
    Ok(())
}

/// Reserved partition KEYs that must never appear as a Hive `key=` partition axis.
///
/// These are request knobs (paging / output format) or constants/secrets, not slices of the
/// dataset. Compared case-insensitively so no casing variant slips through.
fn is_reserved_partition_key(key: &str) -> bool {
    const RESERVED: &[&str] = &[
        "provider_file_period",
        "provider_snapshot_date",
        "snapshot_period",
        "snapshot_date",
        "snapshot_granularity",
        "snapshot_basis",
        "provider_updated_at",
        "ingest_date",
        "collected_at",
        "run_id",
        "checksum",
        "checksum_sha256",
        "sha256",
        "version",
        "filter_kind",
        "size",
        "numofrows",
        "num_of_rows",
        "pageno",
        "page_no",
        "format",
        "_type",
        "columns",
        "servicekey",
    ];
    let lowered = key.to_ascii_lowercase();
    RESERVED.contains(&lowered.as_str())
}

fn validate_operation_partition(
    source_slug: &str,
    partition_path: &str,
) -> Result<(), BronzeObjectKeyError> {
    for segment in partition_path.split('/') {
        let Some((key, operation)) = segment.split_once('=') else {
            continue;
        };
        if key.eq_ignore_ascii_case("operation")
            && crate::operation_dataset_slug::operation_collapses_into_slug(operation, source_slug)
        {
            return Err(invalid_bronze_key_part(
                "partition_path",
                "operation is already represented by source_slug",
            ));
        }
    }
    Ok(())
}

/// Returns true when `value` is a single bare token that is an opaque content digest:
/// either an all-lowercase-hex run of **>= 32** chars, or a `8-4-4-4-12` hex UUID shape.
///
/// This is intentionally narrow so meaningful identifiers still pass: a short named
/// `filter_fingerprint=<12 hex>` (12 < 32), uppercase provider file ids like
/// `OPN209912310000000002`, numeric region/PNU/date codes, and dataset names are all NOT opaque.
fn is_opaque_hash_or_uuid(value: &str) -> bool {
    is_lowercase_hex_run(value, 32) || is_uuid_shape(value)
}

/// True when `value` is entirely lowercase hex (`0-9`, `a-f`) and at least `min_len` chars long.
fn is_lowercase_hex_run(value: &str, min_len: usize) -> bool {
    value.len() >= min_len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// True when `value` is a canonical `8-4-4-4-12` hex UUID shape (lowercase hex groups, dashes).
fn is_uuid_shape(value: &str) -> bool {
    let mut groups = value.split('-');
    let expected_lens = [8_usize, 4, 4, 4, 12];
    for &len in &expected_lens {
        match groups.next() {
            Some(group) if is_lowercase_hex_run(group, len) && group.len() == len => {}
            _ => return false,
        }
    }
    groups.next().is_none()
}

/// Validates a leaf filename stem: non-empty, no path separators or traversal markers.
fn validate_leaf_name(value: &str) -> Result<(), BronzeObjectKeyError> {
    if value.is_empty() {
        return Err(invalid_bronze_key_part("leaf_name", "must not be empty"));
    }
    if value.contains('/') || value.contains('\\') {
        return Err(invalid_bronze_key_part(
            "leaf_name",
            "must not contain path separators (it is a filename, not a directory)",
        ));
    }
    if value.contains("..") || value == "." {
        return Err(invalid_bronze_key_part(
            "leaf_name",
            "must not contain traversal markers",
        ));
    }
    // SEMANTIC GUARD 2b: the leaf names a provider file/page (`page-000001`,
    // `OPN209912310000000002`), not a content hash. An opaque hash/uuid stem means the path is
    // digest-only blob paths instead of file/page identity → reject them structurally.
    if is_opaque_hash_or_uuid(value) {
        return Err(invalid_bronze_key_part(
            "leaf_name",
            "must be a readable provider file/page identity, not an opaque hash/uuid digest",
        ));
    }
    // G5 (§7): the leaf carries no run stamp. A stamp made each retry a new
    // key and a new ledger row (3,969 of them in 24 sources, F12), and readers parsed it back as
    // the snapshot time; when an object was collected is the ledger's `collected_at`.
    if crate::run_stamp::run_stamp_range(value).is_some() {
        return Err(invalid_bronze_key_part(
            "leaf_name",
            "must not carry a run stamp (YYYYMMDDtHHMMSSz); when an object was collected is the              ledger's collected_at, and a key that names its bytes is --sha256-<hex>",
        ));
    }
    Ok(())
}

fn validate_extension(extension: &str) -> Result<(), BronzeObjectKeyError> {
    if extension.is_empty() {
        return Err(invalid_bronze_key_part("extension", "must not be empty"));
    }
    if !extension
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    {
        return Err(invalid_bronze_key_part(
            "extension",
            "must contain only lowercase ASCII letters and digits",
        ));
    }
    Ok(())
}

fn invalid_bronze_key_part(field: &'static str, reason: &str) -> BronzeObjectKeyError {
    BronzeObjectKeyError::InvalidPart {
        field,
        reason: reason.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        bronze_content_object_key_checksum, build_bronze_content_object_key, build_bronze_file_key,
        build_bronze_object_key, is_opaque_hash_or_uuid, BronzeObjectKeyParts,
    };

    #[test]
    fn bronze_object_key_uses_readable_identity_layout() -> Result<(), Box<dyn std::error::Error>> {
        // data.go.kr API-page lane: meaningful sigungu/bjdong partitions, page leaf filename.
        // No redundant operation, run_id, `partition=` wrapper, or provider-id directory.
        let key = build_bronze_object_key(BronzeObjectKeyParts {
            source_slug: "datagokr__building_register_main",
            partition_path: "sigungu=11680/bjdong=10300",
            leaf_name: "page-000001",
            extension: "json",
        })?;

        assert_eq!(
            key.as_str(),
            "bronze/source=datagokr__building_register_main/sigungu=11680/bjdong=10300/page-000001.json"
        );
        Ok(())
    }

    #[test]
    fn bronze_object_key_hub_bulk_leaf_is_provider_file_id(
    ) -> Result<(), Box<dyn std::error::Error>> {
        // Hub bulk lane: provider_file_id is the physical identity. Provider period/date remains
        // typed Catalog metadata and is not duplicated in the object key.
        let key = build_bronze_object_key(BronzeObjectKeyParts {
            source_slug: "hubgokr__building_register_main",
            partition_path: "",
            leaf_name: "OPN209912310000000008",
            extension: "zip",
        })?;

        assert_eq!(
            key.as_str(),
            "bronze/source=hubgokr__building_register_main/OPN209912310000000008.zip"
        );
        Ok(())
    }

    #[test]
    fn a_file_is_kept_under_the_provider_s_id_of_it() -> Result<(), Box<dyn std::error::Error>> {
        let key = |source: &str, operation: &str, id: &str, sha256: Option<&str>| {
            build_bronze_file_key(source, operation, id, "zip", sha256)
        };
        assert_eq!(
            key(
                "hubgokr__building_register_main",
                "building_register_main",
                "OPN209912310000000008",
                None
            )?
            .as_str(),
            "bronze/source=hubgokr__building_register_main/OPN209912310000000008.zip"
        );
        // An operation the source is not called after is a directory of its own, and bytes that may change name the key.
        let sha256 = "a".repeat(64);
        assert_eq!(
            key("codegokr__legal_dong_code", "regCodeL", "regcode", Some(&sha256))?.as_str(),
            format!("bronze/source=codegokr__legal_dong_code/operation=regCodeL/regcode--sha256-{sha256}.zip")
        );
        assert!(key(
            "hubgokr__building_register_main",
            "building_register_main",
            "../OPN1",
            None
        )
        .is_err());
        assert!(key(
            "hubgokr__building_register_main",
            "building_register_main",
            "OPN1",
            Some("short")
        )
        .is_err());
        Ok(())
    }

    #[test]
    fn bronze_object_key_allows_empty_partition_path() -> Result<(), Box<dyn std::error::Error>> {
        let key = build_bronze_object_key(BronzeObjectKeyParts {
            source_slug: "hubgokr__building_register_main",
            partition_path: "",
            leaf_name: "OPN209912310000000008",
            extension: "zip",
        })?;

        assert_eq!(
            key.as_str(),
            "bronze/source=hubgokr__building_register_main/OPN209912310000000008.zip"
        );
        Ok(())
    }

    #[test]
    fn bronze_object_key_rejects_non_canonical_source_slug(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let partition = "sigungu=11680";

        // The old (pre-rename) hyphenated slug must be rejected at the write boundary: it would
        // otherwise leak a non-canonical Bronze key. This is the bug the guard closes.
        assert!(
            build_bronze_object_key(BronzeObjectKeyParts {
                source_slug: "molit-building-register",
                partition_path: partition,
                leaf_name: "page-000001",
                extension: "json",
            })
            .is_err(),
            "old-format slug molit-building-register must be rejected at the Bronze write boundary"
        );

        // The canonical slug must still produce the expected key.
        let key = build_bronze_object_key(BronzeObjectKeyParts {
            source_slug: "datagokr__building_register_main",
            partition_path: partition,
            leaf_name: "page-000001",
            extension: "json",
        })?;
        assert!(
            key.as_str()
                .starts_with("bronze/source=datagokr__building_register_main/"),
            "unexpected key: {}",
            key.as_str()
        );
        Ok(())
    }

    #[test]
    fn bronze_object_key_rejects_legacy_partition_wrapper() {
        // The legacy `partition=operation=...` double wrapper is no longer a valid partition path.
        assert!(
            build_bronze_object_key(BronzeObjectKeyParts {
                source_slug: "datagokr__building_register_main",
                partition_path: "partition=operation=getBrTitleInfo",
                leaf_name: "page-000001",
                extension: "json",
            })
            .is_err(),
            "legacy partition=operation= wrapper must be rejected"
        );
    }

    #[test]
    fn bronze_object_key_rejects_ambiguous_path_parts() -> Result<(), Box<dyn std::error::Error>> {
        let valid_partition = "sigungu=11680";

        // These must be rejected.
        for (source_slug, partition_path, leaf_name, extension) in [
            // Uppercase slug rejected.
            ("MOLIT", valid_partition, "page-000001", "json"),
            // Leading underscore rejected.
            (
                "_datagokr__building_register",
                valid_partition,
                "page-000001",
                "json",
            ),
            // Trailing underscore rejected.
            (
                "datagokr__building_register_",
                valid_partition,
                "page-000001",
                "json",
            ),
            // Leading hyphen rejected.
            ("-datagokr", valid_partition, "page-000001", "json"),
            // Trailing hyphen rejected.
            ("datagokr-", valid_partition, "page-000001", "json"),
            // Leading slash in partition rejected.
            (
                "datagokr__building_register_main",
                "/operation=getBrTitleInfo",
                "page-000001",
                "json",
            ),
            // Path traversal in partition rejected.
            (
                "datagokr__building_register_main",
                "operation=../gold",
                "page-000001",
                "json",
            ),
            // Bare directory partition segment (no '=') rejected.
            (
                "datagokr__building_register_main",
                "operation",
                "page-000001",
                "json",
            ),
            // Leaf with a path separator rejected (must be a filename).
            (
                "datagokr__building_register_main",
                valid_partition,
                "sub/page-000001",
                "json",
            ),
            // Leaf traversal rejected.
            (
                "datagokr__building_register_main",
                valid_partition,
                "..",
                "json",
            ),
            // Leading dot in extension rejected.
            (
                "datagokr__building_register_main",
                valid_partition,
                "page-000001",
                ".json",
            ),
        ] {
            assert!(
                build_bronze_object_key(BronzeObjectKeyParts {
                    source_slug,
                    partition_path,
                    leaf_name,
                    extension,
                })
                .is_err(),
                "expected invalid key parts: {source_slug:?} {partition_path:?} {leaf_name:?} {extension:?}"
            );
        }

        // Single underscore in the middle must be ACCEPTED.
        let Ok(_) = build_bronze_object_key(BronzeObjectKeyParts {
            source_slug: "vworldkr__cadastral",
            partition_path: valid_partition,
            leaf_name: "page-000001",
            extension: "json",
        }) else {
            return Err("single underscore slug vworldkr__cadastral must be accepted".into());
        };

        // Double underscore separator (provider__dataset) must be ACCEPTED.
        let Ok(_) = build_bronze_object_key(BronzeObjectKeyParts {
            source_slug: "datagokr__building_register_main",
            partition_path: valid_partition,
            leaf_name: "page-000001",
            extension: "json",
        }) else {
            return Err(
                "double underscore slug datagokr__building_register_main must be accepted".into(),
            );
        };

        Ok(())
    }

    /// Every current (post-collapse, post-cadastral-redesign) lane key shape must still build OK.
    /// These are the real shapes the semantic guard must NOT reject (purely additive validation).
    #[test]
    fn semantic_guard_accepts_all_current_lane_shapes() -> Result<(), Box<dyn std::error::Error>> {
        for (label, source_slug, partition_path, leaf_name, extension) in [
            // building_register API-page lane: sigungu/bjdong partitions, page leaf.
            (
                "building_register sigungu/bjdong/page",
                "datagokr__building_register_main",
                "sigungu=11680/bjdong=10300",
                "page-000001",
                "json",
            ),
            // real_transaction API-page lane: lawd + deal_ymd partitions, page leaf.
            (
                "real_transaction lawd/deal_ymd/page",
                "datagokr__apt_trade",
                "lawd=11680/deal_ymd=202605",
                "page-000001",
                "json",
            ),
            // V-World cadastral single-field scope key: dataset + pnu.
            (
                "vworld cadastral dataset/pnu",
                "vworldkr__cadastral",
                "dataset=LP_PA_CBND_BUBUN/pnu=9999900601100010000",
                "page-000001",
                "json",
            ),
            // V-World cadastral single-field scope key: dataset + emd.
            (
                "vworld cadastral dataset/emd",
                "vworldkr__cadastral",
                "dataset=LP_PA_CBND_BUBUN/emd=9999900601",
                "page-000001",
                "json",
            ),
            // V-World cadastral compound scope key: short named filter_fingerprint (12 hex < 32).
            (
                "vworld cadastral dataset/filter_fingerprint",
                "vworldkr__cadastral",
                "dataset=LP_PA_CBND_BUBUN/filter_fingerprint=a1b2c3d4e5f6",
                "page-000001",
                "json",
            ),
            // V-World plain pnu lane.
            (
                "vworld pnu",
                "vworldkr__cadastral",
                "pnu=9999900601100010000",
                "page-000001",
                "json",
            ),
            // Hub bulk lane: only the uppercase OPN provider file id is physical identity.
            (
                "hub OPN leaf",
                "hubgokr__building_register_main",
                "",
                "OPN209912310000000002",
                "zip",
            ),
        ] {
            build_bronze_object_key(BronzeObjectKeyParts {
                source_slug,
                partition_path,
                leaf_name,
                extension,
            })
            .map_err(|e| format!("current lane key was rejected ({label}): {e}"))?;
        }
        Ok(())
    }

    /// The reserved partition-KEY blocklist: request knobs / constants must never be partition keys.
    #[test]
    fn semantic_guard_rejects_reserved_partition_keys() {
        let base = ("datagokr__building_register_main", "page-000001", "json");
        for reserved_segment in [
            "filter_kind=attr",
            "size=000010",
            "numofrows=1000",
            "num_of_rows=1000",
            "pageno=1",
            "page_no=1",
            "format=json",
            "_type=json",
            "columns=a,b,c",
            "servicekey=abc",
            // case-insensitive: keys must be rejected regardless of case.
            "ServiceKey=abc",
            "PageNo=1",
            "FORMAT=json",
        ] {
            let partition_path = format!("sigungu=11680/{reserved_segment}");
            assert!(
                build_bronze_object_key(BronzeObjectKeyParts {
                    source_slug: base.0,
                    partition_path: &partition_path,
                    leaf_name: base.1,
                    extension: base.2,
                })
                .is_err(),
                "reserved partition key segment must be rejected: {reserved_segment:?}"
            );
        }
    }

    #[test]
    fn semantic_guard_rejects_catalog_metadata_partition_keys() {
        for metadata_segment in [
            "provider_file_period=2026-04",
            "provider_snapshot_date=2026-04-01",
            "snapshot_period=2026-04",
            "snapshot_date=2026-04-01",
            "snapshot_granularity=month",
            "snapshot_basis=provider_file_period",
            "provider_updated_at=2026-04-09",
            "ingest_date=2026-07-02",
            "collected_at=2026-07-02T12:00:00Z",
            "run_id=0196e7e0-3c20-7000-8000-000000000001",
            "checksum_sha256=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "version=1",
        ] {
            assert!(
                build_bronze_object_key(BronzeObjectKeyParts {
                    source_slug: "hubgokr__building_register_main",
                    partition_path: metadata_segment,
                    leaf_name: "OPN209912310000000002",
                    extension: "zip",
                })
                .is_err(),
                "catalog metadata must not become a physical path segment: {metadata_segment:?}"
            );
        }
    }

    #[test]
    fn semantic_guard_rejects_operation_repeated_by_source_slug() {
        assert!(
            build_bronze_object_key(BronzeObjectKeyParts {
                source_slug: "datagokr__building_register_main",
                partition_path: "operation=getBrTitleInfo/sigungu=11680/bjdong=10300",
                leaf_name: "page-000001",
                extension: "json",
            })
            .is_err(),
            "operation already represented by source_slug must not be repeated in the path"
        );
    }

    /// G5: a leaf carries no run stamp, in either case; a provider number
    /// that only holds digits is not one.
    #[test]
    fn a_leaf_carries_no_run_stamp() {
        let key = |leaf: &str| {
            build_bronze_object_key(BronzeObjectKeyParts {
                source_slug: "courtauctiongokr__item",
                partition_path: "operation=searchControllerMain",
                leaf_name: leaf,
                extension: "gz",
            })
        };
        for stamped in [
            "item-20991231t235959z",
            "item-detail-part0001-20991231t235959z",
            "regcode-20991231T235959Z",
            "notice-detail-20991231t235959z-000",
        ] {
            assert!(key(stamped).is_err(), "{stamped} carries a run stamp");
        }
        for leaf in [
            "item",
            "item-detail-part0001",
            "OPN209912310000000002",
            "20991231DS99999-1",
            "page-000001",
        ] {
            assert!(key(leaf).is_ok(), "{leaf} carries no run stamp");
        }
    }

    /// Opaque hash / uuid values are forbidden as partition values and as leaf stems.
    #[test]
    fn semantic_guard_rejects_opaque_hash_or_uuid_values() {
        let hex64 = "a".repeat(64);
        let uuid = "550e8400-e29b-41d4-a716-446655440000";

        // Bare 64-hex as a partition value → rejected.
        assert!(
            build_bronze_object_key(BronzeObjectKeyParts {
                source_slug: "vworldkr__cadastral",
                partition_path: &format!("filter_sha256={hex64}"),
                leaf_name: "page-000001",
                extension: "json",
            })
            .is_err(),
            "bare 64-hex partition value must be rejected"
        );

        // uuid as a partition value → rejected.
        assert!(
            build_bronze_object_key(BronzeObjectKeyParts {
                source_slug: "vworldkr__cadastral",
                partition_path: &format!("scope={uuid}"),
                leaf_name: "page-000001",
                extension: "json",
            })
            .is_err(),
            "uuid partition value must be rejected"
        );

        // Bare 64-hex as a leaf stem → rejected (content-hash-in-path).
        assert!(
            build_bronze_object_key(BronzeObjectKeyParts {
                source_slug: "vworldkr__cadastral",
                partition_path: "dataset=LP_PA_CBND_BUBUN/pnu=9999900601100010000",
                leaf_name: &hex64,
                extension: "json",
            })
            .is_err(),
            "bare 64-hex leaf stem must be rejected"
        );

        // uuid as a leaf stem → rejected.
        assert!(
            build_bronze_object_key(BronzeObjectKeyParts {
                source_slug: "vworldkr__cadastral",
                partition_path: "dataset=LP_PA_CBND_BUBUN/pnu=9999900601100010000",
                leaf_name: uuid,
                extension: "json",
            })
            .is_err(),
            "uuid leaf stem must be rejected"
        );
    }

    /// Unit coverage for the shared opaque-hash/uuid predicate, including the must-NOT-match cases.
    #[test]
    fn is_opaque_hash_or_uuid_classifies_correctly() {
        // Opaque: 32+ char lowercase hex, and uuid shape.
        assert!(is_opaque_hash_or_uuid(&"a".repeat(32)));
        assert!(is_opaque_hash_or_uuid(&"a".repeat(64)));
        assert!(is_opaque_hash_or_uuid(&"0123456789abcdef".repeat(2))); // 32 hex
        assert!(is_opaque_hash_or_uuid(
            "550e8400-e29b-41d4-a716-446655440000"
        ));

        // NOT opaque — these are real, meaningful values that must still pass.
        assert!(!is_opaque_hash_or_uuid("a1b2c3d4e5f6")); // 12 hex < 32
        assert!(!is_opaque_hash_or_uuid("page-000001"));
        assert!(!is_opaque_hash_or_uuid("OPN209912310000000002")); // uppercase, not lowercase-hex
        assert!(!is_opaque_hash_or_uuid("11680")); // sigungu / lawd
        assert!(!is_opaque_hash_or_uuid("10300")); // bjdong
        assert!(!is_opaque_hash_or_uuid("9999900601100010000")); // pnu (decimal, but 19 chars)
        assert!(!is_opaque_hash_or_uuid("2026-04")); // provider_file_period
        assert!(!is_opaque_hash_or_uuid("202605")); // deal_ymd
        assert!(!is_opaque_hash_or_uuid("LP_PA_CBND_BUBUN")); // dataset
                                                              // 32+ chars but contains non-hex (g) → not opaque hex.
        assert!(!is_opaque_hash_or_uuid(&format!("g{}", "a".repeat(40))));
        // Dash-grouped but wrong uuid group sizes (4-4-4-4-12, not 8-4-4-4-12) → not a uuid shape,
        // and short enough per group that it is not a >=32 hex run either.
        assert!(!is_opaque_hash_or_uuid(
            "550e-8400-e29b-41d4-a716446655440000"
        ));
        // Uuid group sizes but uppercase hex → not a (lowercase) uuid shape.
        assert!(!is_opaque_hash_or_uuid(
            "550E8400-E29B-41D4-A716-446655440000"
        ));
    }

    #[test]
    fn a_content_key_names_its_payload_and_reads_back() -> Result<(), Box<dyn std::error::Error>> {
        let base = foundation_shared_kernel::ObjectKey::parse(
            "bronze/source=vworldkr__parcel_number_change_history/20991231DS99994-9007.zip",
        )?;
        let checksum = "0123456789abcdef".repeat(4);
        let key = build_bronze_content_object_key(&base, &checksum)?;
        assert_eq!(
            key.as_str(),
            format!(
                "bronze/source=vworldkr__parcel_number_change_history/20991231DS99994-9007--sha256-{checksum}.zip"
            )
        );
        assert_eq!(
            bronze_content_object_key_checksum(key.as_str()),
            Some(checksum.as_str())
        );
        assert_eq!(bronze_content_object_key_checksum(base.as_str()), None);
        Ok(())
    }

    #[test]
    fn a_content_key_refuses_a_bad_checksum_or_a_second_qualifier(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let base = foundation_shared_kernel::ObjectKey::parse(
            "bronze/source=vworldkr__parcel_number_change_history/20991231DS99994-9007.zip",
        )?;
        for checksum in ["A".repeat(64), "a".repeat(63), "g".repeat(64)] {
            assert!(build_bronze_content_object_key(&base, &checksum).is_err());
        }
        let qualified = build_bronze_content_object_key(&base, &"a".repeat(64))?;
        assert!(build_bronze_content_object_key(&qualified, &"b".repeat(64)).is_err());
        Ok(())
    }
}
