//! An office's invite code: its representative's consent to whoever joins by it.

use chrono::{DateTime, Duration, Utc};
use foundation_shared_kernel::{MemberId, OrganizationId};
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use super::http::Invite;
use crate::{audit, Queries};

/// The letters of a code: Crockford's base32, no I, L, O or U to misread.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// A new code: 40 random bits as eight letters.
fn new_code() -> String {
    let random = Uuid::new_v4();
    // A v4 UUID's first five bytes are all random.
    let bits = random.as_bytes()[..5]
        .iter()
        .fold(0u64, |bits, byte| (bits << 8) | u64::from(*byte));
    (0..8)
        .rev()
        .map(|place| char::from(LETTERS[usize::try_from((bits >> (place * 5)) & 31).unwrap_or(0)]))
        .collect()
}

/// `typed` as it is kept, when it can be a code: case, spaces and dashes aside, and I, L and O read as 1, 1 and 0.
fn code(typed: &str) -> Option<String> {
    let code: String = typed
        .chars()
        .filter(|letter| !letter.is_whitespace() && *letter != '-')
        .map(|letter| match letter.to_ascii_uppercase() {
            'I' | 'L' => '1',
            'O' => '0',
            other => other,
        })
        .collect();
    (code.len() == 8 && code.bytes().all(|byte| LETTERS.contains(&byte))).then_some(code)
}

/// Whether the code `i` still lets anyone in: within its days (`$2`), and made since the office last let someone go, who
/// may know the one before.
const GOOD: &str = "(i.recorded_at > now() - make_interval(days => $2) AND NOT EXISTS ( \
    SELECT FROM member.membership_version v \
    WHERE v.organization_id = i.organization_id AND v.ended_reason = 'removed' AND v.recorded_at >= i.recorded_at))";

/// The office a code invites to.
#[derive(Clone, Debug, sqlx::FromRow)]
pub(super) struct Office {
    pub organization_id: OrganizationId,
    pub sigungu_code: Option<String>,
    pub registration_number: String,
    pub name: Option<String>,
}

impl Queries {
    /// The office whose current code `typed` is, while it is good.
    pub(super) async fn invited_to(
        &self,
        reads: &mut PgConnection,
        typed: &str,
    ) -> sqlx::Result<Option<Office>> {
        let Some(code) = code(typed) else {
            return Ok(None);
        };
        sqlx::query_as(&format!(
            "SELECT s.organization_id, s.sigungu_code, s.registration_number, s.name \
             FROM member.invite i JOIN member.organization_standing s USING (organization_id) \
             WHERE i.code = $1 AND {GOOD} \
               AND i.version = (SELECT max(version) FROM member.invite WHERE organization_id = i.organization_id)"
        ))
        .bind(code)
        .bind(self.invite_days)
        .fetch_optional(&mut *reads)
        .await
    }

    /// The current code of `organization_id`, whose representative `member_id` is; a new one when `remake`, or when it has
    /// none that is good, which ends the one before.
    pub(super) async fn invite(
        &self,
        tx: &mut PgConnection,
        organization_id: OrganizationId,
        member_id: MemberId,
        remake: bool,
    ) -> sqlx::Result<Invite> {
        // Two remakes at once: the second waits, and makes the version after the first's.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
            .bind(organization_id)
            .execute(&mut *tx)
            .await?;
        let held: Option<(i32, String, DateTime<Utc>, bool)> = sqlx::query_as(&format!(
            "SELECT i.version, i.code, i.recorded_at, {GOOD} \
             FROM member.invite i WHERE i.organization_id = $1 ORDER BY i.version DESC LIMIT 1"
        ))
        .bind(organization_id)
        .bind(self.invite_days)
        .fetch_optional(&mut *tx)
        .await?;
        let (code, made_at) = match held {
            Some((_, code, made_at, true)) if !remake => (code, made_at),
            held => {
                let version = held.map_or(1, |(version, ..)| version + 1);
                let code = new_code();
                let made_at = sqlx::query_scalar(
                    "INSERT INTO member.invite (organization_id, version, code, made_by) \
                     VALUES ($1, $2, $3, $4) RETURNING recorded_at",
                )
                .bind(organization_id)
                .bind(version)
                .bind(&code)
                .bind(member_id)
                .fetch_one(&mut *tx)
                .await?;
                audit(
                    tx,
                    "organization.invite_made",
                    &format!("member:{member_id}"),
                    &organization_id.to_string(),
                    &json!({ "version": version }),
                )
                .await?;
                (code, made_at)
            }
        };
        Ok(Invite {
            code,
            made_at,
            expires_at: made_at + Duration::days(i64::from(self.invite_days)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{code, new_code};

    #[test]
    fn a_code_is_eight_unmistakable_letters_read_however_typed() {
        for _ in 0..100 {
            let made = new_code();
            assert_eq!(code(&made).as_deref(), Some(made.as_str()));
        }
        assert_eq!(code("k7qm-2xrd").as_deref(), Some("K7QM2XRD"));
        assert_eq!(code(" K7QM 2XRD ").as_deref(), Some("K7QM2XRD"));
        assert_eq!(code("ILO00000").as_deref(), Some("11000000"));
        assert_eq!(code("K7QM2XR"), None);
        assert_eq!(code("K7QM2XRU"), None);
        assert_eq!(code("K7QM2XRDX"), None);
    }
}
