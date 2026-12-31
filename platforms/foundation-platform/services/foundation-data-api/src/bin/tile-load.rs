//! A measurement, not landed: `tile-load store|serve <address>`.

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().json().init();
    let mut said = std::env::args().skip(1);
    let (what, address) = (said.next(), said.next());
    let address = address.as_deref().unwrap_or("0.0.0.0:8080");
    match what.as_deref() {
        Some("store") => foundation_data_api::tile_load::store(address).await,
        Some("serve") => foundation_data_api::tile_load::serve(address).await,
        _ => anyhow::bail!("store or serve"),
    }
}
