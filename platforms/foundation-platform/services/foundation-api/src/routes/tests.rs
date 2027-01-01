//! The routes as the console meets them, each behind its door.

use std::{collections::BTreeSet, error::Error, sync::Arc};

use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
    Router,
};
use foundation_identity_token::{IdentityTokenVerificationError, VerifiedMember};
use service_shell::{
    audit::{Look, Looks},
    once::{Kept, Row},
    Answers, Identities, Tokens,
};
use tokio::sync::Mutex;
use tower::ServiceExt as _;

use crate::state::AppState;

mod audit;
mod lineage_review;
mod map_edits;
mod routing;
mod run_now;
mod staff_accounts;

/// Tokens of the form `number:Role`: the member of staff who signs in by that number and holds that one role.
struct SyntheticStaff;

#[async_trait]
impl Tokens for SyntheticStaff {
    async fn verify(&self, token: &str) -> Result<VerifiedMember, IdentityTokenVerificationError> {
        let (number, role) = token
            .split_once(':')
            .ok_or(IdentityTokenVerificationError::Unauthorized)?;
        Ok(VerifiedMember {
            subject: number.to_owned(),
            roles: BTreeSet::from([role.to_owned()]),
            staff_name: None,
        })
    }
}

/// Takes every look and keeps none: what is kept is the shell's to test.
struct NoLog;

#[async_trait]
impl Looks for NoLog {
    async fn keep(&self, _: &Look) -> anyhow::Result<()> {
        Ok(())
    }
}

/// Where no answer is found: what is kept, and given again, is the shell's to test.
struct NoAnswers;

#[async_trait]
impl Kept for NoAnswers {
    async fn row(&self, _: &[u8]) -> sqlx::Result<Option<Row>> {
        Ok(None)
    }

    async fn keep(&self, _: &[u8], _: &[u8], _: &[u8]) -> sqlx::Result<()> {
        Ok(())
    }
}

/// The service over `state`, its callers [`SyntheticStaff`].
fn app(state: &AppState) -> anyhow::Result<Router> {
    let identities = Identities {
        staff_tokens: Some(Arc::new(SyntheticStaff)),
        looks: Some(Arc::new(NoLog)),
        answers: Some(Answers {
            store: Arc::new(NoAnswers),
            seal: None,
        }),
        ..Identities::default()
    };
    super::router(state, identities)
}
