//! The store of organizations: each made on its first member, read with what the roster or the tax office says now.

use foundation_shared_kernel::OrganizationId;
use sqlx::PgConnection;

use super::Organization;

/// What an [`Organization`] is read of, `s` being its `member.organization_standing`.
pub(crate) const COLUMNS: &str = "s.organization_id, s.kind, s.name, s.sigungu_code, \
    CASE WHEN s.kind = 'brokerage' THEN s.registration_number END AS registration_number, \
    s.corporate_registration_number, \
    (SELECT coalesce(jsonb_agg(jsonb_build_object('registration_number', w.registration_number, \
                                                  'trade_name', w.trade_name, 'standing', w.standing) \
                               ORDER BY w.recorded_at, w.registration_number), '[]') \
       FROM member.workplace_current w WHERE w.organization_id = s.organization_id) AS workplaces, s.standing";

/// The broker office `registration_number` of `sigungu_code`, made when nobody was in it yet.
///
/// # Errors
/// The store cannot be written.
pub async fn office(
    tx: &mut PgConnection,
    sigungu_code: &str,
    registration_number: &str,
) -> sqlx::Result<OrganizationId> {
    sqlx::query(
        "INSERT INTO member.organization (organization_id, kind, sigungu_code, registration_number) \
         VALUES ($1, 'brokerage', $2, $3) ON CONFLICT (kind, sigungu_code, registration_number) DO NOTHING",
    )
    .bind(OrganizationId::now_v7())
    .bind(sigungu_code)
    .bind(registration_number)
    .execute(&mut *tx)
    .await?;
    sqlx::query_scalar(
        "SELECT organization_id FROM member.organization \
         WHERE kind = 'brokerage' AND sigungu_code = $1 AND registration_number = $2",
    )
    .bind(sigungu_code)
    .bind(registration_number)
    .fetch_one(&mut *tx)
    .await
}

/// The business whose workplace `registration_number` is, made when it is nobody's yet. The caller holds the number
/// ([`crate::membership::store::hold_business`]).
///
/// # Errors
/// The store cannot be written.
pub async fn business(
    tx: &mut PgConnection,
    registration_number: &str,
) -> sqlx::Result<OrganizationId> {
    if let Some(organization_id) = of_workplace(tx, registration_number).await? {
        return Ok(organization_id);
    }
    let organization_id = OrganizationId::now_v7();
    sqlx::query("INSERT INTO member.organization (organization_id, kind) VALUES ($1, 'business')")
        .bind(organization_id)
        .execute(&mut *tx)
        .await?;
    add_workplace(tx, organization_id, registration_number).await?;
    Ok(organization_id)
}

/// Adds the workplace `registration_number` to the business `organization_id`, when it is nobody's yet.
///
/// # Errors
/// The store cannot be written.
pub async fn add_workplace(
    tx: &mut PgConnection,
    organization_id: OrganizationId,
    registration_number: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.workplace (registration_number, organization_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(registration_number)
    .bind(organization_id)
    .execute(&mut *tx)
    .await
    .map(|_| ())
}

/// The business whose workplace `registration_number` is.
///
/// # Errors
/// The store cannot be read.
pub async fn of_workplace(
    reads: &mut PgConnection,
    registration_number: &str,
) -> sqlx::Result<Option<OrganizationId>> {
    sqlx::query_scalar(
        "SELECT organization_id FROM member.workplace WHERE registration_number = $1",
    )
    .bind(registration_number)
    .fetch_optional(&mut *reads)
    .await
}

/// The business of the corporation `corporate_registration_number`.
///
/// # Errors
/// The store cannot be read.
pub async fn of_corporation(
    reads: &mut PgConnection,
    corporate_registration_number: &str,
) -> sqlx::Result<Option<OrganizationId>> {
    sqlx::query_scalar(
        "SELECT organization_id FROM member.organization WHERE corporate_registration_number = $1",
    )
    .bind(corporate_registration_number)
    .fetch_optional(&mut *reads)
    .await
}

/// Keeps the corporation's number the tax office confirmed of `organization_id`, when it has none and no other business
/// is that corporation. The caller holds the number.
///
/// # Errors
/// The store cannot be written.
pub async fn incorporate(
    tx: &mut PgConnection,
    organization_id: OrganizationId,
    corporate_registration_number: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE member.organization SET corporate_registration_number = $2 \
         WHERE organization_id = $1 AND corporate_registration_number IS NULL \
           AND NOT EXISTS (SELECT FROM member.organization WHERE corporate_registration_number = $2)",
    )
    .bind(organization_id)
    .bind(corporate_registration_number)
    .execute(&mut *tx)
    .await
    .map(|_| ())
}

/// The organization `organization_id`, as it stands now.
///
/// # Errors
/// The store cannot be read.
pub async fn one(
    reads: &mut PgConnection,
    organization_id: OrganizationId,
) -> sqlx::Result<Option<Organization>> {
    sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM member.organization_standing s WHERE s.organization_id = $1"
    ))
    .bind(organization_id)
    .fetch_optional(&mut *reads)
    .await
}
