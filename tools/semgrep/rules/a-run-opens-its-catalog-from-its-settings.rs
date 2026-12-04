// Fixture for tools/semgrep/rules/a-run-opens-its-catalog-from-its-settings.yml (`opengrep scan --test`). Not compiled.

async fn a_gold_build_on_aws() -> anyhow::Result<()> {
    // ruleid: a-run-opens-its-catalog-from-its-settings
    let catalog = IcebergRestCatalog::new(LakehouseCatalogConfig::from_env()?)?;
    catalog.load_main_snapshot_history("gold.parcel_energy_use").await?;
    Ok(())
}

async fn a_gold_build_with_its_settings() -> anyhow::Result<()> {
    // ok: a-run-opens-its-catalog-from-its-settings
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    // ok: a-run-opens-its-catalog-from-its-settings
    let reader = CatalogSettings::reader_from_env()?.rest_catalog().await?;
    catalog.load_main_snapshot_history("gold.parcel_energy_use").await?;
    Ok(())
}
