use super::parse_webhook_endpoint_specs;

#[test]
fn webhook_endpoint_specs_parse_name_url_pairs() -> anyhow::Result<()> {
    let specs = parse_webhook_endpoint_specs(
        "gongzzang=https://gongzzang.example.invalid/foundation-platform/events; \
             dawneer=https://dawneer.example.invalid/foundation-platform/events",
    )?;

    assert_eq!(specs.len(), 2);
    assert_eq!(specs[0].0, "gongzzang");
    assert_eq!(
        specs[0].1,
        "https://gongzzang.example.invalid/foundation-platform/events"
    );
    assert_eq!(specs[1].0, "dawneer");
    assert_eq!(
        specs[1].1,
        "https://dawneer.example.invalid/foundation-platform/events"
    );
    Ok(())
}

#[test]
fn webhook_endpoint_specs_reject_empty_name() -> anyhow::Result<()> {
    let error = match parse_webhook_endpoint_specs("=https://example.test/events") {
        Ok(specs) => anyhow::bail!("expected parse failure, got {specs:?}"),
        Err(error) => error,
    };

    assert!(error.to_string().contains("name"));
    Ok(())
}

#[test]
fn webhook_endpoint_specs_reject_missing_url() -> anyhow::Result<()> {
    let error = match parse_webhook_endpoint_specs("gongzzang=") {
        Ok(specs) => anyhow::bail!("expected parse failure, got {specs:?}"),
        Err(error) => error,
    };

    assert!(error.to_string().contains("url"));
    Ok(())
}
