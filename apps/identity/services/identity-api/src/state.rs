//! Identity API application state and production adapter composition.

use std::sync::Arc;

use crate::staff_accounts::{StaffAccounts, StaffDirectorySettings};
use anyhow::{bail, Context};
use async_trait::async_trait;
use authorization_application::{
    AssignStaffRole, BootstrapMasterAdmin, BootstrapMasterAdminInput, BootstrapMasterAdminOutcome,
    EvaluateAccess, LinkStaffExternalAccount,
};
use authorization_infrastructure::{
    PgEffectiveRoleReader, PgExternalAccountLinkUnitOfWork, PgIdentityBootstrapUnitOfWork,
    PgRoleGrantUnitOfWork,
};
use service_identity_application::ports::ServiceCredentialVerifier;
use service_identity_application::AuthorizeServiceCall;
use service_identity_infrastructure::{
    PgServicePrincipalCapabilityReader, TracingIdentityAuditSink, ZitadelMachineTokenVerifier,
};
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use staff_identity_application::{RevokeStaffSession, VerifyStaffSession};
use staff_identity_infrastructure::{
    PgStaffRepository, PgStaffSessionUnitOfWork, ZitadelOidcVerifier,
};
use subtle::ConstantTimeEq;

/// Readiness boundary used by production and explicit test states.
#[async_trait]
pub trait ReadinessProbe: Send + Sync {
    /// Returns whether the Identity database can answer a minimal query.
    async fn database_ready(&self) -> bool;

    /// Returns whether the issuer's discovery document can be read from where this process runs.
    ///
    /// Every staff and service token is verified against the issuer's keys, so an issuer this
    /// process cannot reach fails every authorization while the database is fine. That happened:
    /// recreating identity-api left its loopback sidecar in the old network namespace, `/readyz`
    /// kept answering 200, and every staff call became a 500 (2026-09-30).
    async fn issuer_ready(&self) -> bool {
        true
    }
}

/// The one caller that reads the record of staff rights: the platform's audit chain, by the secret both hold.
pub struct AuditReader(String);

impl AuditReader {
    /// The reader who sends `secret`.
    ///
    /// # Errors
    /// The secret is too short to be one.
    pub fn new(secret: String) -> anyhow::Result<Self> {
        if secret.len() < 32 {
            bail!("IDENTITY_AUDIT_READER must be at least 32 characters");
        }
        Ok(Self(secret))
    }

    pub(crate) fn admits(&self, sent: &str) -> bool {
        self.0.as_bytes().ct_eq(sent.as_bytes()).into()
    }
}

/// The use cases that change what a staff member holds: rights, data roles and external-account links.
pub struct StaffAdministration {
    /// Grants a role to a staff member.
    pub assign_staff_role: Arc<AssignStaffRole>,
    /// Links or unlinks a source's account to a staff member.
    pub link_external_account: Arc<LinkStaffExternalAccount>,
    /// Lets staff in and out and gives them their rights.
    pub staff_accounts: Arc<StaffAccounts>,
    /// Who reads the record of it.
    pub audit_reader: AuditReader,
}

/// Immutable application composition shared by all Identity routes.
pub struct AppState {
    pub(crate) verify_staff_session: Arc<VerifyStaffSession>,
    pub(crate) revoke_staff_session: Arc<RevokeStaffSession>,
    pub(crate) assign_staff_role: Arc<AssignStaffRole>,
    pub(crate) link_external_account: Arc<LinkStaffExternalAccount>,
    pub(crate) staff_accounts: Arc<StaffAccounts>,
    pub(crate) audit_reader: AuditReader,
    pub(crate) evaluate_access: EvaluateAccess,
    pub(crate) service_credential_verifier: Arc<dyn ServiceCredentialVerifier>,
    pub(crate) authorize_service_call: Arc<AuthorizeServiceCall>,
    readiness_probe: Arc<dyn ReadinessProbe>,
    verifier_configuration_valid: bool,
}

