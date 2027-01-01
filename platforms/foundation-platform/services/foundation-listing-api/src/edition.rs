//! What is out of the listings is one edition until it changes, and an answer made of it is the same answer until then.
//!
//! The store names the edition (`listing.out_edition`: a write that changes what anyone is told of a listing that is out
//! gives it another name, as it commits). So an answer is known by three things, its address, whose eyes it is for
//! ([`Eye`]) and the edition: who holds it is told that it stands, and who does not is given the one made before, asking the
//! store for the edition alone. Nothing is kept for a while: a listing taken down is gone from the next answer.

use std::{future::Future, sync::Arc};

use anyhow::Context as _;
use axum::{
    body::{to_bytes, Bytes},
    extract::FromRequestParts,
    http::{
        header::{CONTENT_TYPE, IF_NONE_MATCH},
        request::Parts,
        HeaderValue, Uri,
    },
    response::{IntoResponse, Response},
};
use foundation_http_validators::in_edition;
use moka::{future::Cache, policy::EvictionPolicy};
use service_shell::{Behind, Caller, GuestOrMember, Problem};
use sqlx::{PgPool, QueryBuilder};
use uuid::Uuid;

use crate::{
    visible::{self, Eye},
    Answer, AppState,
};

/// How much the answers kept may take, in bytes: an eighth of the task's memory.
const MOST: u64 = 64 * 1024 * 1024;
/// What one takes beside its own bytes: its place among the others.
const BESIDE: usize = 256;

/// The edition, and until when it holds though no one writes: a contract's last day and the last one to answer on are over
/// at midnight in Korea, and a suspension when it says. It is read before the listings are, so an answer is never older
/// than its name.
const NOW: &str = "(SELECT string_agg(e.edition::text, ' ' ORDER BY e.edition) FROM listing.out_edition e) || ' ' || least( \
     (listing.today() + 1)::timestamp AT TIME ZONE 'Asia/Seoul', \
     (SELECT min(m.suspended_until) FROM member.member m WHERE m.suspended_until > now()))";

/// What an answer is known by: whose eyes it is for, the edition and the address.
type Name = (Eye, String, String);

/// The body of an answer, and what it is.
#[derive(Clone, Debug)]
struct Said {
    kind: Option<HeaderValue>,
    body: Bytes,
}

/// The answers made of the listings that are out, for who asks the same next.
#[derive(Clone, Debug)]
pub struct Kept {
    /// What runs here: another release may say the same listings otherwise.
    release: Arc<str>,
    answers: Cache<Name, Said>,
}

impl Kept {
    /// None yet, of `release`.
    #[must_use]
    pub fn new(release: &str) -> Self {
        Self {
            release: release.into(),
            answers: Cache::builder()
                .max_capacity(MOST)
                .weigher(|(_, edition, address): &Name, said: &Said| {
                    let taken = edition.len() + address.len() + said.body.len() + BESIDE;
                    u32::try_from(taken).unwrap_or(u32::MAX)
                })
                // The last asked for stay. By how often each was asked for, those of the edition before would.
                .eviction_policy(EvictionPolicy::lru())
                .build(),
        }
    }

    /// The answer of that `name`, which `made` makes unless it is made, or someone who asked before makes it now.
    async fn or_made<R: IntoResponse>(
        &self,
        name: Name,
        made: impl Future<Output = Answer<R>>,
    ) -> Answer<Response> {
        let made = async {
            let (head, body) = made.await?.into_response().into_parts();
            let body = to_bytes(body, usize::MAX).await;
            Ok(Said {
                kind: head.headers.get(CONTENT_TYPE).cloned(),
                body: body.context("an answer's own body")?,
            })
        };
        let said: Result<Said, Arc<Problem>> = self.answers.try_get_with(name, made).await;
        let Said { kind, body } = said.map_err(Arc::unwrap_or_clone)?;
        let mut response = body.into_response();
        if let Some(kind) = kind {
            response.headers_mut().insert(CONTENT_TYPE, kind);
        }
        Ok(response)
    }
}

/// A question about the listings that are out: its address, who asks and the answer they hold.
#[derive(Debug)]
pub struct Asks {
    /// The member who asks, none for a guest.
    pub reader: Option<Uuid>,
    address: Uri,
    holds: Option<HeaderValue>,
}

impl FromRequestParts<Behind<GuestOrMember, AppState>> for Asks {
    type Rejection = Problem;

    async fn from_request_parts(
        parts: &mut Parts,
        behind: &Behind<GuestOrMember, AppState>,
    ) -> Result<Self, Problem> {
        let caller = Caller::<GuestOrMember>::from_request_parts(parts, behind).await?;
        Ok(Self {
            reader: caller.member.as_ref().map(|member| member.member_id),
            address: parts.uri.clone(),
            holds: parts.headers.get(IF_NONE_MATCH).cloned(),
        })
    }
}

impl Asks {
    /// What `make` answers for the eyes that ask, made once an edition for all who have the same. `make` goes by the
    /// question's address and the listings that are out alone.
    ///
    /// # Errors
    /// Those of `make`, or the store refuses the read.
    pub async fn answered<R, F>(
        self,
        state: &AppState,
        make: impl FnOnce(Eye) -> F,
    ) -> Answer<Response>
    where
        R: IntoResponse,
        F: Future<Output = Answer<R>>,
    {
        let (mut edition, eye) = self.now(&state.pool).await?;
        if let (Eye::Business, Some(photos)) = (eye, state.photos.as_deref()) {
            // Theirs have passes to photos in them.
            edition = format!("{edition} {}", photos.turn());
        }
        let make = |eye| Box::pin(make(eye));
        if let Eye::Own(_) = eye {
            return Ok(make(eye).await?.into_response());
        }
        let tag = format!("{} {edition}", state.kept.release);
        let name = (eye, edition, self.address.to_string());
        let answer = state.kept.or_made(name, make(eye));
        if self.reader.is_some() {
            return answer.await;
        }
        let answer = async { answer.await.unwrap_or_else(IntoResponse::into_response) };
        Ok(in_edition(&tag, &self.address, self.holds.as_ref(), answer).await)
    }

    /// The edition, and whose eyes ask.
    async fn now(&self, pool: &PgPool) -> Answer<(String, Eye)> {
        let mut sql = QueryBuilder::new("SELECT ");
        sql.push(NOW);
        let Some(member) = self.reader else {
            return Ok((sql.build_query_scalar().fetch_one(pool).await?, Eye::Anyone));
        };
        sql.push(", ");
        visible::eye(member, &mut sql);
        let (edition, business, own) = sql.build_query_as().fetch_one(pool).await?;
        Ok((edition, Eye::of(member, business, own)))
    }
}
