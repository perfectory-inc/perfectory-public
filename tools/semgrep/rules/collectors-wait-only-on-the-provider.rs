// Fixture for tools/semgrep/rules/collectors-wait-only-on-the-provider.yml (`opengrep scan --test`). Not compiled.
async fn collect(client: &Client, pace: &ProviderRate) {
    // ruleid: collectors-wait-only-on-the-provider
    tokio::time::sleep(Duration::from_millis(500)).await;
    // ruleid: collectors-wait-only-on-the-provider
    std::thread::sleep(Duration::from_millis(500));
    // ruleid: collectors-wait-only-on-the-provider
    sleep_until(deadline).await;
    // ruleid: collectors-wait-only-on-the-provider
    spacing.wait_before_request().await;
    // ruleid: collectors-wait-only-on-the-provider
    let spacing = ProviderRequestSpacing::new(500);
    // ok: collectors-wait-only-on-the-provider
    pace.execute_paced(client.get(url)).await;
}
