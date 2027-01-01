//! A member's contact as the store keeps it: each value sealed with the member's own key, and what an e-mail and a phone
//! are found by.

use foundation_shared_kernel::{ContactId, MemberId};
use sqlx::PgConnection;

use crate::vault::{found_by, Vault};
use crate::{NewContact, PersonalReadError};

/// A contact's values, sealed.
pub struct SealedContact {
    member_id: MemberId,
    contact_id: ContactId,
    name: Option<Vec<u8>>,
    email: Option<Vec<u8>>,
    phone: Option<Vec<u8>>,
    email_lookup: Option<Vec<u8>>,
    phone_lookup: Option<Vec<u8>>,
}

impl SealedContact {
    /// `contact`, sealed as the contact `contact_id` of `member_id`; a blank value is none.
    ///
    /// # Errors
    /// The vault cannot seal a value or make what it is found by.
    pub async fn of(
        vault: &dyn Vault,
        member_id: MemberId,
        contact_id: ContactId,
        contact: &NewContact,
    ) -> Result<Self, PersonalReadError> {
        let given = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        // shortcut: a phone with no digit is dropped as no phone, until sign-up answers 422 for a malformed contact.
        let phone = given(&contact.phone).filter(|phone| !found_by(phone).is_empty());
        let email = given(&contact.email);
        let seal = |column: &'static str, value: Option<String>| async move {
            match value {
                Some(value) => vault
                    .seal(member_id, column, contact_id.as_uuid(), &value)
                    .await
                    .map(Some)
                    .map_err(PersonalReadError::Vault),
                None => Ok(None),
            }
        };
        let lookup = |value: Option<String>| async move {
            match value {
                Some(value) => vault
                    .lookup(&value)
                    .await
                    .map(Some)
                    .map_err(PersonalReadError::Vault),
                None => Ok(None),
            }
        };
        Ok(Self {
            member_id,
            contact_id,
            name: seal("name", given(&contact.name)).await?,
            email_lookup: lookup(email.clone()).await?,
            email: seal("email", email).await?,
            phone_lookup: lookup(phone.clone()).await?,
            phone: seal("phone", phone).await?,
        })
    }

    /// Appends it as the contact's version `version`.
    ///
    /// # Errors
    /// The store refuses it.
    pub async fn append(self, tx: &mut PgConnection, version: i32) -> sqlx::Result<()> {
        sqlx::query(
            "INSERT INTO member.contact_version \
                 (contact_id, version, member_id, name, email, phone, email_lookup, phone_lookup) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(self.contact_id)
        .bind(version)
        .bind(self.member_id)
        .bind(self.name)
        .bind(self.email)
        .bind(self.phone)
        .bind(self.email_lookup)
        .bind(self.phone_lookup)
        .execute(tx)
        .await
        .map(|_| ())
    }

    /// Appends the contact's next version: these values, and the newest version's where one is not given.
    ///
    /// # Errors
    /// The store refuses it: another member holds the e-mail (`member_sign_in_email`), say.
    pub async fn change(self, tx: &mut PgConnection) -> sqlx::Result<()> {
        sqlx::query(
            "INSERT INTO member.contact_version \
                 (contact_id, version, member_id, name, email, phone, email_lookup, phone_lookup) \
             SELECT contact_id, version + 1, member_id, coalesce($2, name), coalesce($3, email), coalesce($4, phone), \
                    coalesce($5, email_lookup), coalesce($6, phone_lookup) \
             FROM member.contact WHERE contact_id = $1",
        )
        .bind(self.contact_id)
        .bind(self.name)
        .bind(self.email)
        .bind(self.phone)
        .bind(self.email_lookup)
        .bind(self.phone_lookup)
        .execute(tx)
        .await
        .map(|_| ())
    }
}
