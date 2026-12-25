//! PostgreSQL authorization adapters.

mod effective_role_reader;
mod external_account_link_uow;
mod identity_bootstrap_uow;
mod role_grant_uow;

/// Records a data role given, in the transaction that gives it: the role's own row goes when the role is taken, this
/// one stays.
async fn record_role_given(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    grant: &authorization_domain::RoleGrant,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO identity.audit_event
             (event_id, occurred_at, action, operation, actor_kind, actor_staff_id, object_type, object_id,
              after, result, change_id)
         VALUES ($1, $2, 'staff.data_role_given', 'create', 'staff', $3, 'staff_data_role', $4,
                 jsonb_build_object('role', $5::text), 'succeeded', $1)",
    )
    .bind(uuid::Uuid::now_v7())
    .bind(grant.granted_at)
    .bind(grant.granted_by.as_uuid())
    .bind(grant.staff_id.as_uuid().to_string())
    .bind(grant.role_code.as_str())
    .execute(&mut **transaction)
    .await
    .map(drop)
}

fn is_unique_constraint_violation(error: &sqlx::Error, constraint: &str) -> bool {
    let sqlx::Error::Database(database_error) = error else {
        return false;
    };
    database_error.code().as_deref() == Some("23505")
        && database_error.constraint() == Some(constraint)
}

fn is_foreign_key_constraint_violation(error: &sqlx::Error, constraint: &str) -> bool {
    let sqlx::Error::Database(database_error) = error else {
        return false;
    };
    database_error.code().as_deref() == Some("23503")
        && database_error.constraint() == Some(constraint)
}

pub use effective_role_reader::PgEffectiveRoleReader;
pub use external_account_link_uow::PgExternalAccountLinkUnitOfWork;
pub use identity_bootstrap_uow::PgIdentityBootstrapUnitOfWork;
pub use role_grant_uow::PgRoleGrantUnitOfWork;

#[cfg(test)]
pub(super) fn test_database_error(code: &'static str, constraint: &'static str) -> sqlx::Error {
    use std::borrow::Cow;
    use std::error::Error;
    use std::fmt::{Display, Formatter};

    use sqlx::error::{DatabaseError, ErrorKind};

    #[derive(Debug)]
    struct TestDatabaseError {
        code: &'static str,
        constraint: &'static str,
    }

    impl Display for TestDatabaseError {
        fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("test database error")
        }
    }

    impl Error for TestDatabaseError {}

    impl DatabaseError for TestDatabaseError {
        fn message(&self) -> &'static str {
            "test database error"
        }

        fn code(&self) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self.code))
        }

        fn as_error(&self) -> &(dyn Error + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn Error + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn Error + Send + Sync + 'static> {
            self
        }

        fn constraint(&self) -> Option<&str> {
            Some(self.constraint)
        }

        fn kind(&self) -> ErrorKind {
            if self.code == "23505" {
                ErrorKind::UniqueViolation
            } else {
                ErrorKind::Other
            }
        }
    }

    sqlx::Error::Database(Box::new(TestDatabaseError { code, constraint }))
}
