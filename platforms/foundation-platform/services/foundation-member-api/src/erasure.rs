//! A member's leaving and the erasure of what they left (config/privacy-retention.contract.json).
//!
//! `DELETE /v1/members/me` writes the request to the erasure ledger first (outside every database backup, written once
//! and never changed), then appends the leaving: from then on every read takes the member for gone. The daily erasure
//! run reads the ledger, the record of who left, and runs `erase <member_id…>` as `foundation_member_erase`: it takes
//! every id as left (appending the leaving a restored database took back), deletes the member's contacts, interests,
//! notifications and memberships, and prints one JSON line a member. A second run deletes nothing more.

use std::collections::BTreeSet;

use anyhow::{bail, Context};
use async_trait::async_trait;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use foundation_shared_kernel::settings::non_blank;
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgConnection, PgPool};
use uuid::Uuid;

use crate::{audit, inbox::me, AppState};

/// Where a member's leaving is recorded before the store forgets them.
#[async_trait]
pub trait ErasureLedger: Send + Sync {
    /// Records that `member_id` asked to leave; a request already recorded is a success.
    async fn request(&self, member_id: Uuid) -> anyhow::Result<()>;
}

/// The ledger in S3: `<prefix><member_id>.json`, written only if absent (the task may write nothing else).
pub struct S3Ledger {
    client: aws_sdk_s3::Client,
    bucket: String,
    prefix: String,
}

impl S3Ledger {
    /// The ledger at `url` (`s3://<bucket>/<prefix>/`), with the task's credentials.
    ///
    /// # Errors
    /// `url` is not an S3 prefix.
    pub async fn new(url: &str) -> anyhow::Result<Self> {
        let (bucket, prefix) = ledger_location(url)?;
        let config = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
        Ok(Self {
            client: aws_sdk_s3::Client::new(&config),
            bucket,
            prefix,
        })
    }
}

