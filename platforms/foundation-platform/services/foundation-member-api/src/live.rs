//! What tells an open screen to read again: that a conversation of its reader's changed, never what was written in it.
//!
//! The store says so as each change is committed (`member.ring_conversation`). Every read stays behind its own door, so a
//! ring lost or heard too often costs a read and shows nobody anything.

use std::{convert::Infallible, time::Duration};

use anyhow::Context as _;
use axum::{
    extract::State,
    response::sse::{Event, KeepAlive, Sse},
};
use futures_util::{stream, Stream, StreamExt as _};
use serde::Deserialize;
use service_shell::{Caller, MemberEvenSuspended, Staff};
use sqlx::{postgres::PgListener, Executor as _, PgPool};
use tokio::{sync::broadcast, time::timeout};
use uuid::Uuid;

use crate::{refusal::Reason, Answer, AppState};

/// The channel `member.ring_conversation` rings.
const CHANNEL: &str = "member_conversation";
/// How long a stream lasts: the screen opens another, through its door, as whoever it then is.
const LASTS: Duration = Duration::from_secs(300);
/// How often a stream nothing happens on says it is there, so that nothing between closes it.
const SAYS_IT_IS_THERE: Duration = Duration::from_secs(15);
/// How long the store may say nothing before it is asked whether it is there, and may take to answer.
const QUIET: Duration = Duration::from_secs(60);
const ANSWERS: Duration = Duration::from_secs(10);
/// How long after the store was lost it is looked for again.
const LOOKS_AGAIN: Duration = Duration::from_secs(2);
/// How many screens are open at once; one more is answered `503` and reads every few seconds instead.
const OPEN_AT_ONCE: usize = 2000;
/// How many rings a slow screen may fall behind before it is told to read everything.
const BEHIND: usize = 256;

/// Whose conversation changed.
#[derive(Clone, Debug, Deserialize)]
struct Changed {
    conversation_id: Uuid,
    /// The sides that are members themselves.
    members: Vec<Uuid>,
    /// The sides that are every member of an organization.
    organizations: Vec<Uuid>,
    /// The organization whose staff read it.
    staff_of: Option<Uuid>,
}

/// One ring.
#[derive(Clone, Debug)]
enum Rung {
    /// Of a conversation.
    Conversation(Changed),
    /// Rings may have been lost.
    Everything,
}

/// Rings every screen that is open.
#[derive(Clone, Debug)]
pub struct Bell(broadcast::Sender<Rung>);

impl Default for Bell {
    fn default() -> Self {
        Self(broadcast::Sender::new(BEHIND))
    }
}

impl Bell {
    // No screen is open when it cannot be sent.
    fn ring(&self, rung: Rung) {
        drop(self.0.send(rung));
    }

    fn listen(&self) -> Result<broadcast::Receiver<Rung>, Reason> {
        if self.0.receiver_count() >= OPEN_AT_ONCE {
            return Err(Reason::TooManyScreens);
        }
        Ok(self.0.subscribe())
    }
}

/// Rings `bell` for what the store says, while the service runs. It holds one connection of `pool`.
pub async fn follow_the_store(pool: PgPool, bell: Bell) {
    loop {
        if let Err(error) = follow(&pool, &bell).await {
            tracing::warn!(%error, "the store's rings are not heard");
        }
        tokio::time::sleep(LOOKS_AGAIN).await;
    }
}

async fn follow(pool: &PgPool, bell: &Bell) -> anyhow::Result<Infallible> {
    let mut store = PgListener::connect_with(pool).await?;
    store.listen(CHANNEL).await?;
    // Nobody heard what changed until now.
    bell.ring(Rung::Everything);
    loop {
        // Waiting for a ring loses none when it is given up (sqlx's `recv_unchecked`).
        match timeout(QUIET, store.try_recv()).await {
            Ok(Ok(Some(news))) => bell.ring(
                serde_json::from_str(news.payload()).map_or(Rung::Everything, Rung::Conversation),
            ),
            // The connection was lost and made anew.
            Ok(Ok(None)) => bell.ring(Rung::Everything),
            Ok(Err(error)) => return Err(error.into()),
            Err(_) => {
                timeout(ANSWERS, store.execute("SELECT 1"))
                    .await
                    .context("the store does not answer")??;
            }
        }
    }
}

