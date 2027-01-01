//! The staff console's own server: the data catalog, the audit record, the map edits, the lineage reviews, the lanes
//! and the staff's own accounts. Every route asks for a role; it listens on its task's loopback, where the console is.

use std::{sync::Arc, time::Duration};

use anyhow::anyhow;
use foundation_identity_token::IdentityTokenVerifier;
use foundation_outbox::R2ObjectStorage;
use foundation_shared_kernel::{
    panics::in_background,
    settings::{names, non_blank},
};
use service_shell::{audit::InTheLog, Identities};
use sqlx::PgPool;
use stewardship_infrastructure::PgLineageStewardshipStore;

mod map_edit_http_store;
mod release;
mod roles;
mod routes;
mod staff_accounts;
mod state;

pub use routes::{
    catalog_openapi_document, data_catalog_openapi_document, lineage_review_openapi_document,
    staff_accounts_openapi_document,
};
pub use staff_accounts::StaffAccountsSettings;
pub use state::DATA_STATUS_SQL;

/// Every migration this binary was built with, embedded at compile time, for `foundation-migrate` to apply.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// What this service says of itself: whom it calls.
pub(crate) const SERVICE: &str = include_str!("../service.json");

/// Where the service listens: the server's own setting, and all its health check reads.
#[derive(clap::Args)]
pub struct Listen {
    /// The address and port.
    #[arg(long = "listen", env = names::API_BIND_ADDR, value_parser = non_blank, default_value = "127.0.0.1:8080")]
    pub listen: String,
}

/// The service's settings.
#[derive(clap::Args)]
pub struct StaffApiSettings {
    /// Where it listens.
    #[command(flatten)]
    pub at: Listen,
    /// The `foundation` database, as the staff service's role.
    #[arg(long = "database-url", env = "DATABASE_URL", hide_env_values = true, value_parser = non_blank)]
    pub database_url: String,
    /// The pool's most connections; the task sets it from the platform's one connection budget
    /// (aws-platform.contract.json `database.connection_budget.clients.staff_foundation_api`).
    #[arg(long = "db-max-connections", env = names::DB_MAX_CONNECTIONS, value_parser = clap::value_parser!(u32).range(1..), default_value = "8")]
    pub db_max_connections: u32,
    /// The issuer of staff's sign-in tokens.
    #[arg(long = "oidc-issuer", env = "ZITADEL_ISSUER_URL", value_parser = non_blank)]
    pub oidc_issuer: String,
    /// The audience of staff's tokens.
    #[arg(long = "staff-audience", env = names::ZITADEL_AUDIENCE, value_parser = non_blank)]
    pub staff_audience: String,
    /// Where the map edits are kept; without it and its token every edit is refused.
    #[arg(long = "map-edit-gateway", env = names::MAP_EDIT_GATEWAY_BASE_URL, value_parser = non_blank, requires = "map_edit_write_token")]
    pub map_edit_gateway: Option<String>,
    /// The token this service writes edits with.
    #[arg(long = "map-edit-write-token", env = names::MAP_EDIT_WRITE_TOKEN, hide_env_values = true, value_parser = non_blank, requires = "map_edit_gateway")]
    pub map_edit_write_token: Option<String>,
    /// The R2 credential vendor's function name; with the alias, what staff decide is kept in Bronze. Without them every
    /// decision is refused.
    #[arg(long = "storage-vendor", env = "FOUNDATION_PLATFORM_API_STORAGE_VENDOR", value_parser = non_blank, requires = "storage_vendor_alias")]
    pub storage_vendor: Option<String>,
    /// The vendor's alias of this service (`staff.decisions.vend_alias` of the AWS contract).
    #[arg(long = "storage-vendor-alias", env = "FOUNDATION_PLATFORM_API_STORAGE_VENDOR_ALIAS", value_parser = non_blank, requires = "storage_vendor")]
    pub storage_vendor_alias: Option<String>,
    /// The pipeline graph the release ships, when it is not the build tree's.
    #[arg(long = "pipeline-graph", env = names::PIPELINE_GRAPH_REGISTRY_PATH, value_parser = non_blank)]
    pub pipeline_graph: Option<String>,
    /// The job list the release ships, when it is not the build tree's.
    #[arg(long = "scheduled-jobs", env = names::SCHEDULED_JOBS_PATH, value_parser = non_blank)]
    pub scheduled_jobs: Option<String>,
    /// The staff's accounts and the one key to them.
    #[command(flatten)]
    pub staff_accounts: StaffAccountsSettings,
}