impl AppState {
    /// Creates state from explicit use cases and ports.
    #[must_use]
    pub fn new(
        verify_staff_session: Arc<VerifyStaffSession>,
        revoke_staff_session: Arc<RevokeStaffSession>,
        staff_administration: StaffAdministration,
        evaluate_access: EvaluateAccess,
        service_credential_verifier: Arc<dyn ServiceCredentialVerifier>,
        authorize_service_call: Arc<AuthorizeServiceCall>,
        readiness_probe: Arc<dyn ReadinessProbe>,
    ) -> Self {
        Self {
            verify_staff_session,
            revoke_staff_session,
            assign_staff_role: staff_administration.assign_staff_role,
            link_external_account: staff_administration.link_external_account,
            staff_accounts: staff_administration.staff_accounts,
            audit_reader: staff_administration.audit_reader,
            evaluate_access,
            service_credential_verifier,
            authorize_service_call,
            readiness_probe,
            verifier_configuration_valid: true,
        }
    }

    /// Composes final Task 3 use cases with Task 4A production adapters.
    ///
    /// # Errors
    /// Returns an error when the database URL is invalid or configured administrator bootstrap
    /// cannot complete.
    pub async fn production(config: ProductionConfig) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
            // The platform instance's one connection budget (foundation-platform aws-platform.contract.json
            // database.connection_budget.clients.staff_identity_api).
            .max_connections(4)
            .connect_lazy(&config.database_url)
            .context("IDENTITY_DATABASE_URL is invalid")?;

        if let Some(bootstrap) = config.bootstrap_admin {
            let use_case = BootstrapMasterAdmin::new(Arc::new(PgIdentityBootstrapUnitOfWork::new(
                pool.clone(),
            )));
            match use_case
                .execute(BootstrapMasterAdminInput {
                    zitadel_subject: bootstrap.zitadel_subject,
                    email: bootstrap.email,
                    display_name: bootstrap.display_name,
                })
                .await
                .context("Identity administrator bootstrap failed")?
            {
                BootstrapMasterAdminOutcome::AlreadyPresent => {
                    tracing::info!("Identity administrator bootstrap already satisfied");
                }
                BootstrapMasterAdminOutcome::Created { .. } => {
                    tracing::info!("Identity administrator bootstrap completed");
                }
            }
        }

        let session_uow = Arc::new(PgStaffSessionUnitOfWork::new(pool.clone()));
        let verify_staff_session = Arc::new(VerifyStaffSession::new(
            Arc::new(PgStaffRepository::new(pool.clone())),
            session_uow.clone(),
            Arc::new(PgEffectiveRoleReader::new(pool.clone())),
            Arc::new(ZitadelOidcVerifier::new(
                &config.zitadel_issuer_url,
                &config.audience,
            )),
        ));
        let revoke_staff_session = Arc::new(RevokeStaffSession::new(session_uow));
        let assign_staff_role = Arc::new(AssignStaffRole::new(Arc::new(
            PgRoleGrantUnitOfWork::new(pool.clone()),
        )));
        let link_external_account = Arc::new(LinkStaffExternalAccount::new(Arc::new(
            PgExternalAccountLinkUnitOfWork::new(pool.clone()),
        )));
        let staff_accounts = Arc::new(StaffAccounts::new(
            &config.zitadel_internal_url,
            &config.zitadel_issuer_url,
            &config.audience,
            config.staff_directory,
            pool.clone(),
        )?);
        tokio::spawn(Arc::clone(&staff_accounts).look_daily());
        let service_reader = Arc::new(PgServicePrincipalCapabilityReader::new(pool.clone()));
        let service_credential_verifier = Arc::new(ZitadelMachineTokenVerifier::new(
            &config.zitadel_issuer_url,
            &config.audience,
            service_reader,
        ));
        let authorize_service_call = Arc::new(AuthorizeServiceCall::new(Arc::new(
            TracingIdentityAuditSink,
        )));

