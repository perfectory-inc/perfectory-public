//! The store of organizations: each made on its first member, read with what the roster or the tax office says now.

use sqlx::PgConnection;
use uuid::Uuid;

use super::{Kind, Organization};

/// The organization of `kind` that `registration_number` names (a broker office's, within its `sigungu_code`), made when
/// nobody was in it yet.
///
/// # Errors
/// The store cannot be written.
pub async fn named(
    tx: &mut PgConnection,
    kind: Kind,
    sigungu_code: Option<&str>,
    registration_number: &str,
) -> sqlx::Result<Uuid> {
    sqlx::query(
        "INSERT INTO member.organization (organization_id, kind, sigungu_code, registration_number) \
         VALUES ($1, $2, $3, $4) ON CONFLICT (kind, sigungu_code, registration_number) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(kind)
    .bind(sigungu_code)
    .bind(registration_number)
    .execute(&mut *tx)
    .await?;
    sqlx::query_scalar(
        "SELECT organization_id FROM member.organization \
         WHERE kind = $1 AND sigungu_code IS NOT DISTINCT FROM $2 AND registration_number = $3",
    )
    .bind(kind)
    .bind(sigungu_code)
    .bind(registration_number)
    .fetch_one(&mut *tx)
    .await
}

/// The organization `organization_id`, as it stands now.
///
/// # Errors
/// The store cannot be read.
pub async fn one(
    reads: &mut PgConnection,
    organization_id: Uuid,
) -> sqlx::Result<Option<Organization>> {
    sqlx::query_as(
        "SELECT organization_id, kind, name, sigungu_code, registration_number, standing \
         FROM member.organization_standing WHERE organization_id = $1",
    )
    .bind(organization_id)
    .fetch_optional(&mut *reads)
    .await
}