/// Serves until the process is asked to stop.
///
/// # Errors
/// A setting is not right, what the release ships does not read, the database does not connect, or the server fails.
pub async fn serve(settings: StaffApiSettings) -> anyhow::Result<()> {
    let release = release::Release::read(
        settings.pipeline_graph.as_deref(),
        settings.scheduled_jobs.as_deref(),
    )?;
    let staff = IdentityTokenVerifier::new(
        &settings.oidc_issuer,
        &settings.staff_audience,
        Duration::from_secs(2),
        Duration::from_secs(5),
    )
    .map_err(|error| anyhow!("the sign-in token issuer: {error}"))?;
    let pool = service_shell::store(&settings.database_url, settings.db_max_connections).await?;
    let staff_accounts = Arc::new(staff_accounts::StaffAccounts::new(
        &settings.staff_accounts,
        &settings.oidc_issuer,
        &settings.staff_audience,
        pool.clone(),
    )?);
    in_background(Arc::clone(&staff_accounts).look_daily());
    let mut state = state::AppState::new(pool.clone(), release, staff_accounts);
    if let Some(reviews) = kept_reviews(&settings, &pool).await {
        state.lineage_stewardship = Arc::new(reviews.clone());
        in_background(async move {
            match reviews.reconcile().await {
                Ok((rows, files)) => {
                    tracing::info!(rows, files, "what staff decided was read from Bronze");
                }
                Err(error) => {
                    tracing::error!(%error, "what staff decided was not read from Bronze");
                }
            }
        });
    }
    if let (Some(gateway), Some(token)) = (settings.map_edit_gateway, settings.map_edit_write_token)
    {
        let store = map_edit_http_store::HttpMapEditStore::new(&gateway, token)?;
        state = state.with_map_edit_store(Arc::new(store));
    }
    let identities = Identities {
        staff_tokens: Some(Arc::new(staff)),
        answers: Some(service_shell::Answers {
            store: pool.clone(),
            seal: None,
        }),
        looks: Some(Arc::new(InTheLog {
            pool,
            source: "dawneer",
            read: "dawneer.staff_read",
            list: "dawneer.staff_list",
        })),
        ..Identities::default()
    };
    service_shell::serve(&settings.at.listen, routes::router(&state, identities)?).await
}

/// The lineage reviews with the place their decisions are kept, or none when the service was given none or the vendor did
/// not answer: the service then starts and refuses every decision.
async fn kept_reviews(
    settings: &StaffApiSettings,
    pool: &PgPool,
) -> Option<PgLineageStewardshipStore> {
    let (vendor, alias) = settings
        .storage_vendor
        .as_ref()
        .zip(settings.storage_vendor_alias.as_ref())?;
    match foundation_storage_keys::lent(vendor, alias, "foundation-api").await {
        Ok(lent) => {
            let kept = R2ObjectStorage::from_provider(
                lent.bucket,
                lent.endpoint,
                lent.keys,
                Duration::from_secs(60),
            );
            Some(PgLineageStewardshipStore::new(
                pool.clone(),
                Some(Arc::new(kept)),
            ))
        }
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "no place to keep a decision");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::{Args as _, Command, FromArgMatches as _};

    use super::StaffApiSettings;

    fn read(given: &[&str]) -> Result<StaffApiSettings, clap::Error> {
        let needed = [
            "foundation-api",
            "--database-url=postgres://localhost/synthetic",
            "--oidc-issuer=https://issuer.example.test",
            "--staff-audience=synthetic",
            "--zitadel-internal-url=http://identity.example.test",
            "--staff-directory={}",
        ];
        let matches = StaffApiSettings::augment_args(Command::new("foundation-api"))
            .try_get_matches_from(needed.iter().chain(given))?;
        StaffApiSettings::from_arg_matches(&matches)
    }

    /// The staff routes are for the console beside them alone: unless the task says otherwise nobody outside reaches them.
    #[test]
    fn it_listens_on_the_loopback_unless_told_otherwise() -> anyhow::Result<()> {
        let listen: std::net::SocketAddr = read(&[])?.at.listen.parse()?;
        assert!(listen.ip().is_loopback());
        Ok(())
    }

    #[test]
    fn the_map_edits_address_and_token_come_together() {
        let gateway = "--map-edit-gateway=https://edits.example.test";
        let token = "--map-edit-write-token=synthetic";
        assert!(read(&[gateway, token]).is_ok());
        assert!(read(&[gateway]).is_err());
        assert!(read(&[token]).is_err());
    }
}