        Ok(Self::new(
            verify_staff_session,
            revoke_staff_session,
            StaffAdministration {
                assign_staff_role,
                link_external_account,
                staff_accounts,
                audit_reader: config.audit_reader,
            },
            EvaluateAccess::new(),
            service_credential_verifier,
            authorize_service_call,
            Arc::new(PgReadinessProbe {
                pool,
                discovery_url: format!(
                    "{}/.well-known/openid-configuration",
                    config.zitadel_issuer_url.trim_end_matches('/')
                ),
                http: reqwest::Client::builder()
                    .timeout(std::time::Duration::from_secs(2))
                    .build()
                    .context("readiness HTTP client")?,
                issuer_reachable: std::sync::atomic::AtomicBool::new(true),
            }),
        ))
    }

    pub(crate) async fn readiness(&self) -> Readiness {
        let (database, issuer) = tokio::join!(
            self.readiness_probe.database_ready(),
            self.readiness_probe.issuer_ready()
        );
        Readiness {
            database,
            issuer,
            verifier_configuration_valid: self.verifier_configuration_valid,
        }
    }
}

pub(crate) struct Readiness {
    pub(crate) database: bool,
    pub(crate) issuer: bool,
    pub(crate) verifier_configuration_valid: bool,
}

impl Readiness {
    /// Whether this process can serve at all: its database and its verifier configuration.
    ///
    /// The issuer is deliberately not part of it. An issuer outage would otherwise mark every
    /// identity-api unhealthy and hold back whatever waits on it — the compose smoke showed exactly
    /// that cascade. An unreachable issuer is reported as `degraded` instead, and the runtime entry
    /// point refuses to call a (re)start done while identity-api cannot reach it.
    pub(crate) const fn is_ready(&self) -> bool {
        self.database && self.verifier_configuration_valid
    }

    pub(crate) const fn is_degraded(&self) -> bool {
        self.is_ready() && !self.issuer
    }
}

struct PgReadinessProbe {
    pool: PgPool,
    discovery_url: String,
    http: reqwest::Client,
    /// The last issuer outcome, so a change is logged once with its reason instead of every probe.
    issuer_reachable: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl ReadinessProbe for PgReadinessProbe {
    async fn database_ready(&self) -> bool {
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(&self.pool)
            .await
            .is_ok()
    }

    async fn issuer_ready(&self) -> bool {
        let outcome = match self.http.get(&self.discovery_url).send().await {
            Ok(response) if response.status().is_success() => Ok(()),
            Ok(response) => Err(format!("HTTP {}", response.status())),
            Err(error) => Err(identity_shared_kernel::errors::with_causes(&error)),
        };
        let reachable = outcome.is_ok();
        let was = self
            .issuer_reachable
            .swap(reachable, std::sync::atomic::Ordering::Relaxed);
        match outcome {
            // Every staff and service token check fails while this lasts, though readiness only
            // says `degraded` (an issuer outage must not cascade into everything waiting on us).
            Err(cause) if was => tracing::error!(
                discovery_url = %self.discovery_url, %cause, "identity issuer unreachable"
            ),
            Ok(()) if !was => {
                tracing::info!(discovery_url = %self.discovery_url, "identity issuer reachable again");
            }
            _ => {}
        }
        reachable
    }
}

/// Validated production configuration for Identity API wiring.
pub struct ProductionConfig {
    database_url: String,
    zitadel_issuer_url: String,
    audience: String,
    zitadel_internal_url: String,
    staff_directory: StaffDirectorySettings,
    audit_reader: AuditReader,
    bootstrap_admin: Option<BootstrapAdminConfig>,
}

impl ProductionConfig {
    /// Loads required production wiring and optional all-or-none administrator bootstrap data.
    ///
    /// # Errors
    /// Returns an error when required values are absent or the bootstrap tuple is incomplete.
    pub fn from_env() -> anyhow::Result<Self> {
        Self::from_lookup(crate::environment::lookup)
    }

    fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let database_url =
            required_value("IDENTITY_DATABASE_URL", lookup("IDENTITY_DATABASE_URL"))?;
        let zitadel_issuer_url = issuer_url(&required_value(
            "IDENTITY_ZITADEL_ISSUER_URL",
            lookup("IDENTITY_ZITADEL_ISSUER_URL"),
        )?)?;
        let audience = required_value("IDENTITY_API_AUDIENCE", lookup("IDENTITY_API_AUDIENCE"))?;
        let zitadel_internal_url = required_value(
            "IDENTITY_ZITADEL_INTERNAL_URL",
            lookup("IDENTITY_ZITADEL_INTERNAL_URL"),
        )?;
        let staff_directory = required_value(
            "IDENTITY_STAFF_DIRECTORY",
            lookup("IDENTITY_STAFF_DIRECTORY"),
        )?;
        // Its cause could quote the token, so it is not kept.
        let staff_directory = serde_json::from_str(&staff_directory)
            .map_err(|_| anyhow::anyhow!("IDENTITY_STAFF_DIRECTORY is invalid"))?;
        let audit_reader = AuditReader::new(required_value(
            "IDENTITY_AUDIT_READER",
            lookup("IDENTITY_AUDIT_READER"),
        )?)?;
        let bootstrap_admin = bootstrap_from_lookup(&lookup)?;
        Ok(Self {
            database_url,
            zitadel_issuer_url,
            audience,
            zitadel_internal_url,
            staff_directory,
            audit_reader,
            bootstrap_admin,
        })
    }
}

