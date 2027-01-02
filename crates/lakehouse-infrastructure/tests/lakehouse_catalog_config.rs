//! Contract tests for lakehouse catalog configuration.

use std::collections::BTreeMap;

use lakehouse_infrastructure::{
    LakehouseCatalogConfig, LakehouseCatalogConfigError, LakehouseCatalogProvider,
};

fn vars(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn parses_r2_data_catalog_configuration() -> Result<(), LakehouseCatalogConfigError> {
    let config = LakehouseCatalogConfig::from_vars(&vars(&[
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_PROVIDER,
            "r2_data_catalog",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_URI,
            "https://catalog.cloudflarestorage.com/account/catalog",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_WAREHOUSE,
            "foundation-platform",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_WRITER_TOKEN,
            "secret-token",
        ),
    ]))?;

    assert_eq!(config.provider, LakehouseCatalogProvider::R2DataCatalog);
    assert_eq!(
        config.catalog_uri,
        "https://catalog.cloudflarestorage.com/account/catalog"
    );
    assert_eq!(config.warehouse, "foundation-platform");
    assert_eq!(config.catalog_token.as_deref(), Some("secret-token"));
    Ok(())
}

/// The operations map reads with the read-only token and never falls back to the writer's: a
/// process that holds both still gets the reader, and one that holds only the writer gets no
/// token at all.
#[test]
fn the_reader_configuration_takes_only_the_read_only_token(
) -> Result<(), LakehouseCatalogConfigError> {
    let base = [
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_PROVIDER,
            "r2_data_catalog",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_URI,
            "https://catalog.example.test/account/catalog",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_WAREHOUSE,
            "foundation-platform",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_WRITER_TOKEN,
            "writer-token",
        ),
    ];
    let mut both = base.to_vec();
    both.push((
        foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_READER_TOKEN,
        "reader-token",
    ));

    let reader = LakehouseCatalogConfig::reader_from_vars(&vars(&both))?;
    assert_eq!(reader.catalog_token.as_deref(), Some("reader-token"));
    let writer = LakehouseCatalogConfig::from_vars(&vars(&both))?;
    assert_eq!(writer.catalog_token.as_deref(), Some("writer-token"));
    let writer_only = LakehouseCatalogConfig::reader_from_vars(&vars(&base))?;
    assert_eq!(writer_only.catalog_token, None);
    Ok(())
}

#[test]
fn rejects_missing_required_catalog_uri() {
    let result = LakehouseCatalogConfig::from_vars(&vars(&[
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_PROVIDER,
            "r2_data_catalog",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_WAREHOUSE,
            "foundation-platform",
        ),
    ]));

    assert!(
        matches!(&result, Err(LakehouseCatalogConfigError::Settings(said))
            if said.contains(foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_URI)),
        "{result:?}"
    );
}

#[test]
fn rejects_unknown_provider() {
    let result = LakehouseCatalogConfig::from_vars(&vars(&[
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_PROVIDER,
            "custom",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_URI,
            "https://example.com/catalog",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_WAREHOUSE,
            "foundation-platform",
        ),
    ]));

    assert!(
        matches!(&result, Err(LakehouseCatalogConfigError::Settings(said))
            if said.contains(foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_PROVIDER)),
        "{result:?}"
    );
}

#[test]
fn debug_output_redacts_catalog_token() -> Result<(), LakehouseCatalogConfigError> {
    let config = LakehouseCatalogConfig::from_vars(&vars(&[
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_PROVIDER,
            "r2_data_catalog",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_URI,
            "https://example.com/catalog",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_WAREHOUSE,
            "foundation-platform",
        ),
        (
            foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_WRITER_TOKEN,
            "secret-token",
        ),
    ]))?;

    let debug = format!("{config:?}");

    assert!(debug.contains("catalog_token: \"<redacted>\""));
    assert!(!debug.contains("secret-token"));
    Ok(())
}

#[test]
fn the_declared_requirements_are_what_each_loader_needs() {
    use clap::Args as _;
    use lakehouse_infrastructure::{
        LakehouseCatalogReaderSettings, LakehouseCatalogWriterSettings,
    };

    type Load = fn(
        &BTreeMap<String, String>,
    ) -> Result<LakehouseCatalogConfig, LakehouseCatalogConfigError>;
    let loaders: [(Vec<String>, Load); 2] = [
        (
            foundation_shared_kernel::settings::requirements(
                &LakehouseCatalogWriterSettings::augment_args(clap::Command::new("writer")),
            ),
            LakehouseCatalogConfig::from_vars,
        ),
        (
            foundation_shared_kernel::settings::requirements(
                &LakehouseCatalogReaderSettings::augment_args(clap::Command::new("reader")),
            ),
            LakehouseCatalogConfig::reader_from_vars,
        ),
    ];
    for (requirements, load) in loaders {
        // Every required name set and nothing else: enough. Any one of them gone: refused.
        let enough: BTreeMap<String, String> = requirements
            .iter()
            .filter_map(|line| match line.split_once(' ') {
                Some(("required" | "one-of", names)) => names.split(' ').next(),
                _ => None,
            })
            .map(|name| {
                let value = if name.ends_with("_PROVIDER") {
                    "iceberg_rest"
                } else {
                    "synthetic"
                };
                (name.to_owned(), value.to_owned())
            })
            .collect();
        assert!(load(&enough).is_ok(), "the declared names alone load");
        for name in enough.keys() {
            let mut without = enough.clone();
            without.remove(name);
            assert!(
                load(&without).is_err(),
                "{name} is declared required and is"
            );
        }
        // The optional token is read when it is there.
        let token = requirements
            .iter()
            .find_map(|line| line.strip_prefix("optional "));
        let mut with_token = enough.clone();
        with_token.extend(token.map(|name| (name.to_owned(), "synthetic-token".to_owned())));
        assert_eq!(
            load(&with_token)
                .ok()
                .and_then(|config| config.catalog_token),
            Some("synthetic-token".to_owned())
        );
    }
}

/// A request to Glue is signed for the Region its address names: another host has none to sign for.
#[test]
fn an_aws_glue_catalog_names_its_region_in_its_address() -> Result<(), LakehouseCatalogConfigError>
{
    let at = |provider: &str, uri: &str| {
        LakehouseCatalogConfig::from_vars(&vars(&[
            (
                foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_PROVIDER,
                provider,
            ),
            (
                foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_URI,
                uri,
            ),
            (
                foundation_shared_kernel::settings::names::LAKEHOUSE_WAREHOUSE,
                "000000000000",
            ),
        ]))
    };
    let glue = "https://glue.ap-northeast-2.amazonaws.com/iceberg";
    assert_eq!(at("aws_glue", glue)?.aws_region(), Some("ap-northeast-2"));
    assert_eq!(at("iceberg_rest", glue)?.aws_region(), None);
    for elsewhere in [
        "http://glue.ap-northeast-2.amazonaws.com/iceberg",
        "https://glue.amazonaws.com/iceberg",
        "https://glue.x.invalid.amazonaws.com/iceberg",
        "https://glue.invalid/ap-northeast-2.amazonaws.com/",
    ] {
        assert_eq!(at("aws_glue", elsewhere)?.aws_region(), None, "{elsewhere}");
    }
    Ok(())
}