#[async_trait]
impl ErasureLedger for S3Ledger {
    async fn request(&self, member_id: Uuid) -> anyhow::Result<()> {
        let body = json!({
            "member_id": member_id,
            "requested_at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        });
        let sent = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(format!("{}{member_id}.json", self.prefix))
            .content_type("application/json")
            .body(serde_json::to_vec(&body)?.into())
            .if_none_match("*")
            .send()
            .await;
        match sent {
            Ok(_) => Ok(()),
            // 412: the request is recorded already, the first time is the one kept.
            Err(error) if error.raw_response().map(|r| r.status().as_u16()) == Some(412) => Ok(()),
            Err(error) => Err(anyhow::Error::new(error).context("the erasure ledger")),
        }
    }
}

/// (bucket, prefix) of `s3://<bucket>/<prefix>/`.
fn ledger_location(url: &str) -> anyhow::Result<(String, String)> {
    let Some((bucket, prefix)) = url
        .strip_prefix("s3://")
        .and_then(|rest| rest.split_once('/'))
    else {
        bail!("the erasure ledger {url} is not s3://<bucket>/<prefix>/");
    };
    if bucket.is_empty() || prefix.is_empty() || !prefix.ends_with('/') {
        bail!("the erasure ledger {url} is not s3://<bucket>/<prefix>/");
    }
    Ok((bucket.to_owned(), prefix.to_owned()))
}

/// Appends `member_id`'s leaving unless the newest version left already: a copy of it with `left_at`.
/// The version it appended, if it appended one.
pub(crate) async fn append_leaving(
    tx: &mut PgConnection,
    member_id: Uuid,
) -> sqlx::Result<Option<i32>> {
    let newest: Option<(i32, bool)> = sqlx::query_as(
        "SELECT version, left_at IS NOT NULL FROM member.member_version WHERE member_id = $1 \
         ORDER BY version DESC LIMIT 1",
    )
    .bind(member_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((version, false)) = newest else {
        return Ok(None);
    };
    sqlx::query(
        "INSERT INTO member.member_version (member_id, version, kind, contact_id, left_at) \
         SELECT member_id, version + 1, kind, contact_id, now() FROM member.member_version \
         WHERE member_id = $1 AND version = $2",
    )
    .bind(member_id)
    .bind(version)
    .execute(&mut *tx)
    .await?;
    Ok(Some(version + 1))
}

/// `DELETE /v1/members/me`: records the leaving in the ledger, then in the store. The erasure run deletes the rest.
pub async fn leave(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let member_id = match me(&state, &headers).await {
        Ok(member_id) => member_id,
        Err(refused) => return refused.into_response(),
    };
    if let Err(error) = state.ledger.request(member_id).await {
        tracing::error!(
            error = format!("{error:#}"),
            "the erasure ledger refused a leaving"
        );
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    match left(&state.pool, member_id).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(error) => {
            tracing::error!(error = %error, "the member store failed a leaving");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Appends `member_id`'s leaving with its audit event of source `member` (`member.withdraw`; the erasure run's restoring
/// of a leaving is `member.leave` of source `erasure`).
///
/// # Errors
/// The store refuses the read or the write.
pub async fn left(pool: &PgPool, member_id: Uuid) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    if let Some(version) = append_leaving(&mut tx, member_id).await? {
        audit(
            &mut tx,
            "member.withdraw",
            &format!("member:{member_id}"),
            &member_id.to_string(),
            &json!({ "version": version }),
        )
        .await?;
    }
    tx.commit().await
}

/// `erase`'s settings.
#[derive(Debug, clap::Args)]
pub struct EraseSettings {
    /// The `foundation` database as the erasure role (`foundation_member_erase`).
    #[arg(long = "database-url", env = foundation_shared_kernel::settings::names::MEMBER_API_DATABASE_URL, value_parser = non_blank)]
    pub database_url: String,
    /// Days a leaving's CI HMAC stays for the rejoin check: `rejoin_check`'s days in
    /// `config/privacy-retention.contract.json`, which the erasure run passes.
    #[arg(long = "rejoin-days")]
    pub rejoin_days: u16,
    /// The members who left, by the erasure ledger.
    #[arg(required = true)]
    pub members: Vec<Uuid>,
}

/// Erases each of `members`, one line each in the order given: what it deleted, or `skipped: unknown` for an id the
/// store never had. Then deletes every rejoin check older than `rejoin_days`, whoever left.
///
/// # Errors
/// The store refuses a read or a write (the members before it are erased; a second run finishes the rest).
pub async fn erase(
    pool: &PgPool,
    members: &[Uuid],
    rejoin_days: u16,
) -> anyhow::Result<Vec<Value>> {
    let mut seen = BTreeSet::new();
    let mut lines = Vec::new();
    for &member_id in members.iter().filter(|member| seen.insert(**member)) {
        let mut tx = pool.begin().await?;
        let subject: Option<String> =
            sqlx::query_scalar("SELECT zitadel_sub FROM member.member WHERE member_id = $1")
                .bind(member_id)
                .fetch_optional(&mut *tx)
                .await?;
        let Some(subject) = subject else {
            lines.push(json!({ "member_id": member_id, "skipped": "unknown" }));
            continue;
        };
        let restored = append_leaving(&mut tx, member_id).await?;
        if let Some(version) = restored {
            let event_id = Uuid::now_v7();
            sqlx::query(
                "SELECT audit.append($1, now(), 'erasure', $2, 'member.leave', 'modify', 'system', NULL, 'erase', \
                 NULL, false, NULL, 'member', $3, NULL, $4, NULL, NULL, NULL, 'succeeded', NULL, NULL)",
            )
            .bind(event_id)
            .bind(event_id.to_string())
            .bind(member_id.to_string())
            .bind(json!({ "version": version, "left_at_restored": true }))
            .execute(&mut *tx)
            .await?;
        }
        // The CI's HMAC stays apart for the rejoin check (rejoin_check) before its verification goes.
        sqlx::query(
            "INSERT INTO member.left_identity (member_id, ci_hmac, left_at) \
             SELECT v.member_id, v.ci_hmac, l.left_at FROM member.identity_verification v \
             JOIN LATERAL (SELECT max(left_at) AS left_at FROM member.member_version WHERE member_id = $1) l ON true \
             WHERE v.member_id = $1 AND l.left_at IS NOT NULL ON CONFLICT DO NOTHING",
        )
        .bind(member_id)
        .execute(&mut *tx)
        .await
        .context("keeping the rejoin check")?;
        let mut deleted = serde_json::Map::new();
        // A notification's reads go before it; a notification the member caused goes with theirs.
        for (table, statement) in [
            ("notification_read", "DELETE FROM member.notification_read WHERE notification_id IN \
              (SELECT notification_id FROM member.notification WHERE member_id = $1 OR actor_member_id = $1)"),
            ("notification", "DELETE FROM member.notification WHERE member_id = $1 OR actor_member_id = $1"),
            ("interest_version", "DELETE FROM member.interest_version WHERE member_id = $1"),
            ("brokerage_membership_version", "DELETE FROM member.brokerage_membership_version WHERE member_id = $1"),
            ("identity_verification", "DELETE FROM member.identity_verification WHERE member_id = $1"),
            ("contact_version", "DELETE FROM member.contact_version WHERE member_id = $1 OR contact_id IN \
              (SELECT contact_id FROM member.member_version WHERE member_id = $1 AND contact_id IS NOT NULL)"),
        ] {
            let rows = sqlx::query(statement)
                .bind(member_id)
                .execute(&mut *tx)
                .await
                .with_context(|| format!("erasing {table}"))?
                .rows_affected();
            deleted.insert(table.to_owned(), json!(rows));
        }
        tx.commit().await?;
        let mut line =
            json!({ "member_id": member_id, "zitadel_sub": subject, "deleted": deleted });
        if restored.is_some() {
            line["left_at_restored"] = json!(true);
        }
        lines.push(line);
    }
    let expired = sqlx::query(
        "DELETE FROM member.left_identity WHERE left_at < now() - make_interval(days => $1)",
    )
    .bind(i32::from(rejoin_days))
    .execute(pool)
    .await
    .context("ending the rejoin checks past their period")?
    .rows_affected();
    tracing::info!(expired, "rejoin checks past their period deleted");
    Ok(lines)
}

/// Runs `erase`: connects as the erasure role and erases the members.
///
/// # Errors
/// The store does not connect, or [`erase`] fails.
pub async fn run(settings: &EraseSettings) -> anyhow::Result<Vec<Value>> {
    let pool = PgPoolOptions::new()
        // One member's transaction at a time, inside a run's share of the connection budget.
        .max_connections(1)
        .connect(&settings.database_url)
        .await
        .context("the member store does not connect")?;
    erase(&pool, &settings.members, settings.rejoin_days).await
}

#[cfg(test)]
mod tests {
    use super::ledger_location;

    #[test]
    fn the_ledger_is_an_s3_prefix() {
        assert_eq!(
            ledger_location("s3://bucket-1/privacy/erasure/requests/").ok(),
            Some((
                "bucket-1".to_owned(),
                "privacy/erasure/requests/".to_owned()
            ))
        );
        for refused in [
            "s3://bucket-1",
            "s3://bucket-1/requests",
            "s3:///requests/",
            "https://x/y/",
        ] {
            assert!(ledger_location(refused).is_err(), "{refused}");
        }
    }
}
