// Fixture for tools/semgrep/rules/lakehouse-catalog-calls-carry-the-session.yml (`opengrep scan --test`). Not built.

impl IcebergRestCatalog {
    async fn commit_table(&self, url: reqwest::Url, body: serde_json::Value) -> Result<(), LakehouseError> {
        // The body is in the request before it is signed.
        // ok: lakehouse-catalog-calls-carry-the-session
        let response = self.with_catalog_headers(self.client.post(url.clone()).json(&body)).await?.send().await?;
        // ruleid: lakehouse-catalog-calls-carry-the-session
        let unsigned = self.client.post(url).json(&body).send().await?;
        Ok(())
    }

    async fn fetch_once(&self, url: &reqwest::Url) -> Result<String, AttemptError> {
        // ok: lakehouse-catalog-calls-carry-the-session
        let request = self.attempt_headers(self.client.get(url.clone())).await?;
        // ruleid: lakehouse-catalog-calls-carry-the-session
        let bare = self.client.get(url.clone()).send().await;
        Ok(String::new())
    }
}