/// Whose conversations a screen shows.
enum Ear {
    /// A member's own, and those of the organizations they are in.
    Member(Uuid, Vec<Uuid>),
    /// The brokerage's that takes requests.
    Staff(Option<Uuid>),
}

impl Ear {
    fn hears(&self, changed: &Changed) -> bool {
        match self {
            Self::Member(member_id, organizations) => {
                changed.members.contains(member_id)
                    || changed
                        .organizations
                        .iter()
                        .any(|one| organizations.contains(one))
            }
            Self::Staff(brokerage) => brokerage.is_some() && changed.staff_of == *brokerage,
        }
    }
}

fn again() -> Event {
    Event::default().event("again").data("{}")
}

fn of_one(changed: &Changed) -> Event {
    Event::default().event("conversation").data(format!(
        "{{\"conversation_id\":\"{}\"}}",
        changed.conversation_id
    ))
}

/// What `ear` hears of `rungs`, after a first `again`: what changed before the screen was heard, it has not been told.
fn heard(
    ear: Ear,
    rungs: broadcast::Receiver<Rung>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let news = stream::unfold((ear, rungs), |(ear, mut rungs)| async move {
        loop {
            let event = match rungs.recv().await {
                Ok(Rung::Conversation(changed)) if ear.hears(&changed) => of_one(&changed),
                Ok(Rung::Conversation(_)) => continue,
                Ok(Rung::Everything) | Err(broadcast::error::RecvError::Lagged(_)) => again(),
                Err(broadcast::error::RecvError::Closed) => return None,
            };
            return Some((event, (ear, rungs)));
        }
    });
    // A server that is asked to stop waits for its answers to end.
    let over = async {
        tokio::select! {
            () = tokio::time::sleep(LASTS) => {}
            () = foundation_shared_kernel::stop::stopped() => {}
        }
    };
    let events = stream::iter([again()])
        .chain(news)
        .take_until(Box::pin(over))
        .map(Ok);
    Sse::new(events).keep_alive(KeepAlive::new().interval(SAYS_IT_IS_THERE))
}

/// 나의 대화가 바뀔 때마다 오는 신호(`text/event-stream`). 글은 싣지 않는다. 신호가 오면 화면이 그 대화를 다시 읽는다.
///
/// `conversation`: 새 글, 읽음, 닫기, 차단처럼 한 대화가 바뀌었다. 자료는 `{"conversation_id"}`. `again`: 놓친 신호가 있을 수
/// 있으니 목록과 연 대화를 다시 읽는다. 이을 때마다 하나가 먼저 온다. 5분마다 서버가 끊고, 화면은 다시 잇는다.
#[utoipa::path(
    get,
    path = "/v1/me/stream",
    operation_id = "myStream",
    responses(
        (status = 200, description = "신호들.", body = String, content_type = "text/event-stream"),
        (status = 503, description = "이어진 화면이 너무 많다(`too_many_screens`). 화면은 5초마다 읽는다."),
    )
)]
pub(crate) async fn mine(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
) -> Answer<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    // Listened to before the organizations are read, so that no ring falls between.
    let rungs = state.live.listen()?;
    let organizations = sqlx::query_scalar(
        "SELECT organization_id FROM member.membership_current WHERE member_id = $1",
    )
    .bind(caller.member_id)
    .fetch_all(&state.pool)
    .await?;
    Ok(heard(Ear::Member(caller.member_id, organizations), rungs))
}

/// 중개법인의 대화가 바뀔 때마다 오는 신호(`text/event-stream`). 신호와 뜻은 회원의 것(`GET /v1/me/stream`)과 같다.
#[utoipa::path(
    get,
    path = "/v1/staff/stream",
    operation_id = "staffStream",
    responses(
        (status = 200, description = "신호들.", body = String, content_type = "text/event-stream"),
        (status = 503, description = "이어진 화면이 너무 많다(`too_many_screens`). 화면은 5초마다 읽는다."),
    )
)]
pub(crate) async fn staff(
    State(state): State<AppState>,
    _caller: Caller<Staff>,
) -> Answer<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let rungs = state.live.listen()?;
    let brokerage = sqlx::query_scalar("SELECT organization_id FROM member.deal_brokerage")
        .fetch_optional(&state.pool)
        .await?;
    Ok(heard(Ear::Staff(brokerage), rungs))
}
