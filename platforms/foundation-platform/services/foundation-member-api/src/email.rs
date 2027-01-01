//! A member's e-mail: what they sign in by, and one member's alone (`member.member.sign_in_email`).
//!
//! No verification gives one: it is what its member set (`account`), or what the old Gongzzang held.

use std::sync::Arc;

use async_trait::async_trait;
use foundation_shared_kernel::MemberId;
use sqlx::PgPool;

use crate::{sign_in::Emails, vault::Vault};

/// `written` as an address a mail can go to, trimmed; none when it cannot be one.
pub(crate) fn address(written: &str) -> Option<&str> {
    let written = written.trim();
    let (local, domain) = written.split_once('@')?;
    let plain = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && !part.ends_with('.')
            && !part.contains("..")
            && part
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && !b"@,;:<>()[]\\\"".contains(&byte))
    };
    (written.len() <= 254
        && local.len() <= 64
        && plain(local)
        && plain(domain)
        && domain.contains('.'))
    .then_some(written)
}

/// The member whose e-mail is looked up by `email`, and their sign-in; none when it is no one's.
pub(crate) async fn holder(
    pool: &PgPool,
    email: &[u8],
) -> sqlx::Result<Option<(MemberId, String)>> {
    sqlx::query_as("SELECT member_id, zitadel_sub FROM member.member WHERE sign_in_email = $1")
        .bind(email)
        .fetch_optional(pool)
        .await
}

/// The members' e-mails as the store holds them.
pub struct StoredEmails {
    /// The member store.
    pub pool: PgPool,
    /// What finds an e-mail by its keyed hash.
    pub vault: Arc<dyn Vault>,
}

#[async_trait]
impl Emails for StoredEmails {
    async fn sign_in_of(&self, email: &str) -> anyhow::Result<Option<String>> {
        let Some(email) = address(email) else {
            return Ok(None);
        };
        Ok(holder(&self.pool, &self.vault.lookup(email).await?)
            .await?
            .map(|(_, sub)| sub))
    }
}

/// Whether `error` is that another member holds the e-mail.
pub(crate) fn taken(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::constraint)
        == Some("member_sign_in_email")
}

#[cfg(test)]
mod tests {
    use super::address;

    #[test]
    fn an_address_is_one_a_mail_can_go_to() {
        for good in ["member@example.com", " Member.1+tag@mail.example.co.kr "] {
            assert_eq!(address(good), Some(good.trim()));
        }
        for bad in [
            "",
            "member",
            "@example.com",
            "member@",
            "member@example",
            "a@b@example.com",
            "member@example.com, other@example.com",
            "member <member@example.com>",
            "회원@example.com",
            "member@.example.com",
            "member@example..com",
            "member@example.com\r\nBcc: other@example.com",
        ] {
            assert_eq!(address(bad), None, "{bad:?}");
        }
    }
}