struct BootstrapAdminConfig {
    zitadel_subject: String,
    email: String,
    display_name: String,
}

fn required_value(name: &'static str, value: Option<String>) -> anyhow::Result<String> {
    let value = value.with_context(|| format!("{name} is required"))?;
    if value.trim().is_empty() {
        bail!("{name} must not be blank");
    }
    Ok(value)
}

fn issuer_url(value: &str) -> anyhow::Result<String> {
    let parsed = reqwest::Url::parse(value).context("IDENTITY_ZITADEL_ISSUER_URL is invalid")?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.has_host()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        bail!("IDENTITY_ZITADEL_ISSUER_URL must use HTTP or HTTPS");
    }
    Ok(parsed.as_str().trim_end_matches('/').to_owned())
}

fn bootstrap_from_lookup(
    lookup: &impl Fn(&str) -> Option<String>,
) -> anyhow::Result<Option<BootstrapAdminConfig>> {
    let subject = lookup("IDENTITY_BOOTSTRAP_ADMIN_ZITADEL_SUBJECT");
    let email = lookup("IDENTITY_BOOTSTRAP_ADMIN_EMAIL");
    let display_name = lookup("IDENTITY_BOOTSTRAP_ADMIN_DISPLAY_NAME");
    match (subject, email, display_name) {
        (None, None, None) => Ok(None),
        (Some(zitadel_subject), Some(email), Some(display_name))
            if !zitadel_subject.trim().is_empty()
                && !email.trim().is_empty()
                && !display_name.trim().is_empty() =>
        {
            Ok(Some(BootstrapAdminConfig {
                zitadel_subject,
                email,
                display_name,
            }))
        }
        _ => bail!(
            "Identity bootstrap requires subject, email, and display name together with non-blank values"
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{AuditReader, ProductionConfig};

    const STAFF_DIRECTORY: &str = r#"{"token": "synthetic", "user": "1", "organization": "2",
        "access_project": "3", "access_role": "staff", "login_pages": "4"}"#;
    const AUDIT_READER: &str = "synthetic-audit-reader-of-the-tests";

    #[test]
    fn the_audit_reader_is_who_sends_the_whole_secret() -> anyhow::Result<()> {
        assert!(AuditReader::new("short".to_owned()).is_err());
        let reader = AuditReader::new(AUDIT_READER.to_owned())?;
        assert!(reader.admits(AUDIT_READER));
        for sent in ["", "synthetic", "synthetic-audit-reader-of-the-testS"] {
            assert!(!reader.admits(sent), "{sent}");
        }
        Ok(())
    }

    #[test]
    fn production_config_requires_final_identity_wiring_names() {
        let values = HashMap::from([
            ("IDENTITY_DATABASE_URL", "postgres://identity-secret"),
            (
                "IDENTITY_ZITADEL_ISSUER_URL",
                "https://identity.example.test",
            ),
        ]);

        let error = ProductionConfig::from_lookup(|name| values.get(name).map(ToString::to_string))
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();

        assert!(error.contains("IDENTITY_API_AUDIENCE"));
        assert!(!error.contains("identity-secret"));
    }

    #[test]
    fn a_staff_directory_that_is_not_whole_is_refused_without_its_token() {
        let values = HashMap::from([
            ("IDENTITY_DATABASE_URL", "postgres://identity-secret"),
            (
                "IDENTITY_ZITADEL_ISSUER_URL",
                "https://identity.example.test",
            ),
            ("IDENTITY_API_AUDIENCE", "identity-api"),
            (
                "IDENTITY_ZITADEL_INTERNAL_URL",
                "http://identity.invalid:8080",
            ),
            (
                "IDENTITY_STAFF_DIRECTORY",
                r#"{"token": "synthetic-token"}"#,
            ),
        ]);
        let error = ProductionConfig::from_lookup(|name| values.get(name).map(ToString::to_string))
            .err()
            .map(|error| format!("{error:?}"))
            .unwrap_or_default();
        assert!(error.contains("IDENTITY_STAFF_DIRECTORY"), "{error}");
        assert!(!error.contains("synthetic-token"));
    }

    #[test]
    fn production_config_accepts_absent_or_complete_bootstrap_but_rejects_partial() {
        let base = HashMap::from([
            ("IDENTITY_DATABASE_URL", "postgres://identity-secret"),
            (
                "IDENTITY_ZITADEL_ISSUER_URL",
                "https://identity.example.test",
            ),
            ("IDENTITY_API_AUDIENCE", "identity-api"),
            (
                "IDENTITY_ZITADEL_INTERNAL_URL",
                "http://identity.invalid:8080",
            ),
            ("IDENTITY_STAFF_DIRECTORY", STAFF_DIRECTORY),
            ("IDENTITY_AUDIT_READER", AUDIT_READER),
        ]);
        let without_bootstrap =
            ProductionConfig::from_lookup(|name| base.get(name).map(ToString::to_string));
        assert!(without_bootstrap.is_ok());

        let mut partial = base.clone();
        partial.insert("IDENTITY_BOOTSTRAP_ADMIN_ZITADEL_SUBJECT", "admin-subject");
        assert!(ProductionConfig::from_lookup(|name| {
            partial.get(name).map(ToString::to_string)
        })
        .is_err());

        let mut complete = partial;
        complete.insert("IDENTITY_BOOTSTRAP_ADMIN_EMAIL", "admin@example.test");
        complete.insert("IDENTITY_BOOTSTRAP_ADMIN_DISPLAY_NAME", "Admin");
        let configured =
            ProductionConfig::from_lookup(|name| complete.get(name).map(ToString::to_string));
        assert!(configured.is_ok());
    }

    #[test]
    fn production_config_accepts_only_well_formed_http_or_https_issuer_urls() {
        for issuer in [
            "not a URL",
            "ftp://identity.example.test",
            "file:///tmp/issuer",
            "https://",
            "https://identity.example.test/?tenant=a",
            "https://identity.example.test/#fragment",
        ] {
            let values = HashMap::from([
                ("IDENTITY_DATABASE_URL", "postgres://identity-secret"),
                ("IDENTITY_ZITADEL_ISSUER_URL", issuer),
                ("IDENTITY_API_AUDIENCE", "identity-api"),
                (
                    "IDENTITY_ZITADEL_INTERNAL_URL",
                    "http://identity.invalid:8080",
                ),
                ("IDENTITY_STAFF_DIRECTORY", STAFF_DIRECTORY),
                ("IDENTITY_AUDIT_READER", AUDIT_READER),
            ]);

            assert!(
                ProductionConfig::from_lookup(|name| { values.get(name).map(ToString::to_string) })
                    .is_err(),
                "accepted issuer {issuer}"
            );
        }

        for issuer in [
            "http://identity.example.test",
            "https://identity.example.test/tenant/",
        ] {
            let values = HashMap::from([
                ("IDENTITY_DATABASE_URL", "postgres://identity-secret"),
                ("IDENTITY_ZITADEL_ISSUER_URL", issuer),
                ("IDENTITY_API_AUDIENCE", "identity-api"),
                (
                    "IDENTITY_ZITADEL_INTERNAL_URL",
                    "http://identity.invalid:8080",
                ),
                ("IDENTITY_STAFF_DIRECTORY", STAFF_DIRECTORY),
                ("IDENTITY_AUDIT_READER", AUDIT_READER),
            ]);

            assert!(
                ProductionConfig::from_lookup(|name| { values.get(name).map(ToString::to_string) })
                    .is_ok(),
                "rejected issuer {issuer}"
            );
        }
    }
}
