// Fixture for tools/semgrep/rules/no-rendition-ladder-writes.yml (`opengrep scan --test`). Not compiled.

async fn ladder(prefix: &ObjectKeyPrefix, source: &Sha256Hex) -> anyhow::Result<()> {
    // ruleid: no-rendition-ladder-writes
    let key = rendition_key(prefix, 1, source, 400, MediaFormat::Avif)?;
    // ruleid: no-rendition-ladder-writes
    let manifest = foundation_shared_kernel::rendition_manifest_key(prefix, 1, source)?;
    Ok(())
}

async fn original(prefix: &ObjectKeyPrefix, source: &Sha256Hex) -> anyhow::Result<()> {
    // ok: no-rendition-ladder-writes
    let key = content_addressed_key(prefix, source, MediaFormat::Jpeg)?;
    Ok(())
}
