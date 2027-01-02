//! Readdress mutation ledger contract.

use catalog_domain::{CatalogMutationKind, VectorTileBuildKind};

#[test]
fn readdress_has_a_distinct_idempotent_build_start_without_a_manifest_outcome() -> Result<(), String>
{
    let kind = CatalogMutationKind::parse("start_static_release_readdress")
        .map_err(|error| format!("readdress must have its own mutation ledger kind: {error}"))?;
    assert!(!kind.answers_with_manifest());
    assert_ne!(kind, CatalogMutationKind::StartLakehouseBake);
    assert!(CatalogMutationKind::ALL.contains(&kind));
    Ok(())
}

#[test]
fn a_build_kind_reads_back_as_it_is_spelled_and_no_other_word_is_one() {
    for kind in VectorTileBuildKind::ALL {
        assert_eq!(VectorTileBuildKind::parse(kind.as_str()), Ok(kind));
    }
    assert!(VectorTileBuildKind::parse("copy").is_err());
}
