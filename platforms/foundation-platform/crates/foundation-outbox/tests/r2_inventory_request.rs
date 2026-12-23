//! What an R2 inventory request accepts.

use std::{error::Error, io};

use foundation_outbox::object_storage::{
    normalize_r2_inventory_prefix, R2InventoryRequest, DEFAULT_R2_INVENTORY_MAX_KEYS,
    MAX_R2_INVENTORY_MAX_KEYS,
};

type TestResult<T = ()> = Result<T, Box<dyn Error + Send + Sync>>;

#[test]
fn r2_inventory_request_defaults_to_root_prefix_and_bounded_page_size() -> TestResult {
    let request = R2InventoryRequest::new(None, None)?;

    assert_eq!(request.prefix(), None);
    assert_eq!(request.max_keys(), DEFAULT_R2_INVENTORY_MAX_KEYS);
    Ok(())
}

#[test]
fn r2_inventory_prefix_accepts_provider_relative_prefixes() -> TestResult {
    assert_eq!(normalize_r2_inventory_prefix(None)?, None);
    assert_eq!(normalize_r2_inventory_prefix(Some(""))?, None);
    assert_eq!(
        normalize_r2_inventory_prefix(Some("bronze/source=molit-building-register/"))?,
        Some("bronze/source=molit-building-register/".to_owned())
    );
    Ok(())
}

#[test]
fn r2_inventory_prefix_rejects_ambiguous_or_absolute_prefixes() -> TestResult {
    for prefix in [
        " bronze/",
        "/bronze/",
        "bronze\\source",
        "bronze//source",
        "bronze/../gold/",
        "bronze/source=../gold/",
        "bronze/./source/",
    ] {
        let error = match normalize_r2_inventory_prefix(Some(prefix)) {
            Ok(value) => {
                return Err(io::Error::other(format!(
                    "prefix {prefix:?} should be rejected, got {value:?}"
                ))
                .into());
            }
            Err(error) => error,
        };
        assert!(
            error.to_string().contains("R2 inventory prefix"),
            "unexpected error for {prefix:?}: {error}"
        );
    }
    Ok(())
}

#[test]
fn r2_inventory_request_rejects_unbounded_page_sizes() -> TestResult {
    for max_keys in [0, -1, MAX_R2_INVENTORY_MAX_KEYS + 1] {
        let error = match R2InventoryRequest::new(None, Some(max_keys)) {
            Ok(request) => {
                return Err(io::Error::other(format!(
                    "max_keys {max_keys} should be rejected, got {request:?}"
                ))
                .into());
            }
            Err(error) => error,
        };
        assert!(
            error.to_string().contains("R2 inventory max_keys"),
            "unexpected error for {max_keys}: {error}"
        );
    }
    Ok(())
}
