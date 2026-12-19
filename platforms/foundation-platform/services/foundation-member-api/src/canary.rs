//! The canary member: one synthetic member whose contact the monthly restore check opens with its key.
//!
//! Its id is the store's `member.canary_id()` (and the contract's `member_api.canary.member_id`); the service makes it
//! at its start, sealed like anyone's, and every read over many members and the erasure leave it out.

use anyhow::{ensure, Context};
use foundation_shared_kernel::settings::non_blank;
use sqlx::{postgres::PgPoolOptions, PgPool};
use uuid::Uuid;

use crate::vault::{KmsVault, Vault};

/// What the canary's sign-in subject is: no token's, as Zitadel's subjects are numbers.
pub const SUBJECT: &str = "canary:restore-check";
/// The canary's synthetic contact: what a restored copy must open to.
pub const CONTACT: [(&str, &str); 3] = [
    ("name", "카나리 회원"),
    ("email", "canary@example.com"),
    ("phone", "010-0000-0000"),
];

/// The canary's id, the store's.
///
/// # Errors
/// The store refuses the read.
pub async fn id(pool: &PgPool) -> sqlx::Result<Uuid> {
    sqlx::query_scalar("SELECT member.canary_id()")
        .fetch_one(pool)
        .await
}

/// Makes the canary member, its contact sealed with its own key, unless it is there.
///
/// # Errors
/// The store or the vault refuses.
pub async fn make(pool: &PgPool, vault: &dyn Vault) -> anyhow::Result<()> {
    let member_id = id(pool).await?;
    let mut tx = pool.begin().await?;
    let made = sqlx::query(
        "INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(member_id)
    .bind(SUBJECT)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if made == 0 {
        return Ok(());
    }
    let contact_id = Uuid::now_v7();
    let mut sealed = Vec::with_capacity(CONTACT.len());
    for (column, value) in CONTACT {
        sealed.push(vault.seal(member_id, column, contact_id, value).await?);
    }
    let [name, email, phone] = <[Vec<u8>; 3]>::try_from(sealed)
        .map_err(|_| anyhow::anyhow!("the canary's contact is three values"))?;
    sqlx::query(
        "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone, phone_lookup) \
         VALUES ($1, 1, $2, $3, $4, $5, $6)",
    )
    .bind(contact_id)
    .bind(member_id)
    .bind(name)
    .bind(email)
    .bind(phone)
    .bind(vault.lookup(CONTACT[2].1).await?)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO member.member_version (member_id, version, kind, contact_id) VALUES ($1, 1, 'person', $2)",
    )
    .bind(member_id)
    .bind(contact_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Opens the canary's contact as `member.canary_contact()` answers it and holds it to [`CONTACT`].
///
/// # Errors
/// There is no canary, its key is gone, or a value opens to something else.
pub async fn check(pool: &PgPool, vault: &dyn Vault) -> anyhow::Result<()> {
    type Row = (
        Uuid,
        Uuid,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<Vec<u8>>,
    );
    let (member_id, contact_id, name, email, phone): Row = sqlx::query_as(
        "SELECT member_id, contact_id, name, email, phone FROM member.canary_contact()",
    )
    .fetch_optional(pool)
    .await?
    .context("the store has no canary member")?;
    for ((column, want), sealed) in CONTACT.into_iter().zip([name, email, phone]) {
        let sealed = sealed.with_context(|| format!("the canary has no {column}"))?;
        let opened = vault.open(member_id, column, contact_id, &sealed).await?;
        ensure!(
            opened == want,
            "the canary's {column} opened to another value"
        );
    }
    Ok(())
}

/// `check-canary`'s settings: the database to check (a restored copy) and the keys.
#[derive(Debug, clap::Args)]
pub struct CheckSettings {
    /// The `foundation` database, as a login that may run `member.canary_contact()`.
    #[arg(long = "database-url", env = foundation_shared_kernel::settings::names::MEMBER_API_DATABASE_URL, value_parser = non_blank)]
    pub database_url: String,
    /// The KMS key that wraps the members' data keys.
    #[arg(long = "contact-key", env = foundation_shared_kernel::settings::names::MEMBER_API_CONTACT_KEY, value_parser = non_blank)]
    pub contact_key: String,
    /// The KMS HMAC key (the vault holds it; the check makes no HMAC).
    #[arg(long = "lookup-key", env = foundation_shared_kernel::settings::names::MEMBER_API_LOOKUP_KEY, value_parser = non_blank)]
    pub lookup_key: String,
    /// The members' data keys (`s3://<bucket>/<prefix>/`).
    #[arg(long = "contact-keys", env = foundation_shared_kernel::settings::names::MEMBER_API_CONTACT_KEYS, value_parser = non_blank)]
    pub contact_keys: String,
}

/// Runs `check-canary`.
///
/// # Errors
/// The store does not connect, or [`check`] fails.
pub async fn run_check(settings: &CheckSettings) -> anyhow::Result<()> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&settings.database_url)
        .await
        .context("the database to check does not connect")?;
    let vault = KmsVault::new(
        settings.contact_key.clone(),
        settings.lookup_key.clone(),
        &settings.contact_keys,
    )
    .await?;
    check(&pool, &vault).await
}
