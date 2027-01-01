//! The edition of the parcels (`foundation_outbox::serving_edition`, which every door reads), with where the by-PNU
//! lanes' documents lie in it.

pub use foundation_outbox::serving_edition::*;

use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::r2_layout::by_pnu;

impl DocumentLane for ByPnuLane {
    fn name(self) -> &'static str {
        Self::name(self)
    }

    fn manifest_key(self) -> anyhow::Result<String> {
        Ok(by_pnu::manifest_key(self)?.to_owned())
    }

    fn edition_manifest_key(self, registry: i64) -> anyhow::Result<String> {
        by_pnu::edition_manifest_key(self, registry)
    }

    fn is_manifest_key(self, key: &str) -> bool {
        by_pnu::is_manifest_key(self, key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"{"schema_version": 1, "edition": "209912-31",
        "files": {"data-api/parcels": "serving/data-api/all/parcels-31.json", "tiles": "tiles/31.json"},
        "switched_at_utc": "2099-12-01T00:00:00Z", "next": null,
        "previous": {"edition": "209911-30", "files": {}}}"#;

    /// The parcel documents' manifest a run that read the registry at each snapshot writes.
    #[test]
    fn an_edition_not_in_service_is_never_written_over_the_one_that_is() -> anyhow::Result<()> {
        let file =
            |next: &str| ServingEdition::parse(FILE.replace(r#""next": null"#, next).as_bytes());
        let of = |file: &ServingEdition, registry| file.documents_of(registry, ByPnuLane::Parcel);
        let (always, new) = (by_pnu::manifest_key(ByPnuLane::Parcel)?, |registry| {
            by_pnu::edition_manifest_key(ByPnuLane::Parcel, registry)
        });
        // The edition in service names no manifest of the lane, and the one before it neither.
        let first = file(r#""next": null"#)?;
        assert_eq!(of(&first, 31)?, always);
        assert_eq!(of(&first, 32)?, new(32)?);
        assert_eq!(of(&first, 30)?, new(30)?);
        // The next one names its own.
        let named = r#""next": {"edition": "209912-32", "files": {
            "documents/parcel": "serving/parcels/by-pnu/editions/7/manifest.json"}}"#;
        assert_eq!(of(&file(named)?, 32)?, new(7)?);
        // What is not a manifest of the lane is refused, not written over.
        let foreign = named.replace("/editions/7/manifest", "/v1/9999900000100000000");
        assert!(of(&file(&foreign)?, 32).is_err());
        Ok(())
    }
}
