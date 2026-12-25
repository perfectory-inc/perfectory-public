//! What tells an open screen to read again: that a conversation of its reader's changed, never what was written in it.
//!
//! The store says so as each change is committed (`member.ring_conversation`). Every read stays behind its own door, so a
//! ring lost or heard too often costs a read and shows nobody anything.

use std::{
    collections::HashMap,
    convert::Infallible,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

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
/// How many screens members have open at once, and one person has; one more is answered `503` and reads every few seconds
/// instead. 2000 took 34 MiB and a file each (a quarter of a CPU, axum 0.8.9).
const OPEN_AT_ONCE: usize = 2000;
const OPEN_BY_ONE: usize = 20;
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
pub struct Bell {
    rungs: broadcast::Sender<Rung>,
    /// How many screens each has open.
    open: Arc<Mutex<HashMap<Who, usize>>>,
}

/// Whose screen it is.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum Who {
    Member(Uuid),
    Staff(String),
}

impl Default for Bell {
    fn default() -> Self {
        Self {
            rungs: broadcast::Sender::new(BEHIND),
            open: Arc::default(),
        }
    }
}

impl Bell {
    // No screen is open when it cannot be sent.
    fn ring(&self, rung: Rung) {
        drop(self.rungs.send(rung));
    }

    /// Listens for a screen of `who`. However many members have open, staff open theirs.
    fn listen(&self, who: Who) -> Result<Listening, Reason> {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let theirs = open.get(&who).copied().unwrap_or_default();
        let full = matches!(who, Who::Member(_)) && open.values().sum::<usize>() >= OPEN_AT_ONCE;
        if full || theirs >= OPEN_BY_ONE {
            return Err(Reason::TooManyScreens);
        }
        open.insert(who.clone(), theirs + 1);
        drop(open);
        Ok(Listening {
            rungs: self.rungs.subscribe(),
            who,
            open: self.open.clone(),
        })
    }
}

/// A screen's hearing, counted while it is held.
struct Listening {
    rungs: broadcast::Receiver<Rung>,
    who: Who,
    open: Arc<Mutex<HashMap<Who, usize>>>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(theirs) = open.get_mut(&self.who) {
            *theirs -= 1;
            if *theirs == 0 {
                open.remove(&self.who);
            }
        }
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

/// What `ear` hears, after a first `again`: what changed before the screen was heard, it has not been told.
///
/// One who left an organization since may be rung for its conversations until the stream ends ([`LASTS`]): that one they
/// knew changed, by its id alone. Every read asks who they are now.
fn heard(ear: Ear, listening: Listening) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let news = stream::unfold((ear, listening), |(ear, mut listening)| async move {
        loop {
            let event = match listening.rungs.recv().await {
                Ok(Rung::Conversation(changed)) if ear.hears(&changed) => of_one(&changed),
                Ok(Rung::Conversation(_)) => continue,
                Ok(Rung::Everything) | Err(broadcast::error::RecvError::Lagged(_)) => again(),
                Err(broadcast::error::RecvError::Closed) => return None,
            };
            return Some((event, (ear, listening)));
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
        (status = 503, description = "이어진 화면이 너무 많거나 한 사람이 20개를 열었다(`too_many_screens`). 화면은 5초마다 읽는다."),
    )
)]
pub(crate) async fn mine(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
) -> Answer<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    // Listened to before the organizations are read, so that no ring falls between.
    let listening = state.live.listen(Who::Member(caller.member_id))?;
    let organizations = sqlx::query_scalar(
        "SELECT organization_id FROM member.membership_current WHERE member_id = $1",
    )
    .bind(caller.member_id)
    .fetch_all(&state.pool)
    .await?;
    Ok(heard(
        Ear::Member(caller.member_id, organizations),
        listening,
    ))
}

/// 중개법인의 대화가 바뀔 때마다 오는 신호(`text/event-stream`). 신호와 뜻은 회원의 것(`GET /v1/me/stream`)과 같다.
#[utoipa::path(
    get,
    path = "/v1/staff/stream",
    operation_id = "staffStream",
    responses(
        (status = 200, description = "신호들.", body = String, content_type = "text/event-stream"),
        (status = 503, description = "이어진 화면이 너무 많거나 한 사람이 20개를 열었다(`too_many_screens`). 화면은 5초마다 읽는다."),
    )
)]
pub(crate) async fn staff(
    State(state): State<AppState>,
    caller: Caller<Staff>,
) -> Answer<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let listening = state.live.listen(Who::Staff(caller.staff_id.clone()))?;
    let brokerage = sqlx::query_scalar("SELECT organization_id FROM member.deal_brokerage")
        .fetch_optional(&state.pool)
        .await?;
    Ok(heard(Ear::Staff(brokerage), listening))
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{Bell, Who, OPEN_AT_ONCE, OPEN_BY_ONE};

    #[test]
    fn one_person_keeps_no_one_else_from_opening_a_screen() {
        let bell = Bell::default();
        let one = Who::Member(Uuid::from_u128(1));
        let mut theirs: Vec<_> = (0..OPEN_BY_ONE)
            .filter_map(|_| bell.listen(one.clone()).ok())
            .collect();
        assert_eq!(theirs.len(), OPEN_BY_ONE);
        assert!(bell.listen(one.clone()).is_err());
        assert!(bell.listen(Who::Member(Uuid::from_u128(2))).is_ok());
        // One closed is one more to open.
        theirs.pop();
        assert!(bell.listen(one).is_ok());
    }

    #[test]
    fn staff_open_theirs_however_many_members_have_open() {
        let bell = Bell::default();
        let open: Vec<_> = (0..)
            .map(Uuid::from_u128)
            .map_while(|member| bell.listen(Who::Member(member)).ok())
            .collect();
        assert_eq!(open.len(), OPEN_AT_ONCE);
        assert!(bell.listen(Who::Staff("agent".to_owned())).is_ok());
        drop(open);
        assert!(bell.open.lock().is_ok_and(|open| open.is_empty()));
    }
}
